//! High-performance, multi-format danmaku (live chat) conversion and ASS subtitle layout library.
//!
//! `danmaku` provides an arena-backed, zero-unsafe pipeline for parsing, filtering, laying out,
//! and converting live-stream danmaku across Bilibili / BililiveRecorder / blrec / `rust-srec` XML,
//! JSON, and SubStation Alpha v4+ (`.ass`) subtitles.
//!
//! # Quick Start
//!
//! ```no_run
//! use danmaku::{Config, Converter, DensityMode, ScrollSpeedMode};
//!
//! let config = Config::builder()
//!     .resolution(1920, 1080)
//!     .font("Microsoft YaHei", 38)
//!     .opacity(180)
//!     .density(DensityMode::NoOverlap)
//!     .scroll_speed(ScrollSpeedMode::BilibiliSmooth)
//!     .build()?;
//!
//! let converter = Converter::new(config)?;
//! let report = converter.convert_file("input.xml", "output.ass")?;
//! println!(
//!     "Converted {} items ({} active, {} msgbox)",
//!     report.stats.total_parsed, report.stats.active_danmaku, report.stats.msgbox_rendered
//! );
//! # Ok::<(), danmaku::Error>(())
//! ```

#![forbid(unsafe_code)]

pub mod cli;
pub mod config;
pub mod error;
pub mod model;

pub(crate) mod escape;
pub(crate) mod filter;
pub(crate) mod join;
pub(crate) mod layout;
pub(crate) mod parser;
pub(crate) mod writer;

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;

pub use crate::config::{
    BlockRules, CanvasConfig, Config, ConfigBuilder, DensityMode, FilterConfig, LimitsConfig,
    MAX_CANVAS_DIM, MAX_FONT_SIZE, MsgBoxConfig, OutputConfig, ParseConfig, ParseMode, Point,
    Resolution, ScPriceUnit, ScrollConfig, ScrollSpeedMode, StatFlags, TypographyConfig, WidthMode,
    WriteOptions,
};
pub use crate::error::{Error, LimitKind, Result, Warning};
pub use crate::join::{JoinPart, JoinReport, join_xml_files};
pub use crate::model::{
    AssPlan, BlockReasons, ConvertReport, ConvertStats, DanmakuMut, DanmakuRef, GiftRef,
    GuardLevel, GuardRef, InputFile, InputFormat, ItemKindRef, NewItem, NewItemKind, NormalMode,
    OutputFormat, Pool, PoolIter, Rgb, SenderId, SpecialParams, SpecialRef, SuperChat, TimeOffset,
};

/// Pre-validated, reusable danmaku conversion and layout engine.
///
/// Validates [`Config`] invariants and pre-compiles blacklist / regex filters once on
/// construction so batch conversions avoid redundant validation and `RegexSet` compilation.
#[derive(Debug, Clone)]
pub struct Converter {
    config: Config,
    filter: filter::CompiledFilter,
}

impl Default for Converter {
    fn default() -> Self {
        Self {
            config: Config::default(),
            filter: filter::CompiledFilter::Empty,
        }
    }
}

impl Converter {
    /// Validate `config` (including regex blacklist syntax) and construct a reusable [`Converter`].
    pub fn new(config: Config) -> Result<Self> {
        config.validate_scalar_bounds()?;
        let filter = filter::CompiledFilter::compile(&config.filter)?;
        Ok(Self { config, filter })
    }

    /// Borrow the converter's validated [`Config`].
    #[inline]
    pub const fn config(&self) -> &Config {
        &self.config
    }

    /// Convert a single input file to `output`, inferring formats from file extensions
    /// and writing atomically with overwrite enabled.
    pub fn convert_file(
        &self,
        input: impl AsRef<Path>,
        output: impl AsRef<Path>,
    ) -> Result<ConvertReport> {
        let spec = InputFile::new(input.as_ref());
        self.convert_files(std::slice::from_ref(&spec), output, WriteOptions::new())
    }

    /// Convert and merge one or more [`InputFile`]s into `output` according to `options`.
    ///
    /// When `options.overwrite` is `false`, checks whether `output` already exists *before*
    /// opening or parsing any input files.
    pub fn convert_files(
        &self,
        inputs: &[InputFile],
        output: impl AsRef<Path>,
        options: WriteOptions,
    ) -> Result<ConvertReport> {
        let output_path = output.as_ref();
        let out_fmt = writer::resolve_output_format(output_path, options.format)?;
        if !options.overwrite && output_path.symlink_metadata().is_ok() {
            return Err(Error::OutputExists(output_path.to_path_buf()));
        }

        let mut pool = self.parse_files(inputs)?;
        self.prepare(&mut pool);
        writer::write_pool_file(
            &mut pool,
            output_path,
            options.format(out_fmt),
            &self.config,
        )
    }

    /// Convert an in-memory byte slice directly into an owned `Vec<u8>` without intermediate
    /// 64 KiB reader/writer buffers.
    pub fn convert_to_vec(
        &self,
        input: impl AsRef<[u8]>,
        input_format: InputFormat,
        output_format: OutputFormat,
    ) -> Result<Vec<u8>> {
        let bytes = input.as_ref();
        let mut out = Vec::with_capacity(bytes.len().saturating_mul(2).max(256));
        self.convert_to_writer(bytes, input_format, &mut out, output_format)?;
        Ok(out)
    }

    /// Convert an in-memory input directly into a UTF-8 `String` without intermediate
    /// 64 KiB reader/writer buffers.
    pub fn convert_to_string(
        &self,
        input: impl AsRef<[u8]>,
        input_format: InputFormat,
        output_format: OutputFormat,
    ) -> Result<String> {
        let bytes = self.convert_to_vec(input, input_format, output_format)?;
        String::from_utf8(bytes)
            .map_err(|e| Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
    }

    /// Convert a streaming [`BufRead`] source directly into `writer`.
    pub fn convert_to_writer(
        &self,
        reader: impl BufRead,
        input_format: InputFormat,
        writer: impl Write,
        output_format: OutputFormat,
    ) -> Result<ConvertReport> {
        let mut pool = Pool::with_limits(self.config.parse.limits);
        self.read_into(reader, input_format, TimeOffset::ZERO, &mut pool)?;
        self.prepare(&mut pool);
        writer::write_pool_writer(&mut pool, output_format, writer, &self.config)
    }

    /// Parse a single input file into a [`Pool`] (inferring format from its extension).
    pub fn parse_file(&self, path: impl AsRef<Path>) -> Result<Pool> {
        let spec = InputFile::new(path.as_ref());
        self.parse_files(std::slice::from_ref(&spec))
    }

    /// Parse one or more [`InputFile`]s sequentially into a single [`Pool`].
    pub fn parse_files(&self, inputs: &[InputFile]) -> Result<Pool> {
        parser::parse_files(inputs, &self.config)
    }

    /// Parse an in-memory byte slice of `format` into a [`Pool`] with zero intermediate buffering.
    pub fn parse_slice(&self, bytes: &[u8], format: InputFormat) -> Result<Pool> {
        let est_items = bytes.len() / 64;
        let est_arena = bytes.len() / 3;
        let mut pool = Pool::with_limits_and_hints(self.config.parse.limits, est_items, est_arena);
        self.read_into(bytes, format, TimeOffset::ZERO, &mut pool)?;
        Ok(pool)
    }

    /// Parse records from a [`BufRead`] source into an existing `pool` with `offset`.
    pub fn read_into(
        &self,
        reader: impl BufRead,
        format: InputFormat,
        offset: TimeOffset,
        pool: &mut Pool,
    ) -> Result<()> {
        parser::read_into(reader, format, offset, &self.config, pool)
    }

    /// Apply static block rules, blacklist matching, font normalization, stable timestamp sorting,
    /// and same-centisecond gift merging to `pool`.
    pub fn prepare(&self, pool: &mut Pool) {
        filter::prepare_pool_with_filter(pool, &self.config, &self.filter);
    }

    /// Lay out `pool` into an [`AssPlan`] ready for serialization.
    ///
    /// Automatically runs [`Self::prepare`] first if `pool` has not yet been prepared.
    pub fn layout_ass<'a>(&self, pool: &'a mut Pool) -> AssPlan<'a> {
        if !pool.prepared {
            self.prepare(pool);
        }
        let inner = layout::layout_pool(pool, &self.config);
        AssPlan {
            arena: &pool.arena,
            warnings: &pool.warnings,
            inner,
        }
    }

    /// Stream a laid-out [`AssPlan`] into `writer`.
    pub fn write_ass(&self, plan: &AssPlan<'_>, writer: impl Write) -> Result<ConvertReport> {
        writer::write_ass_writer(plan, writer, &self.config)
    }

    /// Write a laid-out [`AssPlan`] to `output` according to `options`.
    pub fn write_ass_file(
        &self,
        plan: &AssPlan<'_>,
        output: impl AsRef<Path>,
        options: WriteOptions,
    ) -> Result<ConvertReport> {
        writer::write_ass_file(plan, output.as_ref(), options, &self.config)
    }

    /// Write `pool` in `format` (`Ass`, `Xml`, or `Json`) directly to `writer`.
    ///
    /// Automatically runs [`Self::prepare`] first if `pool` has not yet been prepared.
    pub fn write_pool(
        &self,
        pool: &mut Pool,
        format: OutputFormat,
        writer: impl Write,
    ) -> Result<ConvertReport> {
        if !pool.prepared {
            self.prepare(pool);
        }
        writer::write_pool_writer(pool, format, writer, &self.config)
    }

    /// Write `pool` to `output` according to `options` (`format`, `overwrite`, and `atomic`).
    ///
    /// Automatically runs [`Self::prepare`] first if `pool` has not yet been prepared.
    pub fn write_pool_file(
        &self,
        pool: &mut Pool,
        output: impl AsRef<Path>,
        options: WriteOptions,
    ) -> Result<ConvertReport> {
        if !pool.prepared {
            self.prepare(pool);
        }
        writer::write_pool_file(pool, output.as_ref(), options, &self.config)
    }
}

/// Convert a single input file to `output`, inferring formats from file extensions.
pub fn convert_file(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    config: &Config,
) -> Result<ConvertReport> {
    Converter::new(config.clone())?.convert_file(input, output)
}

/// Convert an in-memory UTF-8 string into an output `String` in `output_format`.
pub fn convert_str(
    input: &str,
    input_format: InputFormat,
    output_format: OutputFormat,
    config: &Config,
) -> Result<String> {
    Converter::new(config.clone())?.convert_to_string(input.as_bytes(), input_format, output_format)
}

/// Convert an in-memory byte slice into an owned `Vec<u8>` in `output_format`.
pub fn convert_bytes(
    input: &[u8],
    input_format: InputFormat,
    output_format: OutputFormat,
    config: &Config,
) -> Result<Vec<u8>> {
    Converter::new(config.clone())?.convert_to_vec(input, input_format, output_format)
}

/// Convert a streaming [`Read`] source directly into a [`Write`] sink.
pub fn convert_reader_to_writer(
    reader: impl Read,
    input_format: InputFormat,
    writer: impl Write,
    output_format: OutputFormat,
    config: &Config,
) -> Result<ConvertReport> {
    let converter = Converter::new(config.clone())?;
    let buf_reader = BufReader::with_capacity(64 * 1024, reader);
    converter.convert_to_writer(buf_reader, input_format, writer, output_format)
}
