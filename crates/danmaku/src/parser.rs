//! Input parsers for XML, JSON, and ASS danmaku sources with zero-buffer-churn `BoundedBufReader`.

pub(crate) mod ass;
pub(crate) mod json;
pub(crate) mod number;
pub(crate) mod special;
pub(crate) mod xml;

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::model::{InputFile, InputFormat, Pool, TimeOffset};

/// Parse one or more file inputs sequentially into a single [`Pool`].
///
/// Wraps each [`File`] in a 64 KiB [`BufReader`] and delegates to [`read_into`].
pub(crate) fn parse_files(inputs: &[InputFile], config: &Config) -> Result<Pool> {
    if inputs.is_empty() {
        return Err(Error::InvalidConfig(
            "at least one input file is required".to_string(),
        ));
    }

    let max_input = config.parse.limits.max_input_bytes;
    let mut total_bytes: u64 = 0;
    for spec in inputs {
        if let Ok(meta) = std::fs::metadata(&spec.path) {
            total_bytes = total_bytes.saturating_add(meta.len().min(max_input));
        }
    }
    let est_items = usize::try_from(total_bytes / 64).unwrap_or(usize::MAX);
    let est_arena = usize::try_from(total_bytes / 3).unwrap_or(usize::MAX);
    let mut pool = Pool::with_limits_and_hints(config.parse.limits, est_items, est_arena);

    for spec in inputs {
        let fmt = match spec.format.or_else(|| InputFormat::from_path(&spec.path)) {
            Some(fmt) => fmt,
            None => {
                return Err(Error::UnsupportedFormat(format!(
                    "cannot infer input format for '{}'",
                    spec.path.display()
                )));
            }
        };
        let file =
            File::open(&spec.path).map_err(|e| Error::io_path("opening input", &spec.path, e))?;
        let buf_reader = BufReader::with_capacity(64 * 1024, file);
        read_into(buf_reader, fmt, spec.time_offset, config, &mut pool).map_err(
            |err| match err {
                Error::Io(source) => Error::io_path("reading input", &spec.path, source),
                other => other,
            },
        )?;
    }

    Ok(pool)
}

/// Parse a single [`BufRead`] source of `format` into `pool` without extra intermediate buffering.
pub(crate) fn read_into(
    reader: impl BufRead,
    format: InputFormat,
    offset: TimeOffset,
    config: &Config,
    pool: &mut Pool,
) -> Result<()> {
    let mut bounded = BoundedBufReader::new(reader, config.parse.limits.max_input_bytes);
    match format {
        InputFormat::Xml => xml::parse_xml(&mut bounded, offset, config, pool),
        InputFormat::Json => json::parse_json(&mut bounded, offset, config, pool),
        InputFormat::Ass => ass::parse_ass(&mut bounded, offset, config, pool),
    }
}

/// Zero-allocation [`BufRead`] wrapper enforcing an upper byte read limit on untrusted streams.
pub(crate) struct BoundedBufReader<R> {
    inner: R,
    remaining: u64,
    limit: u64,
}

impl<R> BoundedBufReader<R> {
    /// Wrap `inner` with an upper read limit of `limit` bytes.
    #[inline]
    pub(crate) const fn new(inner: R, limit: u64) -> Self {
        Self {
            inner,
            remaining: limit,
            limit,
        }
    }
}

#[inline]
fn limit_exceeded_io_error(limit: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        format!("input exceeded maximum size limit ({limit} bytes)"),
    )
}

impl<R: Read> Read for BoundedBufReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let mut probe = [0u8; 1];
            if self.inner.read(&mut probe)? > 0 {
                return Err(limit_exceeded_io_error(self.limit));
            }
            return Ok(0);
        }
        let cap = (buf.len() as u64).min(self.remaining) as usize;
        let n = self.inner.read(&mut buf[..cap])?;
        self.remaining -= n as u64;
        Ok(n)
    }
}

impl<R: BufRead> BufRead for BoundedBufReader<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        let buf = self.inner.fill_buf()?;
        if buf.is_empty() {
            return Ok(&[]);
        }
        if self.remaining == 0 {
            return Err(limit_exceeded_io_error(self.limit));
        }
        let avail = (buf.len() as u64).min(self.remaining) as usize;
        Ok(&buf[..avail])
    }

    fn consume(&mut self, amt: usize) {
        let clamped = (amt as u64).min(self.remaining) as usize;
        self.remaining -= clamped as u64;
        self.inner.consume(clamped);
    }
}
