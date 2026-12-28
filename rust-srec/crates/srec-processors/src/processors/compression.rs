//! Compression processor for creating archives from input files.
//!
//! This processor creates compressed archives (ZIP or tar.gz) from input files,
//! supporting multiple input files in a single archive.
//!

use async_trait::async_trait;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tar::Builder as TarBuilder;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::outputs::OutputBatch;
use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
};
use super::utils::parse_config_or_default;
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileKind, JobLogEntry, JobProgressSnapshot, MadeFrom, Needs, ProcessorContract, Produces,
    ProgressKind, ProgressReporter, WrittenFile, progress_file_name,
};

/// One bounded file entry streamed into a ZIP archive.
#[derive(Debug, Clone)]
pub struct ZipArchiveEntry {
    pub filename: String,
    pub path: PathBuf,
    pub size_bytes: u64,
}

/// Failure modes for [`write_streaming_zip`].
#[derive(Debug, thiserror::Error)]
pub enum ZipArchiveError {
    #[error("Archive download cancelled")]
    Cancelled,
    #[error("Input file was truncated during archive creation")]
    Truncated,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    IoPath(srec_core::CoreError),
    #[error("Archive operation failed: {0}")]
    Zip(String),
}

/// Stream a snapshot of bounded files into `output` as a deflated ZIP64 archive.
pub fn write_streaming_zip(
    entries: &[ZipArchiveEntry],
    output: impl std::io::Write,
    cancellation: &CancellationToken,
) -> std::result::Result<(), ZipArchiveError> {
    const STREAM_CHUNK_SIZE: usize = 64 * 1024;
    let output = BufWriter::with_capacity(STREAM_CHUNK_SIZE, output);
    let mut zip = ZipWriter::new_stream(output);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut buffer = [0u8; STREAM_CHUNK_SIZE];

    let map_zip_err = |err: zip::result::ZipError| match err {
        zip::result::ZipError::Io(io_err) => ZipArchiveError::Io(io_err),
        other => ZipArchiveError::Zip(other.to_string()),
    };

    for file in entries {
        if cancellation.is_cancelled() {
            return Err(ZipArchiveError::Cancelled);
        }
        let input = File::open(&file.path).map_err(|source| {
            ZipArchiveError::IoPath(srec_core::CoreError::io_path(
                "open log archive input",
                &file.path,
                source,
            ))
        })?;
        // Snapshot each file's scanned length so a growing active log cannot extend the
        // export indefinitely. ZIP64 remains enabled even for initially small log files.
        let mut input = input.take(file.size_bytes);
        zip.start_file(&file.filename, options)
            .map_err(map_zip_err)?;
        while input.limit() > 0 {
            if cancellation.is_cancelled() {
                return Err(ZipArchiveError::Cancelled);
            }
            let read = input.read(&mut buffer).map_err(|source| {
                ZipArchiveError::IoPath(srec_core::CoreError::io_path(
                    "read log archive input",
                    &file.path,
                    source,
                ))
            })?;
            if read == 0 {
                return Err(ZipArchiveError::Truncated);
            }
            std::io::Write::write_all(&mut zip, &buffer[..read])?;
        }
    }

    let mut output = zip.finish().map_err(map_zip_err)?.into_inner();
    std::io::Write::flush(&mut output)?;
    Ok(())
}

/// Default compression level (6 is a good balance between speed and compression).
fn default_compression_level() -> u8 {
    6
}

/// Archive format options.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveFormat {
    /// ZIP archive format.
    #[default]
    Zip,
    /// Gzipped tar archive format.
    TarGz,
}

impl ArchiveFormat {
    /// Get the default file extension for this format.
    fn extension(&self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::TarGz => "tar.gz",
        }
    }
}

/// Configuration for compression operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompressionConfig {
    /// Archive format (zip or tar.gz).
    #[serde(default)]
    pub format: ArchiveFormat,

    /// Compression level (0-9, where 9 is maximum compression).
    /// 0 = no compression, 1 = fastest, 9 = best compression.
    #[serde(default = "default_compression_level")]
    pub compression_level: u8,

    /// Output archive path. If not specified, uses the first output from ProcessorInput
    /// or generates one based on the first input filename.
    pub output_path: Option<String>,

    /// Whether to overwrite existing archive file.
    #[serde(default = "default_true")]
    pub overwrite: bool,

    /// Whether to preserve directory structure in the archive.
    /// If false, all files are placed at the root of the archive.
    #[serde(default)]
    pub preserve_paths: bool,
}

fn default_true() -> bool {
    true
}

const PROGRESS_REPORT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

struct CancelProgressReader<R> {
    inner: R,
    cancel: CancellationToken,
    progress: ProgressReporter,
    bytes_total: u64,
    bytes_done: u64,
    started: Instant,
    last_report_at: Instant,
    files_done: usize,
    files_total: usize,
    /// Name of the input being read, without its directories.
    current_file: Option<String>,
}

struct CompressionProgressContext {
    cancel: CancellationToken,
    progress: ProgressReporter,
    bytes_total: u64,
    bytes_done: u64,
    /// When the job started; its speed covers every byte read since.
    started: Instant,
    files_done: usize,
    files_total: usize,
    current_file: String,
}

impl<R> CancelProgressReader<R> {
    fn new(inner: R, context: CompressionProgressContext) -> Self {
        let CompressionProgressContext {
            cancel,
            progress,
            bytes_total,
            bytes_done,
            started,
            files_done,
            files_total,
            current_file,
        } = context;
        Self {
            inner,
            cancel,
            progress,
            bytes_total,
            bytes_done,
            started,
            last_report_at: Instant::now(),
            files_done,
            files_total,
            current_file: progress_file_name(current_file),
        }
    }

    fn maybe_report(&mut self) {
        if self.last_report_at.elapsed() < PROGRESS_REPORT_INTERVAL {
            return;
        }
        self.last_report_at = Instant::now();

        // An input that grows after the job measured it is read to its end;
        // keep the percentage within bounds.
        let percent = if self.bytes_total == 0 {
            None
        } else {
            Some(((self.bytes_done as f64 / self.bytes_total as f64) * 100.0).min(100.0) as f32)
        };

        let mut snapshot = JobProgressSnapshot::new(ProgressKind::Compression);
        snapshot.percent = percent;
        snapshot.bytes_done = Some(self.bytes_done);
        snapshot.bytes_total = Some(self.bytes_total);
        let speed = self.bytes_done as f64 / self.started.elapsed().as_secs_f64();
        snapshot.speed_bytes_per_sec = Some(speed);
        snapshot.eta_secs = Some(self.bytes_total.saturating_sub(self.bytes_done) as f64 / speed);
        snapshot.files_done = Some(self.files_done as u64);
        snapshot.files_total = Some(self.files_total as u64);
        snapshot.current_file.clone_from(&self.current_file);
        self.progress.report(snapshot);
    }
}

impl<R: Read> Read for CancelProgressReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.is_cancelled() {
            // Copying consumers retry Interrupted; cancellation must terminate them.
            return Err(std::io::Error::other("compression cancelled"));
        }
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.bytes_done = self.bytes_done.saturating_add(n as u64);
            self.maybe_report();
        }
        Ok(n)
    }
}

fn input_not_found(input_path: &str) -> srec_core::CoreError {
    srec_core::CoreError::PipelineError(format!("Input file does not exist: {input_path}"))
}

/// Sum of the input file sizes, the byte total for progress reports.
fn total_input_size(inputs: &[String]) -> Result<u64> {
    let mut total: u64 = 0;
    for input_path in inputs {
        let metadata = std::fs::metadata(input_path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                input_not_found(input_path)
            } else {
                srec_core::CoreError::io_path("reading input metadata", Path::new(input_path), e)
            }
        })?;
        total = total.saturating_add(metadata.len());
    }
    Ok(total)
}

fn open_input(input_path: &str) -> Result<File> {
    File::open(input_path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            input_not_found(input_path)
        } else {
            srec_core::CoreError::io_path("opening input file", Path::new(input_path), e)
        }
    })
}

fn archive_entry_name(input_path: &str, preserve_paths: bool) -> Result<String> {
    let path = Path::new(input_path);
    if !preserve_paths {
        let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
            srec_core::CoreError::PipelineError(format!(
                "Invalid input filename (missing file_name): {}",
                input_path
            ))
        })?;
        return Ok(name.to_string());
    }

    let mut parts: Vec<String> = Vec::new();
    for comp in path.components() {
        match comp {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {}
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {}
            std::path::Component::Normal(s) => {
                parts.push(s.to_string_lossy().to_string());
            }
        }
    }

    if parts.is_empty() {
        return Err(srec_core::CoreError::PipelineError(format!(
            "Invalid input path for archive entry: {}",
            input_path
        )));
    }
    Ok(parts.join("/"))
}

impl Default for CompressionConfig {
    fn default() -> Self {
        Self {
            format: ArchiveFormat::Zip,
            compression_level: default_compression_level(),
            output_path: None,
            overwrite: true,
            preserve_paths: false,
        }
    }
}

/// Processor for creating compressed archives.
///
/// Supports creating ZIP and tar.gz archives from one or more input files.
/// - ZIP archives use the `zip` crate
/// - tar.gz archives use `flate2` and `tar` crates
/// - Multiple input files are bundled into a single archive
pub struct CompressionProcessor;

/// The ending an archive of a single file that is no video keeps in its name.
/// Each file of a recorded part is a run of its own there, so the archive of
/// the chat would otherwise replace that of the video.
fn companion_ending(inputs: &[String]) -> String {
    match inputs {
        [only] if FileKind::of_path(only) != FileKind::Video => Path::new(only)
            .extension()
            .map(|ending| format!(".{}", ending.to_string_lossy()))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

impl CompressionProcessor {
    /// Create a new compression processor.
    pub fn new() -> Self {
        Self
    }

    /// Determine the output archive path based on config and input.
    fn determine_output_path(
        &self,
        inputs: &[String],
        config: &CompressionConfig,
        processor_input: &ProcessorInput,
    ) -> String {
        super::planning::choose_output(
            config.output_path.as_deref(),
            processor_input.outputs.first().map(String::as_str),
            || match inputs.first() {
                Some(first) => super::planning::sibling_output(
                    Path::new(first),
                    "archive",
                    &companion_ending(inputs),
                    config.format.extension(),
                ),
                None => format!("archive.{}", config.format.extension()),
            },
        )
    }

    /// Create a ZIP archive from the input files.
    fn create_zip_archive(
        &self,
        inputs: &[String],
        output_path: &Path,
        config: &CompressionConfig,
        progress: ProgressReporter,
        cancel: CancellationToken,
        started: Instant,
    ) -> Result<(u64, u64)> {
        #[cfg(test)]
        tests::run_before_archive_create_hook(output_path);
        let file = File::create(output_path)
            .map_err(|e| srec_core::CoreError::io_path("creating ZIP archive", output_path, e))?;

        let file = BufWriter::new(file);
        let mut zip = ZipWriter::new(file);

        // Every entry gets ZIP64 sizes: `ZipWriter::write` aborts an entry as soon as more
        // than 4 GiB have been written to it unless the entry was started with `large_file`,
        // and recordings routinely exceed that. Deriving the flag from a stat'ed size instead
        // would still abort on a file that grows between the stat and the `std::io::copy`
        // below, so it is set unconditionally. It costs 40 bytes per entry: a 20-byte ZIP64
        // extended information block in both the local header and the central directory.
        let base_options = SimpleFileOptions::default().large_file(true);

        // Map compression level (0-9) to zip compression method
        let options = if config.compression_level == 0 {
            base_options.compression_method(zip::CompressionMethod::Stored)
        } else {
            // Deflate compression with level
            base_options
                .compression_method(zip::CompressionMethod::Deflated)
                .compression_level(Some(config.compression_level as i64))
        };

        let total_input_size = total_input_size(inputs)?;

        let mut bytes_done: u64 = 0;

        for (idx, input_path) in inputs.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(srec_core::CoreError::PipelineError(
                    "Compression cancelled".to_string(),
                ));
            }

            let archive_name = archive_entry_name(input_path, config.preserve_paths)?;
            debug!("Adding to ZIP: {} as {}", input_path, archive_name);

            let file = open_input(input_path)?;

            let mut reader = CancelProgressReader::new(
                BufReader::new(file),
                CompressionProgressContext {
                    cancel: cancel.clone(),
                    progress: progress.clone(),
                    bytes_total: total_input_size,
                    bytes_done,
                    started,
                    files_done: idx,
                    files_total: inputs.len(),
                    current_file: input_path.clone(),
                },
            );

            // Write to archive
            zip.start_file(&archive_name, options)
                .map_err(|e| match e {
                    zip::result::ZipError::Io(io_err) => {
                        srec_core::CoreError::io_path("starting ZIP entry", output_path, io_err)
                    }
                    other => srec_core::CoreError::PipelineError(format!(
                        "Failed to start ZIP entry: {}",
                        other
                    )),
                })?;

            std::io::copy(&mut reader, &mut zip).map_err(|e| {
                if cancel.is_cancelled() {
                    srec_core::CoreError::PipelineError("Compression cancelled".to_string())
                } else {
                    srec_core::CoreError::io_path(
                        "adding file to ZIP archive",
                        Path::new(input_path),
                        e,
                    )
                }
            })?;
            bytes_done = reader.bytes_done;
        }

        zip.finish().map_err(|e| match e {
            zip::result::ZipError::Io(io_err) => {
                srec_core::CoreError::io_path("finalizing ZIP archive", output_path, io_err)
            }
            other => srec_core::CoreError::PipelineError(format!(
                "Failed to finalize ZIP archive: {}",
                other
            )),
        })?;

        // Get output file size
        let output_size = std::fs::metadata(output_path)
            .map_err(|e| {
                srec_core::CoreError::io_path("reading ZIP archive metadata", output_path, e)
            })?
            .len();

        Ok((total_input_size, output_size))
    }

    /// Create a tar.gz archive from the input files.
    fn create_tar_gz_archive(
        &self,
        inputs: &[String],
        output_path: &Path,
        config: &CompressionConfig,
        progress: ProgressReporter,
        cancel: CancellationToken,
        started: Instant,
    ) -> Result<(u64, u64)> {
        let file = File::create(output_path).map_err(|e| {
            srec_core::CoreError::io_path("creating tar.gz archive", output_path, e)
        })?;

        // Map compression level (0-9) to flate2 Compression
        let compression = match config.compression_level {
            0 => Compression::none(),
            1 => Compression::fast(),
            9 => Compression::best(),
            level => Compression::new(level as u32),
        };

        let encoder = GzEncoder::new(file, compression);
        let mut tar = TarBuilder::new(encoder);

        let total_input_size = total_input_size(inputs)?;

        let mut bytes_done: u64 = 0;

        for (idx, input_path) in inputs.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(srec_core::CoreError::PipelineError(
                    "Compression cancelled".to_string(),
                ));
            }

            let archive_name = archive_entry_name(input_path, config.preserve_paths)?;
            debug!("Adding to tar.gz: {} as {}", input_path, archive_name);

            let mut file = open_input(input_path)?;
            let metadata = file.metadata().map_err(|e| {
                srec_core::CoreError::io_path("reading input metadata", Path::new(input_path), e)
            })?;

            let mut header = tar::Header::new_gnu();
            header.set_size(metadata.len());
            header.set_mode(0o644);
            if let Ok(modified) = metadata.modified()
                && let Ok(duration) = modified.duration_since(std::time::SystemTime::UNIX_EPOCH)
            {
                header.set_mtime(duration.as_secs());
            }

            header.set_cksum();

            let reader = CancelProgressReader::new(
                BufReader::new(&mut file),
                CompressionProgressContext {
                    cancel: cancel.clone(),
                    progress: progress.clone(),
                    bytes_total: total_input_size,
                    bytes_done,
                    started,
                    files_done: idx,
                    files_total: inputs.len(),
                    current_file: input_path.clone(),
                },
            );

            tar.append_data(&mut header, Path::new(&archive_name), reader)
                .map_err(|e| {
                    if cancel.is_cancelled() {
                        srec_core::CoreError::PipelineError("Compression cancelled".to_string())
                    } else {
                        srec_core::CoreError::io_path(
                            "adding file to tar.gz archive",
                            Path::new(input_path),
                            e,
                        )
                    }
                })?;

            bytes_done = bytes_done.saturating_add(metadata.len());
        }

        // Finish the tar archive and get the gzip encoder back
        let encoder = tar
            .into_inner()
            .map_err(|e| srec_core::CoreError::io_path("finalizing tar archive", output_path, e))?;

        // Finish gzip compression
        encoder.finish().map_err(|e| {
            srec_core::CoreError::io_path("finalizing gzip compression", output_path, e)
        })?;

        // Get output file size
        let output_size = std::fs::metadata(output_path)
            .map_err(|e| {
                srec_core::CoreError::io_path("reading tar.gz archive metadata", output_path, e)
            })?
            .len();

        Ok((total_input_size, output_size))
    }

    /// Calculate compression ratio as a percentage.
    fn calculate_compression_ratio(input_size: u64, output_size: u64) -> f64 {
        if input_size == 0 {
            return 0.0;
        }
        (1.0 - (output_size as f64 / input_size as f64)) * 100.0
    }

    fn clamp_compression_level(level: u8) -> Result<u8> {
        if level <= 9 {
            Ok(level)
        } else {
            Err(srec_core::CoreError::PipelineError(format!(
                "Invalid compression_level {} (expected 0..=9)",
                level
            )))
        }
    }
}

impl Default for CompressionProcessor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Processor for CompressionProcessor {
    fn contract(&self) -> ProcessorContract {
        ProcessorContract {
            accepts: &[],
            needs: Needs::Single,
            produces: Produces::Kinds(&[FileKind::Archive]),
            passes_on_skipped: false,
            tools: &[],
            checked: true,
        }
    }

    fn written_file(&self, config: &serde_json::Value) -> Option<WrittenFile> {
        let config: CompressionConfig = super::utils::step_config(config);
        Some(WrittenFile {
            keeps_companion_ending: true,
            distinct_sources: !config.preserve_paths,
            ..WrittenFile::new(MadeFrom::All, FileKind::Archive, config.format.extension())
                .at(config.output_path.as_deref())
                .overwriting(config.overwrite)
        })
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        super::utils::step_config_error::<CompressionConfig>(config).map(ConfigProblem::Ignored)
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Cpu
    }

    fn job_types(&self) -> Vec<&'static str> {
        // "compression" is the name the preset editor writes (frontend VALID_PROCESSORS) and
        // the one the seeded `archive_zip` job preset carries, so it has to be claimable:
        // a job type outside this list is filtered out by every pool's dequeue and never runs.
        // It comes first because the processor list reports the first type as the
        // processor's name and the others as aliases.
        vec!["compression", "compress", "archive"]
    }

    fn name(&self) -> &'static str {
        "CompressionProcessor"
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        let start = Instant::now();

        // Initialize logs
        let mut logs = Vec::new();

        let mut config: CompressionConfig =
            parse_config_or_default(input.config.as_deref(), ctx, "compression", Some(&mut logs));

        config.compression_level = Self::clamp_compression_level(config.compression_level)?;

        // Validate inputs
        if input.inputs.is_empty() {
            let msg = "No input files specified for compression".to_string();
            error!("{}", msg);
            logs.push(JobLogEntry::error(msg.clone()));
            return Err(srec_core::CoreError::PipelineError(msg));
        }

        // Determine output path
        let output_path_str = self.determine_output_path(&input.inputs, &config, input);
        let output_path = PathBuf::from(&output_path_str);

        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| srec_core::CoreError::io_path("create_dir_all", parent, e))?;
        }

        // Check if output exists and handle overwrite
        let output_exists = tokio::fs::try_exists(&output_path)
            .await
            .map_err(|e| srec_core::CoreError::io_path("try_exists", &output_path, e))?;
        if output_exists && !config.overwrite {
            let msg = format!(
                "Output archive already exists and overwrite is disabled: {}",
                output_path.display()
            );
            error!("{}", msg);
            logs.push(JobLogEntry::error(msg.clone()));
            return Err(srec_core::CoreError::PipelineError(msg));
        }

        // Two inputs mapping to one entry name would either abort the ZIP
        // writer part-way or leave only the last file in a tar; refuse the job
        // before any work so the user can enable `preserve_paths` or rename.
        let mut entry_sources: std::collections::HashMap<String, &String> =
            std::collections::HashMap::new();
        for input_path in &input.inputs {
            let entry = archive_entry_name(input_path, config.preserve_paths)?;
            if let Some(earlier) = entry_sources.insert(entry.clone(), input_path) {
                let msg = format!(
                    "Inputs {earlier} and {input_path} would both be stored as {entry} in the archive; enable preserve_paths or rename one of them"
                );
                logs.push(JobLogEntry::error(msg.clone()));
                return Err(srec_core::CoreError::PipelineError(msg));
            }
        }

        let start_msg = format!(
            "Creating {:?} archive with {} files -> {}",
            config.format,
            input.inputs.len(),
            output_path_str
        );
        info!("{}", start_msg);
        logs.push(JobLogEntry::info(start_msg));

        // The archive is written to a staged temp and published by the shared
        // batch, whose no-replace promotion cannot overwrite a file that appeared
        // after the check above when overwriting is disabled.
        let mut batch = OutputBatch::new(&input.inputs, ctx);
        let tmp_path = batch.stage(&output_path, config.overwrite).await?;

        let inputs = input.inputs.clone();
        let config_for_blocking = config.clone();
        let cancel = ctx.cancellation_token.child_token();
        let cancel_on_drop = cancel.clone().drop_guard();
        let progress = ctx.progress.clone();
        // The worker drains the log collector before it releases its slot and
        // forgets the job's staged outputs. Holding a sender in the blocking
        // task keeps both until a cancelled archive build has closed and
        // removed `staged_path`.
        let attempt_activity = ctx.log_sink.clone();
        let staged_path = tmp_path;

        let result = tokio::task::spawn_blocking(move || {
            let _attempt_activity = attempt_activity;
            let outcome = (|| -> Result<(u64, u64)> {
                if cancel.is_cancelled() {
                    return Err(srec_core::CoreError::PipelineError(
                        "Compression cancelled".to_string(),
                    ));
                }

                let processor = CompressionProcessor;
                let sizes = match config_for_blocking.format {
                    ArchiveFormat::Zip => processor.create_zip_archive(
                        &inputs,
                        &staged_path,
                        &config_for_blocking,
                        progress,
                        cancel.clone(),
                        start,
                    ),
                    ArchiveFormat::TarGz => processor.create_tar_gz_archive(
                        &inputs,
                        &staged_path,
                        &config_for_blocking,
                        progress,
                        cancel.clone(),
                        start,
                    ),
                }?;

                if cancel.is_cancelled() {
                    return Err(srec_core::CoreError::PipelineError(
                        "Compression cancelled".to_string(),
                    ));
                }

                Ok(sizes)
            })();

            if outcome.is_err()
                && let Err(err) = srec_core::domain::processor::remove_leftover(&staged_path)
            {
                warn!(
                    path = %staged_path.display(),
                    error = %err,
                    "Failed to remove partial staged archive on compression error"
                );
            }

            outcome
        })
        .await
        .map_err(|e| srec_core::CoreError::Other(format!("Compression worker panicked: {}", e)))?;

        cancel_on_drop.disarm();

        // Add detailed logs for inputs
        for input in &input.inputs {
            logs.push(JobLogEntry::debug(format!(
                "Added file to archive: {}",
                input
            )));
        }

        let (total_input_size, output_size) = match result {
            Ok(sizes) => sizes,
            Err(e) => {
                let msg = format!("Compression failed: {}", e);
                error!("{}", msg);
                logs.push(JobLogEntry::error(msg));
                // Dropping the batch removes the staged archive.
                return Err(e);
            }
        };
        batch.commit().await?;

        let compression_ratio = Self::calculate_compression_ratio(total_input_size, output_size);
        let duration = start.elapsed().as_secs_f64();

        let complete_msg = format!(
            "Compression completed in {:.2}s: {} files -> {} (ratio: {:.1}%)",
            duration,
            input.inputs.len(),
            output_path_str,
            compression_ratio
        );
        info!("{}", complete_msg);
        logs.push(JobLogEntry::info(complete_msg));

        Ok(ProcessorOutput {
            outputs: vec![output_path_str.clone()],
            duration_secs: duration,
            metadata: Some(
                serde_json::json!({
                    "format": format!("{:?}", config.format),
                    "compression_level": config.compression_level,
                    "input_files": input.inputs,
                    "input_count": input.inputs.len(),
                    "total_input_size_bytes": total_input_size,
                    "output_size_bytes": output_size,
                    "compression_ratio_percent": compression_ratio,
                })
                .to_string(),
            ),
            items_produced: vec![output_path_str],
            input_size_bytes: Some(total_input_size),
            output_size_bytes: Some(output_size),
            succeeded_inputs: input.inputs.clone(),
            logs,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use tempfile::TempDir;

    #[test]
    fn cancellation_stops_copy_without_retrying_interrupted_reads() {
        struct BoundedReads<R> {
            inner: R,
            remaining: usize,
        }

        impl<R: Read> Read for BoundedReads<R> {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                assert!(self.remaining > 0, "copy kept retrying cancellation");
                self.remaining -= 1;
                self.inner.read(bytes)
            }
        }

        struct CancelAfterWrite {
            cancel: CancellationToken,
            written: usize,
        }

        impl Write for CancelAfterWrite {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.written += bytes.len();
                self.cancel.cancel();
                Ok(bytes.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let cancel = CancellationToken::new();
        let input_size = 1024 * 1024;
        let mut reader = BoundedReads {
            inner: CancelProgressReader::new(
                std::io::Cursor::new(vec![42; input_size]),
                CompressionProgressContext {
                    cancel: cancel.clone(),
                    progress: ProgressReporter::noop("cancel-copy"),
                    bytes_total: input_size as u64,
                    bytes_done: 0,
                    started: Instant::now(),
                    files_done: 0,
                    files_total: 1,
                    current_file: "input".into(),
                },
            ),
            remaining: 8,
        };
        let mut writer = CancelAfterWrite { cancel, written: 0 };

        let error = std::io::copy(&mut reader, &mut writer).unwrap_err();

        assert_eq!(error.to_string(), "compression cancelled");
        assert!(writer.written > 0 && writer.written < input_size);
        assert_eq!(reader.inner.bytes_done, writer.written as u64);
    }

    /// Returns the extra-field bytes of the ZIP local file header that starts at byte 0 of
    /// `archive`. The fixed part of a local file header is 30 bytes, with the file name
    /// length at offset 26 and the extra field length at offset 28.
    fn first_local_header_extra_field(archive: &[u8]) -> &[u8] {
        assert_eq!(&archive[0..4], b"PK\x03\x04", "not a local file header");
        let name_len = u16::from_le_bytes([archive[26], archive[27]]) as usize;
        let extra_len = u16::from_le_bytes([archive[28], archive[29]]) as usize;
        let start = 30 + name_len;
        &archive[start..start + extra_len]
    }

    /// Whether `extra` holds a ZIP64 extended information field (header id 0x0001). Extra
    /// fields are a sequence of 2-byte id, 2-byte payload length, payload.
    fn has_zip64_extra_field(extra: &[u8]) -> bool {
        let mut pos = 0;
        while pos + 4 <= extra.len() {
            let id = u16::from_le_bytes([extra[pos], extra[pos + 1]]);
            let len = u16::from_le_bytes([extra[pos + 2], extra[pos + 3]]) as usize;
            if id == 0x0001 {
                return true;
            }
            pos += 4 + len;
        }
        false
    }

    /// Runs the processor over one small text file with `format: zip` at
    /// `compression_level`, returning the bytes of the archive it wrote.
    async fn zip_archive_bytes(compression_level: u8) -> Vec<u8> {
        let temp_dir = TempDir::new().unwrap();
        let input_path = temp_dir.path().join("input.txt");
        let output_path = temp_dir.path().join("output.zip");

        std::fs::write(&input_path, "test content for compression").unwrap();

        let processor = CompressionProcessor::new();
        let ctx = ProcessorContext::noop("test");
        let input = ProcessorInput {
            inputs: vec![input_path.to_string_lossy().to_string()],
            outputs: vec![output_path.to_string_lossy().to_string()],
            config: Some(
                serde_json::json!({"format": "zip", "compression_level": compression_level})
                    .to_string(),
            ),
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        processor.process(&input, &ctx).await.unwrap();

        std::fs::read(&output_path).unwrap()
    }

    /// Asserts the sole entry of `archive` was started with `large_file` and still reads
    /// back. That option forces a ZIP64 extended information field into the local header
    /// even for a tiny entry; without it `ZipWriter` aborts an entry past 4 GiB.
    fn assert_entry_carries_zip64_sizes(archive: Vec<u8>) {
        assert!(
            has_zip64_extra_field(first_local_header_extra_field(&archive)),
            "ZIP entries must be started with the large-file option"
        );

        // The ZIP64 headers must still round-trip through an ordinary reader.
        let mut reader = zip::ZipArchive::new(std::io::Cursor::new(archive)).unwrap();
        let mut entry = reader.by_name("input.txt").unwrap();
        let mut content = String::new();
        entry.read_to_string(&mut content).unwrap();
        assert_eq!(content, "test content for compression");
    }

    #[tokio::test]
    async fn test_deflated_zip_entries_carry_zip64_sizes() {
        // Non-zero levels take the `CompressionMethod::Deflated` arm of `create_zip_archive`;
        // 6 is what the seeded `archive_zip` preset asks for.
        assert_entry_carries_zip64_sizes(zip_archive_bytes(6).await);
    }

    #[tokio::test]
    async fn test_create_tar_gz_archive_multiple_files() {
        let temp_dir = TempDir::new().unwrap();
        let input1 = temp_dir.path().join("file1.txt");
        let input2 = temp_dir.path().join("file2.txt");
        let output_path = temp_dir.path().join("output.tar.gz");

        // Create input files
        std::fs::write(&input1, "content of file 1").unwrap();
        std::fs::write(&input2, "content of file 2").unwrap();

        let processor = CompressionProcessor::new();
        let ctx = ProcessorContext::noop("test");
        let input = ProcessorInput {
            inputs: vec![
                input1.to_string_lossy().to_string(),
                input2.to_string_lossy().to_string(),
            ],
            outputs: vec![output_path.to_string_lossy().to_string()],
            config: Some(serde_json::json!({"format": "targz"}).to_string()),
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let output = processor.process(&input, &ctx).await.unwrap();

        // Verify archive was created
        assert!(output_path.exists());

        // Verify metadata contains file count
        let metadata: serde_json::Value =
            serde_json::from_str(output.metadata.as_ref().unwrap()).unwrap();
        assert_eq!(metadata["input_count"], 2);
    }

    #[tokio::test]
    async fn test_overwrite_disabled() {
        let temp_dir = TempDir::new().unwrap();
        let input_path = temp_dir.path().join("input.txt");
        let output_path = temp_dir.path().join("output.zip");

        // Create input and existing output
        std::fs::write(&input_path, "test content").unwrap();
        std::fs::write(&output_path, "existing archive").unwrap();

        let processor = CompressionProcessor::new();
        let ctx = ProcessorContext::noop("test");
        let input = ProcessorInput {
            inputs: vec![input_path.to_string_lossy().to_string()],
            outputs: vec![output_path.to_string_lossy().to_string()],
            config: Some(serde_json::json!({"overwrite": false}).to_string()),
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let result = processor.process(&input, &ctx).await;
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.to_string().contains("already exists"));
    }

    /// Two inputs with the same file name cannot share one archive entry; the
    /// job is refused before any archive is written, and `preserve_paths`
    /// resolves the collision.
    #[tokio::test]
    async fn duplicate_entry_names_are_refused_before_writing() {
        let temp_dir = TempDir::new().unwrap();
        let first = temp_dir.path().join("a").join("rec.mp4");
        let second = temp_dir.path().join("b").join("rec.mp4");
        for path in [&first, &second] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"video").unwrap();
        }
        let output_path = temp_dir.path().join("recordings.zip");
        let processor = CompressionProcessor::new();
        let ctx = ProcessorContext::noop("test");
        let mut input = ProcessorInput {
            inputs: vec![
                first.to_string_lossy().into_owned(),
                second.to_string_lossy().into_owned(),
            ],
            outputs: vec![output_path.to_string_lossy().into_owned()],
            config: None,
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let error = processor.process(&input, &ctx).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("would both be stored as rec.mp4"),
            "{error}"
        );
        assert!(!output_path.exists());
        assert!(!std::fs::read_dir(temp_dir.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp-")
        }));

        input.config = Some(serde_json::json!({ "preserve_paths": true }).to_string());
        let output = processor.process(&input, &ctx).await.unwrap();
        assert_eq!(output.outputs, vec![output_path.to_string_lossy()]);
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&output_path).unwrap()).unwrap();
        let mut names: Vec<String> = (0..archive.len())
            .map(|index| {
                archive
                    .by_index(index)
                    .unwrap()
                    .name()
                    .unwrap()
                    .into_owned()
            })
            .collect();
        names.sort();
        assert!(names[0].ends_with("a/rec.mp4"), "{names:?}");
        assert!(names[1].ends_with("b/rec.mp4"), "{names:?}");
    }

    type ArchiveCreateHook = Box<dyn FnOnce() + Send>;
    type ArchiveCreateHookMap = std::collections::HashMap<std::path::PathBuf, ArchiveCreateHook>;

    /// Keyed by the archive's directory, which is unique to one test.
    static ARCHIVE_CREATE_HOOKS: std::sync::LazyLock<parking_lot::Mutex<ArchiveCreateHookMap>> =
        std::sync::LazyLock::new(|| parking_lot::Mutex::new(std::collections::HashMap::new()));

    pub(super) fn run_before_archive_create_hook(output_path: &Path) {
        let hook = output_path
            .parent()
            .and_then(|dir| ARCHIVE_CREATE_HOOKS.lock().remove(dir));
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Under `segment` the video and the chat of a part are runs of their own.
    #[tokio::test]
    async fn the_archives_of_a_video_and_its_chat_do_not_replace_each_other() {
        let temp_dir = TempDir::new().unwrap();
        let mut archives = Vec::new();
        for name in ["part.flv", "part.xml"] {
            let path = temp_dir.path().join(name);
            std::fs::write(&path, name).unwrap();
            let input = ProcessorInput {
                inputs: vec![path.to_string_lossy().into_owned()],
                ..Default::default()
            };
            let output = CompressionProcessor::new()
                .process(&input, &ProcessorContext::noop("test"))
                .await
                .unwrap();
            archives.extend(output.outputs);
        }
        let names: Vec<_> = archives
            .iter()
            .map(|path| Path::new(path).file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["part.zip", "part.xml.zip"]);
        assert!(archives.iter().all(|path| Path::new(path).exists()));
    }

    #[tokio::test]
    async fn cancelled_compression_holds_its_log_sink_and_removes_the_archive_it_staged() {
        let temp_dir = TempDir::new().unwrap();
        let input_path = temp_dir.path().join("input.txt");
        let output_path = temp_dir.path().join("output.zip");
        std::fs::write(&input_path, b"payload").unwrap();

        let (opened_tx, opened_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
        ARCHIVE_CREATE_HOOKS.lock().insert(
            temp_dir.path().to_path_buf(),
            Box::new(move || {
                let _ = opened_tx.send(());
                let _ = release_rx.recv_timeout(std::time::Duration::from_secs(5));
            }),
        );

        let (log_tx, mut log_rx) = tokio::sync::mpsc::channel(8);
        let ctx = ProcessorContext::new(
            "compress-cancel",
            srec_core::domain::processor::ProgressReporter::noop("compress-cancel"),
            crate::processors::JobLogSink::new(
                log_tx,
                std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            ),
            tokio_util::sync::CancellationToken::new(),
        );
        let processor = CompressionProcessor::new();
        let input = ProcessorInput {
            inputs: vec![input_path.to_string_lossy().into_owned()],
            outputs: vec![output_path.to_string_lossy().into_owned()],
            config: Some(serde_json::json!({"format": "zip"}).to_string()),
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let mut running = Box::pin(processor.process(&input, &ctx));
        tokio::select! {
            res = &mut running => panic!("compression finished before hook released: {res:?}"),
            opened = tokio::time::timeout(std::time::Duration::from_secs(5), opened_rx) => {
                opened.unwrap().unwrap();
            }
        }
        // Drop the future and the caller's context while the blocking worker is
        // about to create the staged `.tmp-*` archive. The archive is then
        // written after the future's own cleanup has run, so only the worker
        // can remove it.
        drop(running);
        drop(ctx);
        // The dropped future queued its own removal of the staged path. A task
        // queued behind it gives that removal time to find nothing yet.
        tokio::task::spawn_blocking(|| {}).await.unwrap();

        // Drain any initial info log lines; the channel must stay open (not Disconnected)
        // while the blocking archive worker is still running.
        loop {
            match log_rx.try_recv() {
                Ok(_) => continue,
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    panic!("log_sink dropped before blocking archive worker exited");
                }
            }
        }

        release_tx.send(()).unwrap();
        while tokio::time::timeout(std::time::Duration::from_secs(5), log_rx.recv())
            .await
            .unwrap()
            .is_some()
        {}
        assert!(!output_path.exists());
        assert!(!std::fs::read_dir(temp_dir.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp-")
        }));
    }
}
