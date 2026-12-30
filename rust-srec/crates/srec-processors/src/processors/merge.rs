//! Video merge (concatenation) processor for combining same-codec recording parts.
//!
//! Designed for the session-complete stage (`Stream ended`): concatenates
//! multiple video parts from one recording session into a single file using
//! FFmpeg's `concat` demuxer (`-c copy`, no re-encoding). When fewer than two
//! videos arrive, or their tracks do not fit together, the inputs pass through
//! unchanged. A part that has both its recording and a video the paired stage
//! made from it is joined once, as the latter; the recording is neither handed
//! on nor deleted. If those videos do not fit the other parts, the recordings
//! are joined and the paired videos handed on.
//!
//! The chat files of the joined parts become one file as well, named like the
//! merged video and with its times. It is handed on in their place.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tracing::{debug, info, warn};

mod chat;
mod flv_timing;
mod tracks;

use super::content_check::ContentCheck;
use super::outputs::{OutputBatch, TempOutputGuard, output_size};
use super::paths::{
    CasePolicy, remux_command_path as make_absolute, remux_comparison_key as comparison_key,
    spelling_equal,
};
use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
};
use super::utils::{ensure_inputs_exist, get_extension, is_video, parse_config_or_default};
use crate::tool_support::CaptureError;
use chat::ChatJoin;
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileFlow, FileKind, JobLogEntry, MadeFrom, MergeParts, Needs, PartVideo, ProcessorContract,
    Produces, SkipReason, SkippedInput, Tool, VideoRole, WrittenFile,
};
use tracks::{Checked, Fit, Rewrap};

fn default_true() -> bool {
    true
}

/// Configuration for the video merge processor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeConfig {
    /// Output container format (e.g., `"mp4"`, `"mkv"`, `"flv"`, `"ts"`).
    /// When omitted, uses the first video input's container extension.
    #[serde(default)]
    pub format: Option<String>,

    /// Optional output file path template. Supports placeholders such as
    /// `{streamer}`, `{title}`, `%Y%m%d`. When omitted, writes next to the
    /// first video part as `<first_stem>_merged.<ext>` (or uses an explicit
    /// job output override when given).
    #[serde(default)]
    pub output_path: Option<String>,

    /// Add `-movflags +faststart` when writing MP4/MOV outputs so playback
    /// starts without reading the end of the file. Defaults to true.
    #[serde(default = "default_true")]
    pub faststart: bool,

    /// Overwrite an existing output file. Defaults to true.
    #[serde(default = "default_true")]
    pub overwrite: bool,

    /// Delete the merged source video segments once the merged output is
    /// published. Defaults to false.
    #[serde(default)]
    pub remove_input_on_success: bool,

    /// Join the chat `.xml` files of the parts into one next to the merged
    /// video. Defaults to true.
    #[serde(default = "default_true")]
    pub merge_chat: bool,

    /// Delete the parts' chat files once all of their content is in the joined
    /// one. Defaults to false.
    #[serde(default)]
    pub delete_source_xml_on_success: bool,

    /// Pass non-video inputs (such as chat `.xml`, subtitles `.ass`, or
    /// thumbnails `.jpg`) through to downstream steps alongside the merged
    /// video. Defaults to true.
    #[serde(default = "default_true")]
    pub passthrough_non_video: bool,

    /// Extra FFmpeg arguments appended before the output path.
    #[serde(default)]
    pub extra_args: Vec<String>,
}

impl Default for MergeConfig {
    fn default() -> Self {
        Self {
            format: None,
            output_path: None,
            faststart: true,
            overwrite: true,
            remove_input_on_success: false,
            merge_chat: true,
            delete_source_xml_on_success: false,
            passthrough_non_video: true,
            extra_args: Vec::new(),
        }
    }
}

/// Video parts that FFmpeg can join by stream copy.
struct Joinable {
    /// Absolute paths of the parts.
    sources: Vec<String>,
    /// The files FFmpeg reads: each source, or its rewrapped copy.
    readable: Vec<String>,
    /// Removes the rewrapped copies.
    _copies: Vec<TempOutputGuard>,
    /// Whether the tracks are known to fit. Joining unchecked parts can lose
    /// tracks without an error.
    checked: bool,
    /// Length of each part in seconds, as FFmpeg reads it. Empty if unchecked.
    durations: Vec<Option<f64>>,
    output_path: String,
    output_ext: String,
}

/// The chat file that goes with the merged video.
struct JoinedChat {
    path: String,
    /// The chat files of the parts it was made from.
    sources: Vec<String>,
    /// Whether it has all of their content.
    complete: bool,
}

/// Processor that concatenates same-codec video parts with FFmpeg's `concat`
/// demuxer without re-encoding.
pub struct MergeProcessor {
    ffmpeg_path: String,
    ffprobe_path: String,
}

impl MergeProcessor {
    /// Create a new merge processor using `FFMPEG_PATH` and `FFPROBE_PATH`, or
    /// `ffmpeg` and `ffprobe` on `PATH`.
    pub fn new() -> Self {
        Self {
            ffmpeg_path: srec_core::utils::tools::resolve(None, "FFMPEG_PATH", "ffmpeg"),
            ffprobe_path: srec_core::utils::tools::resolve(None, "FFPROBE_PATH", "ffprobe"),
        }
    }

    /// Create a merge processor running specific FFmpeg and ffprobe binaries.
    pub fn with_tool_paths(ffmpeg: impl Into<String>, ffprobe: impl Into<String>) -> Self {
        Self {
            ffmpeg_path: ffmpeg.into(),
            ffprobe_path: ffprobe.into(),
        }
    }

    /// A completed merge that wrote nothing and hands `videos` on unchanged,
    /// with `non_videos` if the config says so.
    fn skipped(
        config: &MergeConfig,
        videos: Vec<String>,
        non_videos: Vec<String>,
        reason: SkipReason,
        reason_key: &str,
        start: Instant,
        logs: Vec<JobLogEntry>,
    ) -> ProcessorOutput {
        ProcessorOutput {
            outputs: if config.passthrough_non_video {
                videos.iter().cloned().chain(non_videos).collect()
            } else {
                videos.clone()
            },
            duration_secs: start.elapsed().as_secs_f64(),
            metadata: Some(
                serde_json::json!({
                    "status": "skipped",
                    "reason": reason_key,
                    "video_inputs": videos.len(),
                })
                .to_string(),
            ),
            skipped_inputs: videos
                .into_iter()
                .map(|video| SkippedInput::new(video, reason, true))
                .collect(),
            logs,
            ..Default::default()
        }
    }

    fn log_left_out(videos: &[String], logs: &mut Vec<JobLogEntry>) {
        for video in videos {
            logs.push(JobLogEntry::info(format!(
                "Leaving out {video}: another video of the same part is used instead"
            )));
        }
    }

    /// Map container extensions to FFmpeg muxer names.
    fn normalize_format(format: &str) -> &str {
        match format.to_ascii_lowercase().as_str() {
            "mkv" => "matroska",
            "ts" | "m2ts" | "mts" => "mpegts",
            "mp4" | "m4v" => "mp4",
            "ogg" | "ogv" => "ogg",
            "wmv" | "asf" => "asf",
            _ => format,
        }
    }

    /// Format an FFmpeg concat demuxer `file '...'` manifest entry. Strips any
    /// Windows verbatim `\\?\` drive prefix that `canonicalize` can add to
    /// relative inputs, and rejects paths containing line breaks because the
    /// concat list format is line-oriented.
    fn concat_list_line(path: &str) -> Result<String> {
        if path.contains(['\n', '\r']) {
            return Err(srec_core::CoreError::Validation(format!(
                "Cannot merge path containing a newline: {path:?}"
            )));
        }
        let cleaned = if cfg!(windows) {
            path.strip_prefix(r"\\?\")
                .filter(|rest| !rest.starts_with(r"UNC\"))
                .unwrap_or(path)
        } else {
            path
        };
        let escaped = cleaned.replace('\'', "'\\''");
        Ok(format!("file '{escaped}'\n"))
    }

    /// How long each FLV part has to take in the joined video, in seconds, for
    /// the next one to continue it without a gap.
    ///
    /// Probes each file's head and tail timestamps in O(1). `None` for the last
    /// part and for any pair that does not probe cleanly.
    async fn flv_durations(absolute_videos: &[String]) -> Result<Vec<Option<f64>>> {
        let flv_paths: Vec<Option<PathBuf>> = absolute_videos
            .iter()
            .map(|path| {
                get_extension(path)
                    .filter(|ext| ext == "flv")
                    .map(|_| PathBuf::from(path))
            })
            .collect();
        if flv_paths.iter().all(Option::is_none) {
            return Ok(vec![None; absolute_videos.len()]);
        }
        let timings: Vec<Option<flv_timing::FlvBoundaryTiming>> =
            tokio::task::spawn_blocking(move || {
                flv_paths
                    .into_iter()
                    .map(|path| path.and_then(|p| flv_timing::probe_flv_boundary(&p)))
                    .collect()
            })
            .await
            .map_err(|error| {
                srec_core::CoreError::PipelineError(format!(
                    "FLV boundary timing probe task failed: {error}"
                ))
            })?;
        Ok((0..timings.len())
            .map(|index| {
                let current = timings[index].as_ref()?;
                let next = timings.get(index + 1)?.as_ref()?;
                flv_timing::concat_duration_secs(current, next)
            })
            .collect())
    }

    /// Build the FFmpeg `concat` manifest for `absolute_videos`.
    ///
    /// An explicit `duration` from `flv_durations` prevents FFmpeg's `concat`
    /// demuxer from misaligning joins when video carries a positive composition
    /// time offset (`CTS`) or when container `onMetaData.duration` omits the
    /// final frame's span.
    fn build_concat_manifest(
        absolute_videos: &[String],
        flv_durations: &[Option<f64>],
    ) -> Result<String> {
        let mut list_body = String::new();
        for (video, duration) in absolute_videos.iter().zip(flv_durations) {
            list_body.push_str(&Self::concat_list_line(video)?);
            if let Some(duration_secs) = duration {
                list_body.push_str(&format!("duration {duration_secs:.6}\n"));
            }
        }
        Ok(list_body)
    }

    /// Determine the destination path and normalized extension for the merged
    /// file, ensuring it never collides with any source video path.
    async fn determine_output_path(
        videos: &[String],
        config: &MergeConfig,
        input: &ProcessorInput,
    ) -> Result<(String, String)> {
        let configured = config
            .output_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(|template| {
                let ts_ms = input
                    .session_start
                    .unwrap_or(input.created_at)
                    .as_millisecond();
                input.expand_placeholders(template, Some(ts_ms))
            });

        let explicit = input
            .outputs
            .first()
            .map(|path| path.trim())
            .filter(|path| !path.is_empty());

        let first_ext = videos
            .first()
            .and_then(|path| get_extension(path))
            .unwrap_or_else(|| "mp4".to_string());
        let configured_format = config
            .format
            .as_deref()
            .map(str::trim)
            .filter(|fmt| !fmt.is_empty())
            .map(|fmt| fmt.trim_start_matches('.').to_ascii_lowercase());

        let target_ext = configured_format
            .clone()
            .unwrap_or_else(|| first_ext.clone());

        let chosen = super::planning::choose_output(configured.as_deref(), explicit, || {
            super::planning::sibling_output(Path::new(&videos[0]), "merged", "_merged", &target_ext)
        });

        let abs_output = make_absolute(&chosen).await;
        let output_key = comparison_key(&abs_output).await;

        for video in videos {
            let video_key = comparison_key(video).await;
            if spelling_equal(&output_key, &video_key, CasePolicy::WindowsAndMacOs) {
                return Err(srec_core::CoreError::PipelineError(format!(
                    "Merge output path '{chosen}' must not be the same as an input video"
                )));
            }
        }

        let final_ext = configured_format
            .or_else(|| get_extension(&abs_output))
            .unwrap_or(target_ext);

        Ok((abs_output, final_ext))
    }

    /// Finds out how `videos` can be joined and prepares the files for it. The
    /// inner error tells why they cannot be.
    async fn prepare(
        &self,
        videos: &[String],
        config: &MergeConfig,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
        logs: &mut Vec<JobLogEntry>,
    ) -> Result<std::result::Result<Joinable, String>> {
        ensure_inputs_exist(videos).await?;
        let mut sources = Vec::with_capacity(videos.len());
        for video in videos {
            sources.push(make_absolute(video).await);
        }
        let misfit = |index: usize, reason: String| {
            format!(
                "{} cannot be joined to {} without re-encoding, because {reason}",
                videos[index], videos[0]
            )
        };

        let mut rewraps = Vec::new();
        let mut checked = true;
        let mut durations = Vec::new();
        match self.check_tracks(&sources, ctx, logs).await? {
            Some(parts) => {
                durations = parts.durations;
                match parts.fit {
                    Fit::Direct => {}
                    Fit::Rewrapped(plan) => rewraps = plan,
                    Fit::Misfit { index, reason } => return Ok(Err(misfit(index, reason))),
                }
            }
            None => checked = false,
        }

        let (output_path, output_ext) = Self::determine_output_path(videos, config, input).await?;
        let output = Path::new(&output_path);
        if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| srec_core::CoreError::io_path("create_dir_all", parent, error))?;
        }
        let output_exists = tokio::fs::try_exists(output)
            .await
            .map_err(|error| srec_core::CoreError::io_path("try_exists", output, error))?;
        if !config.overwrite && output_exists {
            return Err(srec_core::CoreError::PipelineError(format!(
                "Merge output file already exists and overwrite is disabled: {output_path}"
            )));
        }

        let mut readable = sources.clone();
        let mut copies = Vec::with_capacity(rewraps.len());
        for rewrap in rewraps {
            let msg = format!(
                "Rewrapping {} without re-encoding, so its tracks match the other parts",
                videos[rewrap.index]
            );
            info!("{msg}");
            logs.push(JobLogEntry::info(msg));
            let copy =
                TempOutputGuard::recorded(&output.with_extension("mp4"), &ctx.staged_outputs).await;
            let args = Self::rewrap_args(&sources[rewrap.index], &rewrap, copy.path());
            self.run_ffmpeg(&args, ctx, logs).await?;
            readable[rewrap.index] = copy.path().to_string_lossy().into_owned();
            copies.push(copy);
        }
        if !copies.is_empty() {
            durations.clear();
            match self.check_tracks(&readable, ctx, logs).await? {
                Some(parts) => {
                    durations = parts.durations;
                    match parts.fit {
                        Fit::Direct => {}
                        Fit::Misfit { index, reason } => return Ok(Err(misfit(index, reason))),
                        Fit::Rewrapped(plan) => {
                            let index = plan.first().map_or(0, |rewrap| rewrap.index);
                            let reason = "their tracks are timed differently".to_owned();
                            return Ok(Err(misfit(index, reason)));
                        }
                    }
                }
                None => checked = false,
            }
        }

        Ok(Ok(Joinable {
            sources,
            readable,
            _copies: copies,
            checked,
            durations,
            output_path,
            output_ext,
        }))
    }

    /// `None` if the tracks cannot be read, for example without `ffprobe`.
    async fn check_tracks(
        &self,
        videos: &[String],
        ctx: &ProcessorContext,
        logs: &mut Vec<JobLogEntry>,
    ) -> Result<Option<Checked>> {
        let cancel = &ctx.cancellation_token;
        match tracks::check(&self.ffmpeg_path, &self.ffprobe_path, videos, cancel).await {
            Ok(checked) => Ok(Some(checked)),
            Err(CaptureError::Cancelled) => Err(srec_core::CoreError::PipelineError(
                "Merge cancelled while checking the video parts".to_string(),
            )),
            Err(error) => {
                let msg = format!(
                    "Could not check whether the video parts fit together ({}); merging them and keeping the source files",
                    error.into_core_error("ffprobe")
                );
                warn!("{msg}");
                logs.push(JobLogEntry::warn(msg));
                Ok(None)
            }
        }
    }

    /// Runs FFmpeg and fails with its last error message if it does.
    async fn run_ffmpeg(
        &self,
        args: &[String],
        ctx: &ProcessorContext,
        logs: &mut Vec<JobLogEntry>,
    ) -> Result<f64> {
        debug!("FFmpeg merge args: {:?}", args);
        let mut cmd = Command::new(&self.ffmpeg_path);
        srec_core::utils::configure_ffmpeg_locale(&mut cmd);
        cmd.args(args);
        let output = super::utils::run_ffmpeg_with_progress(
            &mut cmd,
            &ctx.progress,
            Some(ctx.log_sink.clone()),
            None,
        )
        .await?;
        logs.extend(output.logs);
        if !output.status.success() {
            let error_msg = logs
                .iter()
                .rfind(|entry| entry.level == srec_core::domain::processor::LogLevel::Error)
                .map(|entry| entry.message.clone())
                .unwrap_or_else(|| "Unknown ffmpeg error".to_string());
            ctx.error(format!("ffmpeg merge failed: {error_msg}"));
            return Err(srec_core::CoreError::Other(format!(
                "ffmpeg merge failed with exit code {}: {error_msg}",
                output.status.code().unwrap_or(-1),
            )));
        }
        Ok(output.duration)
    }

    /// Adds the joined chat of `parts` to `batch`. When that is not possible, the
    /// parts keep their chat files, and the video is merged all the same.
    async fn join_chat(
        parts: &chat::Parts<'_>,
        companions: &[String],
        video: &Path,
        config: &MergeConfig,
        batch: &mut OutputBatch,
        logs: &mut Vec<JobLogEntry>,
    ) -> Option<JoinedChat> {
        let mut keep = |reason: String| {
            let msg = format!("Not merging the chat, its files are kept: {reason}");
            warn!("{msg}");
            logs.push(JobLogEntry::warn(msg));
            None
        };
        let join = match ChatJoin::plan(parts, companions) {
            Ok(join) => join?,
            Err(reason) => return keep(reason),
        };
        let output = chat::output_path(video, companions, parts.manifest).await;
        if !config.overwrite && matches!(tokio::fs::try_exists(&output).await, Ok(true)) {
            return keep(format!(
                "{} already exists and overwrite is disabled",
                output.display()
            ));
        }
        let sources = join.sources.clone();
        let report = match join.stage(batch, &output, config.overwrite).await {
            Ok(report) => report,
            Err(error) => return keep(error.to_string()),
        };
        for path in &report.incomplete {
            let msg = format!(
                "Some of the chat in {} could not be read and is missing from the merged chat; the file is kept",
                path.display()
            );
            warn!("{msg}");
            logs.push(JobLogEntry::warn(msg));
        }
        let path = output.to_string_lossy().into_owned();
        logs.push(JobLogEntry::info(format!(
            "Merged {} chat files with {} messages: {path}",
            sources.len(),
            report.messages
        )));
        Some(JoinedChat {
            path,
            sources,
            complete: report.incomplete.is_empty(),
        })
    }

    fn rewrap_args(source: &str, rewrap: &Rewrap, copy: &Path) -> Vec<String> {
        let mut args: Vec<String> = ["-y", "-hide_banner", "-nostats", "-loglevel", "info"]
            .into_iter()
            .chain(["-progress", "pipe:1", "-i", source])
            .map(str::to_owned)
            .collect();
        for track in &rewrap.tracks {
            args.extend(["-map".to_owned(), format!("0:{track}")]);
        }
        args.extend(["-c".to_owned(), "copy".to_owned()]);
        if let Some(timescale) = rewrap.video_timescale {
            args.extend(["-video_track_timescale".to_owned(), timescale.to_string()]);
        }
        args.extend(["-f".to_owned(), "mp4".to_owned()]);
        args.push(copy.to_string_lossy().into_owned());
        args
    }

    fn build_args(
        list_path: &Path,
        staged_output: &Path,
        ext: &str,
        config: &MergeConfig,
    ) -> Vec<String> {
        let mut args = Vec::with_capacity(20);
        // The destination is a fresh private temporary file owned by OutputBatch.
        args.push("-y".to_string());
        args.push("-hide_banner".to_string());
        args.push("-nostats".to_string());
        args.extend(["-loglevel".to_string(), "info".to_string()]);
        args.extend(["-progress".to_string(), "pipe:1".to_string()]);
        args.extend([
            "-f".to_string(),
            "concat".to_string(),
            "-safe".to_string(),
            "0".to_string(),
            "-i".to_string(),
            list_path.to_string_lossy().into_owned(),
            "-c".to_string(),
            "copy".to_string(),
        ]);

        if config.faststart && matches!(ext, "mp4" | "mov" | "m4v") {
            args.extend(["-movflags".to_string(), "+faststart".to_string()]);
        }

        if let Some(format) = config
            .format
            .as_deref()
            .map(str::trim)
            .filter(|fmt| !fmt.is_empty())
        {
            let clean = format.trim_start_matches('.');
            args.extend(["-f".to_string(), Self::normalize_format(clean).to_string()]);
        } else if staged_output.extension().is_none() {
            args.extend(["-f".to_string(), Self::normalize_format(ext).to_string()]);
        }

        args.extend(config.extra_args.iter().cloned());
        args.push(staged_output.to_string_lossy().into_owned());
        args
    }
}

impl Default for MergeProcessor {
    fn default() -> Self {
        Self::new()
    }
}

fn dedup_preserve_order(paths: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for path in paths {
        if seen.insert(path.clone()) {
            out.push(path);
        }
    }
    out
}

#[async_trait]
impl Processor for MergeProcessor {
    fn contract(&self) -> ProcessorContract {
        ProcessorContract {
            accepts: &[FileKind::Video],
            needs: Needs::AllParts,
            produces: Produces::SameKind,
            passes_on_skipped: true,
            tools: &[Tool::Ffmpeg],
            checked: true,
        }
    }

    fn file_flow(&self, config: &serde_json::Value) -> FileFlow {
        let config: MergeConfig = super::utils::step_config(config);
        let removes_chat = config.merge_chat && config.delete_source_xml_on_success;
        FileFlow {
            passes_on_skipped: config.passthrough_non_video,
            removed_kinds: match (config.remove_input_on_success, removes_chat) {
                (true, true) => &[FileKind::Video, FileKind::Chat],
                (false, true) => &[FileKind::Chat],
                _ => &[FileKind::Video],
            },
            ..FileFlow::of(&self.contract())
        }
        .removing_sources("delete_source_xml_on_success", removes_chat)
        .removing_sources("remove_input_on_success", config.remove_input_on_success)
    }

    fn written_file(&self, config: &serde_json::Value) -> Option<WrittenFile> {
        let config: MergeConfig = super::utils::step_config(config);
        Some(WrittenFile {
            joins_danmu: config.merge_chat,
            ..WrittenFile::version(MadeFrom::Parts, VideoRole::Merged, config.format.as_deref())
                .with_suffix("_merged")
                .at(config.output_path.as_deref())
                .overwriting(config.overwrite)
        })
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        super::utils::step_config_error::<MergeConfig>(config).map(ConfigProblem::Ignored)
    }

    fn tool_command(&self, tool: Tool, _config: Option<&str>) -> Option<String> {
        (tool == Tool::Ffmpeg).then(|| self.ffmpeg_path.clone())
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Cpu
    }

    fn job_types(&self) -> Vec<&'static str> {
        vec!["merge", "concat", "join"]
    }

    fn name(&self) -> &'static str {
        "MergeProcessor"
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        let start = Instant::now();
        let mut logs = Vec::new();

        let config: MergeConfig =
            parse_config_or_default(input.config.as_deref(), ctx, "merge", Some(&mut logs));

        if input.inputs.is_empty() {
            return Err(srec_core::CoreError::PipelineError(
                "No input files specified for merge".to_string(),
            ));
        }

        let mut raw_videos = Vec::new();
        let mut non_videos = Vec::new();
        for path in &input.inputs {
            let ext = get_extension(path).unwrap_or_default();
            if is_video(&ext) {
                raw_videos.push(path.clone());
            } else {
                non_videos.push(path.clone());
            }
        }

        if raw_videos.is_empty() {
            let duration = start.elapsed().as_secs_f64();
            logs.push(JobLogEntry::info("No video inputs found; passing through"));
            let outputs = if config.passthrough_non_video {
                input.inputs.clone()
            } else {
                Vec::new()
            };
            let skipped_inputs = input
                .inputs
                .iter()
                .map(|path| {
                    SkippedInput::new(
                        path.as_str(),
                        SkipReason::WrongKind,
                        config.passthrough_non_video,
                    )
                })
                .collect();
            return Ok(ProcessorOutput {
                outputs,
                duration_secs: duration,
                metadata: Some(
                    serde_json::json!({
                        "status": "skipped",
                        "reason": "no_video_inputs",
                    })
                    .to_string(),
                ),
                skipped_inputs,
                logs,
                ..Default::default()
            });
        }

        let paired_first = match input.manifest.as_deref() {
            Some(manifest) => manifest.merge_parts(raw_videos.clone(), PartVideo::Paired),
            None => MergeParts {
                joined: raw_videos.clone(),
                replaced: Vec::new(),
            },
        };

        if paired_first.joined.len() == 1 {
            Self::log_left_out(&paired_first.replaced, &mut logs);
            let msg = format!(
                "Only one video part present ({}); skipping merge and passing through",
                paired_first.joined[0]
            );
            info!("{msg}");
            logs.push(JobLogEntry::info(msg));
            return Ok(Self::skipped(
                &config,
                paired_first.joined,
                non_videos,
                SkipReason::SingleInput,
                "single_input",
                start,
                logs,
            ));
        }

        let recorded = input
            .manifest
            .as_deref()
            .filter(|_| !paired_first.replaced.is_empty())
            .map(|manifest| manifest.merge_parts(raw_videos.clone(), PartVideo::Recorded))
            .filter(|recorded| recorded.joined != paired_first.joined);
        let (ordered_videos, handed_on, joinable) = match self
            .prepare(&paired_first.joined, &config, input, ctx, &mut logs)
            .await?
        {
            Ok(joinable) => {
                Self::log_left_out(&paired_first.replaced, &mut logs);
                (paired_first.joined, Vec::new(), joinable)
            }
            Err(misfit) => {
                let recordings = match recorded {
                    Some(recorded) => {
                        let msg = format!(
                            "{misfit}. Joining the recordings instead, and keeping the videos made from them"
                        );
                        warn!("{msg}");
                        logs.push(JobLogEntry::warn(msg));
                        self.prepare(&recorded.joined, &config, input, ctx, &mut logs)
                            .await?
                            .map(|joinable| (recorded.joined, recorded.replaced, joinable))
                    }
                    None => Err(misfit),
                };
                match recordings {
                    Ok(recordings) => recordings,
                    Err(misfit) => {
                        let msg = format!(
                            "Not merging: {misfit}. All {} videos are kept.",
                            raw_videos.len()
                        );
                        warn!("{msg}");
                        logs.push(JobLogEntry::warn(msg));
                        return Ok(Self::skipped(
                            &config,
                            raw_videos,
                            non_videos,
                            SkipReason::TracksDiffer,
                            "tracks_differ",
                            start,
                            logs,
                        ));
                    }
                }
            }
        };
        let output_path_str = joinable.output_path.clone();
        let output_path = PathBuf::from(&output_path_str);
        let ext = joinable.output_ext.clone();

        let mut total_input_size: u64 = 0;
        for source in &joinable.sources {
            if let Ok(meta) = tokio::fs::metadata(source).await {
                total_input_size = total_input_size.saturating_add(meta.len());
            }
        }

        let flv_durations = Self::flv_durations(&joinable.readable).await?;
        let list_body = Self::build_concat_manifest(&joinable.readable, &flv_durations)?;

        let start_msg = format!(
            "Merging {} video parts -> {}",
            ordered_videos.len(),
            output_path_str
        );
        info!("{start_msg}");
        logs.push(JobLogEntry::info(start_msg));

        let mut batch = OutputBatch::new(&input.inputs, ctx);
        let staged_output = batch.stage(&output_path, config.overwrite).await?;

        // Write the concat manifest to a temporary file and drop its handle
        // before spawning FFmpeg so Windows does not hold an exclusive lock.
        let list_temp_path = tokio::task::spawn_blocking(move || -> Result<tempfile::TempPath> {
            let mut file = tempfile::Builder::new()
                .prefix("srec-merge-")
                .suffix(".txt")
                .tempfile()
                .map_err(|error| {
                    srec_core::CoreError::PipelineError(format!(
                        "Failed to create merge concat list file: {error}"
                    ))
                })?;
            file.write_all(list_body.as_bytes()).map_err(|error| {
                srec_core::CoreError::io_path("write merge concat list", file.path(), error)
            })?;
            file.flush().map_err(|error| {
                srec_core::CoreError::io_path("flush merge concat list", file.path(), error)
            })?;
            Ok(file.into_temp_path())
        })
        .await
        .map_err(|error| {
            srec_core::CoreError::PipelineError(format!("Merge concat list task failed: {error}"))
        })??;

        let args = Self::build_args(&list_temp_path, &staged_output, &ext, &config);
        let merge_secs = self.run_ffmpeg(&args, ctx, &mut logs).await?;
        drop(list_temp_path);

        let output_size_bytes = Some(output_size(&staged_output).await?);
        // A merge that lost a track or the rest of a part still succeeds, so
        // only a checked one may replace the parts.
        let removable = config.remove_input_on_success
            && joinable.checked
            && ContentCheck::of_copy(&self.ffprobe_path, &joinable.sources, &staged_output)
                .with_output_options(&config.extra_args)
                .with_run_logs(&logs)
                .sources_may_be_removed(ctx)
                .await?;
        let joined_chat = if config.merge_chat {
            let durations: Vec<Option<f64>> = joinable
                .durations
                .iter()
                .zip(flv_durations)
                .map(|(probed, flv)| flv.or(*probed))
                .collect();
            let parts = chat::Parts {
                videos: &ordered_videos,
                durations: &durations,
                manifest: input.manifest.as_deref(),
            };
            Self::join_chat(
                &parts,
                &non_videos,
                &output_path,
                &config,
                &mut batch,
                &mut logs,
            )
            .await
        } else {
            None
        };
        batch.commit().await?;

        let mut removed_inputs = 0usize;
        if removable {
            let summary =
                super::utils::remove_sources(&joinable.sources, "merged source video", ctx).await;
            removed_inputs = summary.removed.len();
            for path in &joinable.sources {
                if summary.removed.contains(path) && !summary.absent.contains(path) {
                    logs.push(JobLogEntry::info(format!("Removed merged source: {path}")));
                }
            }
        }
        if let Some(chat) = &joined_chat
            && config.delete_source_xml_on_success
            && chat.complete
        {
            let summary =
                super::utils::remove_sources(&chat.sources, "merged chat file", ctx).await;
            removed_inputs += summary.removed.len();
            for path in &chat.sources {
                if summary.removed.contains(path) && !summary.absent.contains(path) {
                    logs.push(JobLogEntry::info(format!("Removed merged chat: {path}")));
                }
            }
        }

        let duration = start.elapsed().as_secs_f64().max(merge_secs);
        let done_msg = format!(
            "Merged {} video parts in {:.2}s: {}",
            ordered_videos.len(),
            duration,
            output_path_str
        );
        info!("{done_msg}");
        logs.push(JobLogEntry::info(done_msg));

        let mut outputs = vec![output_path_str.clone()];
        outputs.extend(handed_on.iter().cloned());
        let mut items_produced = vec![output_path_str];
        let mut succeeded_inputs = ordered_videos;
        let video_inputs = succeeded_inputs.len();
        let chat_inputs = joined_chat.as_ref().map_or(0, |chat| chat.sources.len());
        if let Some(chat) = joined_chat {
            non_videos.retain(|path| !chat.sources.contains(path));
            non_videos.insert(0, chat.path.clone());
            items_produced.push(chat.path);
            succeeded_inputs.extend(chat.sources);
        }
        if config.passthrough_non_video {
            outputs.extend(non_videos);
        }
        let outputs = dedup_preserve_order(outputs);

        Ok(ProcessorOutput {
            outputs,
            duration_secs: duration,
            metadata: Some(
                serde_json::json!({
                    "video_inputs": video_inputs,
                    "chat_inputs": chat_inputs,
                    "format": ext,
                    "input_removed": removed_inputs > 0,
                    "removed_inputs": removed_inputs,
                    "passthrough_non_video": config.passthrough_non_video,
                })
                .to_string(),
            ),
            items_produced,
            input_size_bytes: Some(total_input_size),
            output_size_bytes,
            succeeded_inputs,
            skipped_inputs: handed_on
                .into_iter()
                .map(|video| SkippedInput::new(video, SkipReason::TracksDiffer, true))
                .collect(),
            logs,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use srec_core::domain::processor::{ManifestScope, ManifestSegment, PipelineInputManifest};

    #[test]
    fn concat_list_line_escapes_single_quotes_and_rejects_newlines() {
        assert_eq!(
            MergeProcessor::concat_list_line("/rec/it's a stream.mp4").unwrap(),
            "file '/rec/it'\\''s a stream.mp4'\n"
        );
        assert!(MergeProcessor::concat_list_line("/rec/bad\nfile 'other'").is_err());
        assert!(MergeProcessor::concat_list_line("/rec/bad\rfile 'other'").is_err());
        #[cfg(windows)]
        {
            assert_eq!(
                MergeProcessor::concat_list_line(r"\\?\C:\rec\part.mp4").unwrap(),
                "file 'C:\\rec\\part.mp4'\n"
            );
            assert_eq!(
                MergeProcessor::concat_list_line(r"\\?\UNC\server\share\part.mp4").unwrap(),
                "file '\\\\?\\UNC\\server\\share\\part.mp4'\n"
            );
        }
    }

    #[test]
    fn build_args_normalizes_muxers_gates_faststart_and_orders_extra_args() {
        let list = Path::new("/tmp/list.txt");
        let mp4_out = Path::new("/tmp/out.mp4");
        let args = MergeProcessor::build_args(
            list,
            mp4_out,
            "mp4",
            &MergeConfig {
                extra_args: vec!["-avoid_negative_ts".into(), "make_zero".into()],
                ..Default::default()
            },
        );
        assert!(
            args.windows(6)
                .any(|w| { w == ["-f", "concat", "-safe", "0", "-i", "/tmp/list.txt"] })
        );
        assert!(args.windows(2).any(|w| w == ["-c", "copy"]));
        assert!(args.windows(2).any(|w| w == ["-movflags", "+faststart"]));
        // `extra_args` must appear right before the output path.
        assert_eq!(
            &args[args.len() - 3..],
            ["-avoid_negative_ts", "make_zero", "/tmp/out.mp4"]
        );

        let mkv_args = MergeProcessor::build_args(
            list,
            Path::new("/tmp/out.mkv"),
            "mkv",
            &MergeConfig {
                format: Some(".mkv".into()),
                faststart: true,
                ..Default::default()
            },
        );
        assert!(!mkv_args.iter().any(|arg| arg == "-movflags"));
        assert!(mkv_args.windows(2).any(|w| w == ["-f", "matroska"]));

        let ts_args = MergeProcessor::build_args(
            list,
            Path::new("/tmp/out_no_ext"),
            "ts",
            &MergeConfig {
                faststart: false,
                ..Default::default()
            },
        );
        assert!(!ts_args.iter().any(|arg| arg == "-movflags"));
        assert!(ts_args.windows(2).any(|w| w == ["-f", "mpegts"]));
    }

    #[tokio::test]
    async fn output_path_expands_placeholders_and_rejects_collisions_and_existing_without_overwrite()
     {
        let dir = tempfile::tempdir().unwrap();
        let part0 = dir.path().join("part0.flv");
        let part1 = dir.path().join("part1.flv");
        std::fs::write(&part0, b"aaa").unwrap();
        std::fs::write(&part1, b"bbb").unwrap();
        let p0 = part0.to_string_lossy().into_owned();
        let p1 = part1.to_string_lossy().into_owned();

        // Explicit `format` with leading dot overrides the input extension.
        let input = ProcessorInput {
            inputs: vec![p0.clone(), p1.clone()],
            streamer_name: Some("Alice".into()),
            session_title: Some("Show".into()),
            session_start: Some("2024-06-15T12:00:00Z".parse().unwrap()),
            created_at: "2026-06-15T12:00:00Z".parse().unwrap(),
            ..Default::default()
        };
        let (derived, ext) = MergeProcessor::determine_output_path(
            &[p0.clone(), p1.clone()],
            &MergeConfig {
                format: Some(".mkv".into()),
                ..Default::default()
            },
            &input,
        )
        .await
        .unwrap();
        assert_eq!(ext, "mkv");
        assert!(derived.ends_with("part0_merged.mkv"), "{derived}");

        // Template placeholders expand using `session_start` rather than `created_at`.
        let template = dir
            .path()
            .join("{streamer}_{title}_%Y.mp4")
            .to_string_lossy()
            .into_owned();
        let (templated, ext) = MergeProcessor::determine_output_path(
            &[p0.clone(), p1.clone()],
            &MergeConfig {
                output_path: Some(template),
                ..Default::default()
            },
            &input,
        )
        .await
        .unwrap();
        assert_eq!(ext, "mp4");
        assert!(templated.ends_with("Alice_Show_2024.mp4"), "{templated}");

        // Colliding with an input video is rejected before FFmpeg runs.
        assert!(
            MergeProcessor::determine_output_path(
                &[p0.clone(), p1.clone()],
                &MergeConfig {
                    output_path: Some(p1.clone()),
                    ..Default::default()
                },
                &input,
            )
            .await
            .is_err()
        );

        // `overwrite: false` rejects an existing target before launching FFmpeg.
        let existing = dir.path().join("part0_merged.flv");
        std::fs::write(&existing, b"keep-me").unwrap();
        let processor = MergeProcessor::with_tool_paths("no-such-ffmpeg", "no-such-ffprobe");
        let err = processor
            .process(
                &ProcessorInput {
                    inputs: vec![p0, p1],
                    config: Some(r#"{"overwrite": false}"#.to_string()),
                    ..Default::default()
                },
                &ProcessorContext::noop("merge-no-overwrite"),
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("overwrite is disabled"), "{err}");
        assert_eq!(std::fs::read(&existing).unwrap(), b"keep-me");
    }

    #[tokio::test]
    async fn single_video_and_no_video_inputs_skip_without_running_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("only.mp4");
        let chat = dir.path().join("only.xml");
        std::fs::write(&video, b"vid").unwrap();
        std::fs::write(&chat, b"<i/>").unwrap();
        let video_s = video.to_string_lossy().into_owned();
        let chat_s = chat.to_string_lossy().into_owned();

        let processor = MergeProcessor::with_tool_paths("no-such-ffmpeg", "no-such-ffprobe");
        let ctx = ProcessorContext::noop("merge-skip");

        let single = processor
            .process(
                &ProcessorInput {
                    inputs: vec![video_s.clone(), chat_s.clone()],
                    config: Some(r#"{"remove_input_on_success": true}"#.to_string()),
                    ..Default::default()
                },
                &ctx,
            )
            .await
            .unwrap();
        assert_eq!(single.outputs, vec![video_s.clone(), chat_s.clone()]);
        assert!(single.succeeded_inputs.is_empty());
        assert_eq!(
            single.skipped_inputs,
            vec![SkippedInput::new(&video_s, SkipReason::SingleInput, true)]
        );
        // Never deletes the single input when no merge ran.
        assert!(video.exists());

        // With `passthrough_non_video: false`, only the video passes through.
        let single_no_pass = processor
            .process(
                &ProcessorInput {
                    inputs: vec![video_s.clone(), chat_s.clone()],
                    config: Some(r#"{"passthrough_non_video": false}"#.to_string()),
                    ..Default::default()
                },
                &ctx,
            )
            .await
            .unwrap();
        assert_eq!(single_no_pass.outputs, vec![video_s.clone()]);

        let chat_only = processor
            .process(
                &ProcessorInput {
                    inputs: vec![chat_s.clone()],
                    ..Default::default()
                },
                &ctx,
            )
            .await
            .unwrap();
        assert_eq!(chat_only.outputs, vec![chat_s.clone()]);
        assert_eq!(
            chat_only.skipped_inputs,
            vec![SkippedInput::new(&chat_s, SkipReason::WrongKind, true)]
        );

        let chat_only_dropped = processor
            .process(
                &ProcessorInput {
                    inputs: vec![chat_s.clone()],
                    config: Some(r#"{"passthrough_non_video": false}"#.to_string()),
                    ..Default::default()
                },
                &ctx,
            )
            .await
            .unwrap();
        assert!(chat_only_dropped.outputs.is_empty());
        assert_eq!(
            chat_only_dropped.skipped_inputs,
            vec![SkippedInput::new(&chat_s, SkipReason::WrongKind, false)]
        );
    }

    const VIDEO: &str = r#"{"index":0,"codec_type":"video","codec_name":"h264"}"#;
    const AUDIO: &str =
        r#"{"index":1,"codec_type":"audio","codec_name":"aac","sample_rate":"44100"}"#;

    /// Writes the file `fake_ffprobe_script` answers with for `video`.
    fn write_tracks(video: &Path, tracks: &[&str]) {
        std::fs::write(
            format!("{}.json", video.display()),
            format!(
                r#"{{"streams":[{}],"format":{{"format_name":"flv","duration":"10.5"}}}}"#,
                tracks.join(",")
            ),
        )
        .unwrap();
    }

    /// Prints `<input>.json`, and fails if there is none. When asked for
    /// packets, lists one for a file with a `.json` and more for a merged one.
    fn fake_ffprobe_script(dir: &Path) -> String {
        #[cfg(windows)]
        let (name, script) = (
            "ffprobe.cmd",
            "@echo off\r\nset \"packets=\"\r\necho %* | findstr packet= >nul && set \"packets=1\"\r\n:args\r\nset \"input=%~1\"\r\nshift\r\nif not \"%~1\"==\"\" goto args\r\nset \"packet=packet^|codec_type=video^|stream_index=0^|size=1^|flags=K__\"\r\nif defined packets (\r\necho %packet%\r\nif not exist \"%input%.json\" for %%n in (1 2 3) do echo %packet%\r\nexit /b 0\r\n)\r\nif not exist \"%input%.json\" exit /b 1\r\ntype \"%input%.json\"\r\n",
        );
        #[cfg(not(windows))]
        let (name, script) = (
            "ffprobe.sh",
            "#!/bin/sh\nfor input in \"$@\"; do :; done\ncase \"$*\" in *packet=*)\n  packet='packet|codec_type=video|stream_index=0|size=1|flags=K__'\n  echo \"$packet\"\n  [ -e \"$input.json\" ] || printf '%s\\n' \"$packet\" \"$packet\" \"$packet\"\n  exit 0;;\nesac\nexec cat \"$input.json\"\n",
        );
        let path = dir.join(name);
        std::fs::write(&path, script).unwrap();
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.to_string_lossy().into_owned()
    }

    #[derive(Clone, Copy)]
    enum FakeMode {
        Success,
        Failure,
        EmptyOutput,
    }

    fn fake_ffmpeg_script(
        dir: &Path,
        name: &str,
        capture: Option<&Path>,
        mode: FakeMode,
    ) -> String {
        #[cfg(windows)]
        {
            let path = dir.join(format!("{name}.cmd"));
            let copy_list = capture
                .map(|c| {
                    format!(
                        "if defined list copy /y \"%list%\" \"{}\" >nul\r\n",
                        c.display()
                    )
                })
                .unwrap_or_default();
            let action = match mode {
                FakeMode::Success => "echo merged-bytes>\"%output%\"\r\nexit /b 0\r\n",
                FakeMode::Failure => "echo partial>\"%output%\"\r\nexit /b 7\r\n",
                FakeMode::EmptyOutput => "type nul >\"%output%\"\r\nexit /b 0\r\n",
            };
            let script = format!(
                "@echo off\r\nsetlocal\r\nset \"list=\"\r\nset \"output=\"\r\n:args\r\nif \"%~1\"==\"\" goto run\r\nif \"%~1\"==\"-i\" set \"list=%~2\"\r\nset \"output=%~1\"\r\nshift\r\ngoto args\r\n:run\r\n{copy_list}{action}"
            );
            std::fs::write(&path, script).unwrap();
            path.to_string_lossy().into_owned()
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join(format!("{name}.sh"));
            let copy_list = capture
                .map(|c| format!("cp \"$list\" '{}'\n", c.display()))
                .unwrap_or_default();
            let action = match mode {
                FakeMode::Success => "printf 'merged-bytes' > \"$output\"\nexit 0\n",
                FakeMode::Failure => "printf 'partial' > \"$output\"\nexit 7\n",
                FakeMode::EmptyOutput => ": > \"$output\"\nexit 0\n",
            };
            let script = format!(
                "#!/bin/sh\nlist=''\noutput=''\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-i\" ]; then list=\"$arg\"; fi\n  prev=\"$arg\"\n  output=\"$arg\"\ndone\n{copy_list}{action}"
            );
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path.to_string_lossy().into_owned()
        }
    }

    #[tokio::test]
    async fn merges_one_video_per_part_in_order_and_removes_only_what_it_joined() {
        let dir = tempfile::tempdir().unwrap();
        let part0 = dir.path().join("part0.mp4");
        let part1 = dir.path().join("part1_burnin.mp4");
        let part1_recording = dir.path().join("part1.mp4");
        let chat = dir.path().join("part0.xml");
        let chat1 = dir.path().join("part1.xml");
        let captured_list = dir.path().join("captured-list.txt");
        std::fs::write(&part0, b"aaa").unwrap();
        std::fs::write(&part1, b"bbbb").unwrap();
        std::fs::write(&part1_recording, b"original").unwrap();
        write_tracks(&part0, &[VIDEO, AUDIO]);
        write_tracks(&part1, &[VIDEO, AUDIO]);
        let ffprobe = fake_ffprobe_script(dir.path());
        std::fs::write(&chat, r#"<i><d p="1,1">first</d></i>"#).unwrap();
        std::fs::write(&chat1, r#"<i><gift ts="2" price="100"></gift></i>"#).unwrap();

        let p0 = part0.to_string_lossy().into_owned();
        let p1 = part1.to_string_lossy().into_owned();
        let p1_recording = part1_recording.to_string_lossy().into_owned();
        let ch = chat.to_string_lossy().into_owned();
        let ch1 = chat1.to_string_lossy().into_owned();

        let manifest = PipelineInputManifest::new(
            "sess",
            "streamer",
            ManifestScope::Session,
            vec![
                ManifestSegment {
                    segment_index: 0,
                    video: vec![p0.clone()],
                    danmu: vec![ch.clone()],
                    paired: Vec::new(),
                },
                ManifestSegment {
                    segment_index: 1,
                    video: vec![p1_recording.clone()],
                    danmu: vec![ch1.clone()],
                    paired: vec![p1.clone()],
                },
            ],
        );

        let ffmpeg = fake_ffmpeg_script(
            dir.path(),
            "ffmpeg-ok",
            Some(&captured_list),
            FakeMode::Success,
        );
        let processor = MergeProcessor::with_tool_paths(ffmpeg, &ffprobe);
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            processor.process(
                &ProcessorInput {
                    // Hand inputs out of order to verify manifest ordering.
                    inputs: vec![
                        p1_recording,
                        ch1.clone(),
                        ch.clone(),
                        p0.clone(),
                        p1.clone(),
                    ],
                    config: Some(r#"{"remove_input_on_success": true}"#.to_string()),
                    manifest: Some(std::sync::Arc::new(manifest)),
                    ..Default::default()
                },
                &ProcessorContext::noop("merge-ok"),
            ),
        )
        .await
        .expect("merge should finish promptly")
        .unwrap();

        let merged = dir.path().join("part0_merged.mp4");
        assert!(merged.exists());
        assert!(!part0.exists());
        assert!(!part1.exists());
        assert!(part1_recording.exists());
        // The joined chat is handed downstream in place of the parts' files.
        assert!(chat.exists() && chat1.exists());
        let merged_chat = dir.path().join("part0_merged.xml");
        assert_eq!(
            output.outputs,
            [&merged, &merged_chat].map(|path| path.to_string_lossy().into_owned())
        );
        let joined = std::fs::read_to_string(&merged_chat).unwrap();
        assert!(
            joined.contains(
                "  <d p=\"1.000,1\">first</d>\n  <gift ts=\"12.500\" price=\"100\"></gift>\n"
            ),
            "{joined}"
        );
        assert_eq!(output.succeeded_inputs, vec![p0, p1, ch, ch1]);
        assert_eq!(output.input_size_bytes, Some(7));

        let list = std::fs::read_to_string(&captured_list).unwrap();
        let lines: Vec<&str> = list.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("part0.mp4"), "{list}");
        assert!(lines[1].contains("part1_burnin.mp4"), "{list}");
    }

    /// Merges `part0.flv` and `part1.flv`, which have the given chat files, and
    /// returns the names of the files handed on and of those in the folder.
    async fn merge_with_chat(
        chats: [&str; 2],
        options: serde_json::Value,
        prepare: impl FnOnce(&Path),
    ) -> (Vec<String>, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let tools = tempfile::tempdir().unwrap();
        let mut inputs = Vec::new();
        for (index, chat) in chats.into_iter().enumerate() {
            let video = dir.path().join(format!("part{index}.flv"));
            std::fs::write(&video, b"video").unwrap();
            write_tracks(&video, &[VIDEO]);
            std::fs::write(video.with_extension("xml"), chat).unwrap();
            for path in [video.clone(), video.with_extension("xml")] {
                inputs.push(path.to_string_lossy().into_owned());
            }
        }
        prepare(dir.path());
        let ffmpeg = fake_ffmpeg_script(tools.path(), "ffmpeg", None, FakeMode::Success);
        let processor = MergeProcessor::with_tool_paths(ffmpeg, fake_ffprobe_script(tools.path()));
        let output = processor
            .process(
                &ProcessorInput {
                    inputs,
                    config: Some(options.to_string()),
                    ..Default::default()
                },
                &ProcessorContext::noop("merge-chat"),
            )
            .await
            .unwrap();
        let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| name(&entry.unwrap().path()))
            .filter(|name| !name.ends_with(".json"))
            .collect();
        left.sort();
        let outputs = output.outputs.iter().map(|path| name(Path::new(path)));
        (outputs.collect(), left)
    }

    #[tokio::test]
    async fn part_chat_files_go_only_when_the_merged_chat_has_all_of_them() {
        const WHOLE: &str = r#"<i><d p="1,1">x</d></i>"#;
        let delete = serde_json::json!({ "delete_source_xml_on_success": true });
        let videos = ["part0.flv", "part0_merged.flv", "part1.flv"];
        let merged = ["part0_merged.flv", "part0_merged.xml"];

        let (outputs, left) = merge_with_chat([WHOLE, WHOLE], delete.clone(), |_| {}).await;
        assert_eq!(outputs, merged);
        assert_eq!(
            left,
            [&videos[..2], &["part0_merged.xml", "part1.flv"]].concat()
        );

        let cut_off = r#"<i><d p="1,1">x</d><d p="2,1">"#;
        let (outputs, left) = merge_with_chat([WHOLE, cut_off], delete, |_| {}).await;
        assert_eq!(outputs, merged);
        assert_eq!(left.len(), 6, "{left:?}");
    }

    #[tokio::test]
    async fn part_chat_files_are_handed_on_when_they_cannot_be_joined() {
        const CHAT: &str = r#"<i><d p="1,1">x</d></i>"#;
        let kept = ["part0_merged.flv", "part0.xml", "part1.xml"];
        let nothing = serde_json::json!({});

        // Without its length, nothing says where the second part starts.
        let no_length = |dir: &Path| {
            let tracks = dir.join("part0.flv.json");
            let text = std::fs::read_to_string(&tracks).unwrap();
            std::fs::write(&tracks, text.replace("10.5", "N/A")).unwrap();
        };
        let (outputs, left) = merge_with_chat([CHAT, CHAT], nothing, no_length).await;
        assert_eq!(outputs, kept);
        assert!(!left.contains(&"part0_merged.xml".to_owned()), "{left:?}");

        // A file that may not be replaced does not stop the merge.
        let keep_existing = serde_json::json!({ "overwrite": false });
        let there = |dir: &Path| std::fs::write(dir.join("part0_merged.xml"), "mine").unwrap();
        let (outputs, _) = merge_with_chat([CHAT, CHAT], keep_existing, there).await;
        assert_eq!(outputs, kept);

        let off = serde_json::json!({ "merge_chat": false });
        let (outputs, _) = merge_with_chat([CHAT, CHAT], off, |_| {}).await;
        assert_eq!(outputs, kept);
    }

    #[tokio::test]
    async fn merged_chat_never_takes_the_name_of_a_part_chat() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let video = PathBuf::from(path("part0.mp4"));
        let inputs = [path("part0.flv"), path("part0.xml")];
        assert_eq!(
            chat::output_path(&video, &inputs, None).await,
            dir.path().join("part0_merged.xml")
        );
        assert_eq!(
            chat::output_path(&video, &inputs[..1], None).await,
            dir.path().join("part0.xml")
        );
    }

    #[tokio::test]
    async fn recordings_are_joined_when_the_paired_videos_do_not_fit() {
        const HEVC: &str = r#"{"index":0,"codec_type":"video","codec_name":"hevc"}"#;
        let dir = tempfile::tempdir().unwrap();
        let [part0, part0_burnin, part1] =
            ["part0.mp4", "part0_burnin.mp4", "part1.mp4"].map(|name| dir.path().join(name));
        for (path, track) in [(&part0, HEVC), (&part0_burnin, VIDEO), (&part1, HEVC)] {
            std::fs::write(path, b"video").unwrap();
            write_tracks(path, &[track]);
        }
        let [recorded0, burned0, recorded1] =
            [&part0, &part0_burnin, &part1].map(|path| path.to_string_lossy().into_owned());
        let segment = |segment_index, video: &String, paired: &[&String]| ManifestSegment {
            segment_index,
            video: vec![video.clone()],
            danmu: Vec::new(),
            paired: paired.iter().map(|path| (*path).clone()).collect(),
        };
        let manifest = PipelineInputManifest::new(
            "sess",
            "streamer",
            ManifestScope::Session,
            vec![
                segment(0, &recorded0, &[&burned0]),
                segment(1, &recorded1, &[]),
            ],
        );
        let ffmpeg = fake_ffmpeg_script(dir.path(), "ffmpeg", None, FakeMode::Success);
        let processor = MergeProcessor::with_tool_paths(ffmpeg, fake_ffprobe_script(dir.path()));
        let output = processor
            .process(
                &ProcessorInput {
                    inputs: vec![recorded0.clone(), recorded1.clone(), burned0.clone()],
                    config: Some(r#"{"remove_input_on_success": true}"#.to_string()),
                    manifest: Some(std::sync::Arc::new(manifest)),
                    ..Default::default()
                },
                &ProcessorContext::noop("merge-recordings"),
            )
            .await
            .unwrap();

        let merged = dir.path().join("part0_merged.mp4");
        assert_eq!(
            output.outputs,
            vec![merged.to_string_lossy().into_owned(), burned0.clone()]
        );
        assert_eq!(output.succeeded_inputs, vec![recorded0, recorded1]);
        assert_eq!(
            output.skipped_inputs,
            vec![SkippedInput::new(burned0, SkipReason::TracksDiffer, true)]
        );
        assert!(merged.exists() && part0_burnin.exists());
        assert!(!part0.exists() && !part1.exists());
    }

    #[tokio::test]
    #[ignore = "requires ffmpeg with libx264, and ffprobe"]
    async fn parts_with_different_time_bases_keep_their_speed_when_joined() {
        async fn run(tool: &str, args: &[&str]) -> String {
            let output = Command::new(tool).args(args).output().await.unwrap();
            let errors = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success() && errors.is_empty(), "{errors}");
            String::from_utf8(output.stdout).unwrap()
        }
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        // Recordings use 1/1000. The MP4 muxer derives other time bases from
        // the frame rate.
        let parts = [
            ("a.flv", "30"),
            ("b.mp4", "30"),
            ("c.mp4", "25"),
            ("d.flv", "60"),
        ];
        for (name, rate) in parts {
            let picture = format!("testsrc2=size=128x96:rate={rate}:duration=2");
            run(
                "ffmpeg",
                &[
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &picture,
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=sample_rate=44100:duration=2",
                    "-c:v",
                    "libx264",
                    "-c:a",
                    "aac",
                    &path(name),
                ],
            )
            .await;
        }
        // One message in the middle of each part.
        let chats = parts.map(|(name, _)| {
            let chat = Path::new(&path(name)).with_extension("xml");
            std::fs::write(&chat, r#"<i><gift ts="1.0"></gift></i>"#).unwrap();
            chat.to_string_lossy().into_owned()
        });

        let output = MergeProcessor::with_tool_paths("ffmpeg", "ffprobe")
            .process(
                &ProcessorInput {
                    inputs: parts.map(|(name, _)| path(name)).into_iter().chain(chats).collect(),
                    config: Some(
                        r#"{"format": "mp4", "remove_input_on_success": true, "delete_source_xml_on_success": true}"#.to_string(),
                    ),
                    ..Default::default()
                },
                &ProcessorContext::noop("merge-time-bases"),
            )
            .await
            .unwrap();
        let merged = path("a_merged.mp4");
        let merged_chat = path("a_merged.xml");
        assert_eq!(output.outputs, vec![merged.clone(), merged_chat.clone()]);
        let chat = std::fs::read_to_string(merged_chat).unwrap();
        let sent: Vec<f64> = chat
            .split("ts=\"")
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap().parse().unwrap())
            .collect();
        assert_eq!(sent.len(), 4, "{chat}");
        for (sent, expected) in sent.iter().zip([1.0, 3.0, 5.0, 7.0]) {
            assert!((sent - expected).abs() < 0.2, "{chat}");
        }

        let decode = ["-v", "error", "-i", &merged, "-fps_mode", "passthrough"];
        run(
            "ffmpeg",
            &[
                &decode[..],
                &["-enc_time_base:v", "demux", "-f", "null", "-"],
            ]
            .concat(),
        )
        .await;
        let times = run(
            "ffprobe",
            &[
                "-v",
                "error",
                "-select_streams",
                "v",
                "-show_entries",
                "packet=pts_time",
                "-of",
                "csv=p=0",
                &merged,
            ],
        )
        .await;
        let mut times: Vec<f64> = times
            .lines()
            .filter_map(|line| line.trim_end_matches(',').parse().ok())
            .collect();
        times.sort_by(f64::total_cmp);
        assert_eq!(times.len(), 60 + 60 + 50 + 120);
        assert!((times.last().unwrap() - 8.0).abs() < 0.2, "{times:?}");
        assert!(
            times.windows(2).all(|pair| pair[1] - pair[0] < 0.1),
            "{times:?}"
        );
        let left = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left, 2, "sources and rewrapped copies are removed");
    }

    #[tokio::test]
    async fn parts_that_do_not_fit_or_cannot_be_checked_are_never_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["part0.mp4", "part1.mp4", "part0.xml"].map(|name| dir.path().join(name));
        for path in &paths {
            std::fs::write(path, b"source").unwrap();
        }
        let inputs = paths
            .each_ref()
            .map(|path| path.to_string_lossy().into_owned());
        let ffprobe = fake_ffprobe_script(dir.path());
        let ffmpeg = fake_ffmpeg_script(dir.path(), "ffmpeg", None, FakeMode::Success);
        let processor = MergeProcessor::with_tool_paths(ffmpeg, ffprobe);
        let input = ProcessorInput {
            inputs: inputs.to_vec(),
            config: Some(r#"{"remove_input_on_success": true}"#.to_string()),
            ..Default::default()
        };
        let merged = dir.path().join("part0_merged.mp4");

        write_tracks(&paths[0], &[VIDEO]);
        write_tracks(&paths[1], &[VIDEO, AUDIO]);
        let output = processor
            .process(&input, &ProcessorContext::noop("merge-differ"))
            .await
            .unwrap();
        assert_eq!(output.outputs, inputs);
        assert_eq!(
            output.skipped_inputs,
            [&inputs[0], &inputs[1]].map(|video| SkippedInput::new(
                video,
                SkipReason::TracksDiffer,
                true
            ))
        );
        assert!(!merged.exists());
        assert!(paths.iter().all(|path| path.exists()));

        // Without a readable answer from ffprobe the merge runs unchecked.
        std::fs::remove_file(format!("{}.json", paths[1].display())).unwrap();
        let output = processor
            .process(&input, &ProcessorContext::noop("merge-unchecked"))
            .await
            .unwrap();
        assert_eq!(output.succeeded_inputs, inputs[..2]);
        assert!(merged.exists());
        // The chat file has nothing to read, so it stays the part's own.
        assert_eq!(
            output.outputs,
            [merged.to_string_lossy().into_owned(), inputs[2].clone()]
        );
        assert!(!merged.with_extension("xml").exists());
        assert!(paths.iter().all(|path| path.exists()));
    }

    #[tokio::test]
    async fn failure_or_empty_output_preserves_sources_and_passthrough_false_keeps_non_video_on_disk()
     {
        let dir = tempfile::tempdir().unwrap();
        let part0 = dir.path().join("part0.mp4");
        let part1 = dir.path().join("part1.mp4");
        let chat = dir.path().join("part0.xml");
        let dest = dir.path().join("part0_merged.mp4");
        std::fs::write(&part0, b"v0").unwrap();
        std::fs::write(&part1, b"v1").unwrap();
        std::fs::write(&chat, b"<i/>").unwrap();
        std::fs::write(&dest, b"existing-good").unwrap();
        write_tracks(&part0, &[VIDEO]);
        write_tracks(&part1, &[VIDEO]);
        let ffprobe = fake_ffprobe_script(dir.path());

        let p0 = part0.to_string_lossy().into_owned();
        let p1 = part1.to_string_lossy().into_owned();
        let ch = chat.to_string_lossy().into_owned();

        for (name, mode) in [
            ("ffmpeg-fail", FakeMode::Failure),
            ("ffmpeg-empty", FakeMode::EmptyOutput),
        ] {
            let ffmpeg = fake_ffmpeg_script(dir.path(), name, None, mode);
            let processor = MergeProcessor::with_tool_paths(ffmpeg, &ffprobe);
            let res = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                processor.process(
                    &ProcessorInput {
                        inputs: vec![p0.clone(), p1.clone(), ch.clone()],
                        config: Some(r#"{"remove_input_on_success": true}"#.to_string()),
                        ..Default::default()
                    },
                    &ProcessorContext::noop(name),
                ),
            )
            .await
            .expect("merge failure path should finish promptly");
            assert!(res.is_err(), "{name} should fail");
            assert!(part0.exists() && part1.exists(), "{name} deleted sources");
            assert_eq!(
                std::fs::read(&dest).unwrap(),
                b"existing-good",
                "{name} clobbered existing destination"
            );
            // `TempOutputGuard` removes staged files via `spawn_blocking`; poll
            // briefly until background cleanup completes.
            let deadline = Instant::now() + std::time::Duration::from_secs(2);
            loop {
                let leftovers: Vec<_> = std::fs::read_dir(dir.path())
                    .unwrap()
                    .filter_map(|e| e.ok())
                    .filter(|e| srec_core::domain::processor::is_temp_path_for(&e.path(), &dest))
                    .collect();
                if leftovers.is_empty() {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "{name} left staged temp: {leftovers:?}"
                );
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }

        // Successful merge with `passthrough_non_video: false` omits `.xml` from
        // downstream outputs without deleting it from disk.
        let ffmpeg = fake_ffmpeg_script(dir.path(), "ffmpeg-ok2", None, FakeMode::Success);
        let processor = MergeProcessor::with_tool_paths(ffmpeg, &ffprobe);
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            processor.process(
                &ProcessorInput {
                    inputs: vec![p0, p1, ch],
                    config: Some(
                        r#"{"remove_input_on_success": true, "passthrough_non_video": false}"#
                            .to_string(),
                    ),
                    ..Default::default()
                },
                &ProcessorContext::noop("merge-no-pass"),
            ),
        )
        .await
        .expect("merge should finish promptly")
        .unwrap();
        assert_eq!(output.outputs, vec![dest.to_string_lossy().into_owned()]);
        assert!(!part0.exists() && !part1.exists());
        assert!(chat.exists());
    }

    #[tokio::test]
    async fn build_concat_manifest_emits_explicit_duration_for_flv_pairs_and_falls_back_otherwise()
    {
        let dir = tempfile::tempdir().unwrap();
        let flv0 = dir.path().join("seg0.flv");
        let flv1 = dir.path().join("seg1.flv");
        let flv2 = dir.path().join("seg2.flv");
        let fake_flv = dir.path().join("bad.flv");
        std::fs::write(
            &fake_flv,
            b"NOT\x01\x05\x00\x00\x00\x09\x00\x00\x00\x00\x00",
        )
        .unwrap();

        let v_dts: Vec<i32> = (0..24).map(|i| (i * 1000) / 24).collect();
        flv_timing::test_helpers::write_hevc_aac_flv(&flv0, &v_dts, 84, &[2]);
        flv_timing::test_helpers::write_hevc_aac_flv(&flv1, &v_dts, 84, &[39]);
        flv_timing::test_helpers::write_hevc_aac_flv(&flv2, &v_dts, 84, &[10]);

        let concat_manifest = async |videos: &[&Path]| {
            let videos: Vec<String> = videos
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            let durations = MergeProcessor::flv_durations(&videos).await.unwrap();
            MergeProcessor::build_concat_manifest(&videos, &durations).unwrap()
        };
        let manifest = concat_manifest(&[&flv0, &flv1, &flv2]).await;
        let lines: Vec<_> = manifest.lines().collect();
        assert_eq!(lines.len(), 5, "{manifest}");
        assert!(lines[0].starts_with("file '"), "{manifest}");
        assert!(lines[1].starts_with("duration 1.03"), "{manifest}");
        assert!(lines[2].starts_with("file '"), "{manifest}");
        assert!(lines[3].starts_with("duration 0.97"), "{manifest}");
        assert!(lines[4].starts_with("file '"), "{manifest}");

        let fallback = concat_manifest(&[&flv0, &fake_flv]).await;
        assert_eq!(fallback.lines().count(), 2, "{fallback}");
        assert!(!fallback.contains("duration "), "{fallback}");
    }
}
