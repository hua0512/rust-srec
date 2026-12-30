//! ASS burn-in processor (renders `.ass` subtitles into video frames).
//!
//! Intended for paired/session DAG pipelines where `inputs[]` may include
//! video files, danmu XML files and generated `.ass` subtitle files. Videos
//! are paired with subtitles through the job's session pairing
//! (`ProcessorInput::manifest`) when present, otherwise by file stem. The
//! processor is batch-safe.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tokio::process::Command;
use tracing::{debug, info};

use super::content_check::{ContentCheck, TrackHandling};
use super::hwaccel::{
    append_preset_args, append_quality_args, non_empty_trimmed, plan_hw_pipeline,
};
use super::outputs::{OutputBatch, output_size};
use super::paths::{CasePolicy, lexical_absolute, spelling_equal};
use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
};
use super::utils::{get_extension, is_video, parse_config_or_default};
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileFlow, FileKind, JobLogEntry, MadeFrom, Needs, Partner, PipelineInputManifest,
    ProcessorContract, Produces, SkipReason, SkippedInput, Tool, VideoRole, WrittenFile,
};

fn default_true() -> bool {
    true
}

fn default_false() -> bool {
    false
}

fn default_crf() -> u8 {
    23
}

fn default_preset() -> String {
    "veryfast".to_string()
}

/// How to match a video input with an ASS subtitle file.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AssMatchStrategy {
    /// Session pairing: the subtitle recorded for the video's own segment when
    /// it is among the job's inputs, then any input with the video's stem, then
    /// the recorded subtitle on disk. Without a pairing only the stem index
    /// applies. The wire value stays `manifest` for saved presets.
    #[default]
    Manifest,
    /// Match by file stem: `video_stem.ass` (or `video_stem_danmaku.ass`).
    Stem,
}

/// Configuration for ASS burn-in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssBurnInConfig {
    /// Path to ffmpeg binary.
    /// If omitted, uses env `FFMPEG_PATH` or defaults to `ffmpeg`.
    #[serde(default)]
    pub ffmpeg_path: Option<String>,

    /// Matching strategy for pairing videos with `.ass`.
    #[serde(default)]
    pub match_strategy: AssMatchStrategy,

    /// If true, require an ASS file for every video input; otherwise videos without ASS are passed through.
    ///
    /// A subtitle is burned into one video per job. A later video that resolves
    /// to a subtitle already burned in this job (a second copy of the same
    /// recording) is passed through with a reason, whichever value this has.
    #[serde(default = "default_true")]
    pub require_ass: bool,

    /// If true, include original inputs in outputs for downstream chaining.
    ///
    /// With `false`, the outputs are the burned videos plus the videos this job
    /// passed through unprocessed (no subtitle, or a second copy of a recording
    /// whose subtitle was already burned), so no video is lost downstream;
    /// subtitles, danmaku files and burned sources are dropped.
    #[serde(default = "default_true")]
    pub passthrough_inputs: bool,

    /// If true, exclude `.ass` inputs from passthrough outputs (useful when treating `.ass` as intermediate).
    #[serde(default = "default_false")]
    pub exclude_ass_from_passthrough: bool,

    /// Output extension override (default keeps the original video extension).
    #[serde(default)]
    pub output_extension: Option<String>,

    /// Video encoder for burn-in output (defaults to libx264).
    #[serde(default)]
    pub video_codec: Option<String>,

    /// Audio codec (defaults to `copy`).
    #[serde(default)]
    pub audio_codec: Option<String>,

    /// Target video bitrate (e.g., `"5000k"`).
    #[serde(default)]
    pub video_bitrate: Option<String>,

    /// Quality value (CRF for software, CQ for NVENC, global quality for QSV,
    /// QP for VA-API/AMF/Vulkan, 1–100 `-q:v` for VideoToolbox).
    #[serde(default = "default_crf")]
    pub crf: u8,

    /// Encoder preset (for codec families that support presets).
    #[serde(default = "default_preset")]
    pub preset: String,

    /// Hardware acceleration (e.g., `"cuda"`, `"qsv"`, `"vaapi"`, `"videotoolbox"`, `"d3d11va"`, `"vulkan"`).
    #[serde(default)]
    pub hwaccel: Option<String>,

    /// Hardware acceleration device (e.g., `"/dev/dri/renderD128"`, `"0"`).
    #[serde(default)]
    pub hwaccel_device: Option<String>,

    /// Additional FFmpeg output options appended before the output filename.
    #[serde(default)]
    pub output_options: Vec<String>,

    /// If true, overwrite existing outputs.
    #[serde(default = "default_true")]
    pub overwrite: bool,

    /// Optional fonts dir for libass.
    #[serde(default)]
    pub fonts_dir: Option<String>,

    /// If true, delete source video files that were successfully burned-in after all conversions succeed.
    #[serde(default = "default_false")]
    pub delete_source_videos_on_success: bool,

    /// If true, delete matched source `.ass` files for successfully burned-in videos after all conversions succeed.
    #[serde(default = "default_false")]
    pub delete_source_ass_on_success: bool,
}

impl Default for AssBurnInConfig {
    fn default() -> Self {
        Self {
            ffmpeg_path: None,
            match_strategy: AssMatchStrategy::default(),
            require_ass: true,
            passthrough_inputs: true,
            exclude_ass_from_passthrough: false,
            output_extension: None,
            video_codec: Some("libx264".to_string()),
            audio_codec: Some("copy".to_string()),
            video_bitrate: None,
            crf: default_crf(),
            preset: default_preset(),
            hwaccel: None,
            hwaccel_device: None,
            output_options: Vec::new(),
            overwrite: true,
            fonts_dir: None,
            delete_source_videos_on_success: false,
            delete_source_ass_on_success: false,
        }
    }
}

pub struct AssBurnInProcessor;

impl AssBurnInProcessor {
    pub fn new() -> Self {
        Self
    }

    fn resolve_ffmpeg_path(config: &AssBurnInConfig) -> String {
        srec_core::utils::tools::resolve(config.ffmpeg_path.as_deref(), "FFMPEG_PATH", "ffmpeg")
    }

    /// The check that `result` holds the content of `video`.
    fn content_check<'a>(
        config: &AssBurnInConfig,
        ffprobe_path: &'a str,
        video: &'a String,
        result: &'a Path,
    ) -> ContentCheck<'a> {
        let audio_codec = non_empty_trimmed(config.audio_codec.as_deref()).unwrap_or("copy");
        ContentCheck::of_copy(ffprobe_path, std::slice::from_ref(video), result)
            .with_tracks(
                TrackHandling::Encoded,
                TrackHandling::of_codec(Some(audio_codec)),
            )
            .with_output_options(&config.output_options)
    }

    fn escape_filter_path(value: &str) -> String {
        // FFmpeg parses the filtergraph and then the option value. Escape each layer;
        // shell quoting is unnecessary because the filter is passed as one argv item.
        let option = value.chars().fold(String::new(), |mut escaped, character| {
            if matches!(character, '\\' | '\'' | ':') || character.is_ascii_whitespace() {
                escaped.push('\\');
            }
            escaped.push(character);
            escaped
        });
        option
            .chars()
            .fold(String::new(), |mut escaped, character| {
                if matches!(character, '\\' | '\'' | '[' | ']' | ',' | ';')
                    || character.is_ascii_whitespace()
                {
                    escaped.push('\\');
                }
                escaped.push(character);
                escaped
            })
    }

    fn make_subtitles_filter(ass_path: &str, fonts_dir: Option<&str>) -> String {
        // Use the `subtitles` filter (works with .ass and supports fontsdir).
        let filename = Self::escape_filter_path(ass_path);
        if let Some(fonts) = fonts_dir {
            let fonts = Self::escape_filter_path(fonts);
            format!("subtitles=filename={}:fontsdir={}", filename, fonts)
        } else {
            format!("subtitles=filename={}", filename)
        }
    }

    fn build_args(
        video_path: &str,
        ass_path: &str,
        output_path: &str,
        config: &AssBurnInConfig,
    ) -> Vec<String> {
        let vcodec = non_empty_trimmed(config.video_codec.as_deref()).unwrap_or("libx264");
        let acodec = non_empty_trimmed(config.audio_codec.as_deref()).unwrap_or("copy");
        // `subtitles` renders via libass on CPU frames, so decoded frames must
        // remain in system memory before the filter and upload afterward when
        // targeting VA-API or Vulkan encoders.
        let hw_plan = plan_hw_pipeline(
            vcodec,
            config.hwaccel.as_deref(),
            config.hwaccel_device.as_deref(),
            false,
            true,
            &[],
        );

        let subtitles = Self::make_subtitles_filter(ass_path, config.fonts_dir.as_deref());
        let filter = hw_plan
            .compose_video_filter(vec![subtitles], None)
            .unwrap_or_default();

        let mut args: Vec<String> = Vec::new();
        if config.overwrite {
            args.push("-y".to_string());
        }
        args.extend([
            "-hide_banner".to_string(),
            "-nostats".to_string(),
            "-loglevel".to_string(),
            "info".to_string(),
            "-progress".to_string(),
            "pipe:1".to_string(),
        ]);
        args.extend(hw_plan.input_args);
        args.extend([
            "-i".to_string(),
            video_path.to_string(),
            "-vf".to_string(),
            filter,
            "-c:v".to_string(),
            vcodec.to_string(),
        ]);

        let video_bitrate = non_empty_trimmed(config.video_bitrate.as_deref());
        if let Some(bitrate) = video_bitrate {
            args.extend(["-b:v".to_string(), bitrate.to_string()]);
        }

        append_quality_args(&mut args, vcodec, config.crf, video_bitrate.is_some());
        append_preset_args(&mut args, vcodec, &config.preset);
        args.extend(["-c:a".to_string(), acodec.to_string()]);
        args.extend(config.output_options.iter().cloned());
        args.push(output_path.to_string());
        args
    }

    fn determine_output_path_for_video(
        input_path: &str,
        config: &AssBurnInConfig,
        output_override: Option<&str>,
    ) -> Result<String> {
        let input_abs = super::paths::lexical_absolute(input_path);

        if let Some(out) = output_override.filter(|s| !s.is_empty()) {
            let out_abs = super::paths::lexical_absolute(out);
            if super::paths::spelling_equal(&input_abs, &out_abs, super::paths::CasePolicy::Windows)
            {
                return Err(srec_core::CoreError::PipelineError(
                    "ASS burn-in output path must not be the same as the input path".to_string(),
                ));
            }
            return Ok(out.to_string());
        }

        let input_path_obj = Path::new(input_path);
        let parent = input_path_obj.parent().unwrap_or(Path::new("."));
        let stem = input_path_obj
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let ext = config
            .output_extension
            .as_deref()
            .or_else(|| input_path_obj.extension().and_then(|s| s.to_str()))
            .unwrap_or("mp4");

        let candidate = parent
            .join(format!("{}_burnin.{}", stem, ext))
            .to_string_lossy()
            .to_string();
        let candidate_abs = super::paths::lexical_absolute(&candidate);
        if super::paths::spelling_equal(
            &input_abs,
            &candidate_abs,
            super::paths::CasePolicy::Windows,
        ) {
            return Ok(parent
                .join(format!("{}_burnin2.{}", stem, ext))
                .to_string_lossy()
                .to_string());
        }
        Ok(candidate)
    }

    /// Subtitle candidates recorded for `video_path` by the session pairing:
    /// each danmu path of the video's segment with an `.ass` extension.
    /// Resolve the subtitle for one video. With session pairing the recorded
    /// candidate is looked for among the job's inputs first, which resolves a
    /// subtitle an upstream step relocated; then any input with the video's
    /// stem; then the candidate on disk. Inputs outrank a file next to the
    /// recording so a stale subtitle from an earlier run never wins over the
    /// one this job produced.
    async fn resolve_ass_for_video(
        video_path: &str,
        strategy: AssMatchStrategy,
        manifest: Option<&PipelineInputManifest>,
        inputs: &[String],
        ass_by_stem: &HashMap<String, String>,
    ) -> Result<Option<String>> {
        let candidates = match (strategy, manifest) {
            (AssMatchStrategy::Manifest, Some(manifest)) => {
                manifest.made_from_danmu_of(video_path, "ass")
            }
            _ => Vec::new(),
        };
        for candidate in &candidates {
            let candidate_abs = lexical_absolute(candidate);
            if let Some(input) = inputs.iter().find(|input| {
                spelling_equal(
                    &lexical_absolute(input),
                    &candidate_abs,
                    CasePolicy::Windows,
                )
            }) {
                return Ok(Some(input.clone()));
            }
        }
        if let Some(ass) = Self::match_ass_by_stem(video_path, ass_by_stem) {
            return Ok(Some(ass));
        }
        for candidate in candidates {
            if super::utils::try_exists(Path::new(&candidate)).await? {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }

    /// Key under which a subtitle is consumed once per job, so two videos with
    /// the same stem from different branches cannot both burn it.
    fn consumed_key(path: &str) -> String {
        let absolute = lexical_absolute(path);
        if cfg!(windows) {
            absolute.to_lowercase()
        } else {
            absolute
        }
    }

    fn build_ass_index(inputs: &[String]) -> HashMap<String, String> {
        // Map lowercased file stem -> full path for `.ass` inputs.
        let mut map = HashMap::new();
        for path in inputs {
            if path.to_lowercase().ends_with(".ass")
                && let Some(stem) = Path::new(path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
            {
                map.insert(stem.to_lowercase(), path.clone());
            }
        }
        map
    }

    fn match_ass_by_stem(
        video_path: &str,
        ass_by_stem: &HashMap<String, String>,
    ) -> Option<String> {
        let stem = Path::new(video_path)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())?;
        let stem_key = stem.to_lowercase();
        if let Some(ass) = ass_by_stem.get(&stem_key) {
            return Some(ass.clone());
        }
        let alt = format!("{}_danmaku", stem_key);
        ass_by_stem.get(&alt).cloned()
    }

    fn build_passthrough_outputs(
        inputs: &[String],
        exclude_ass: bool,
        exclude_paths: &HashSet<String>,
    ) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::<String>::new();
        for p in inputs {
            if exclude_paths.contains(p) {
                continue;
            }
            if exclude_ass && p.to_lowercase().ends_with(".ass") {
                continue;
            }
            if seen.insert(p.clone()) {
                out.push(p.clone());
            }
        }
        out
    }
}

impl Default for AssBurnInProcessor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Processor for AssBurnInProcessor {
    fn contract(&self) -> ProcessorContract {
        // It finds each video's subtitle through the manifest or next to its
        // danmu, so it needs the video and chat of one segment together.
        // `passthrough_inputs` (on by default) also hands the inputs on.
        ProcessorContract {
            accepts: &[FileKind::Video],
            needs: Needs::VideoWithChat,
            produces: Produces::SameKind,
            passes_on_skipped: false,
            tools: &[Tool::Ffmpeg],
            checked: true,
        }
    }

    fn file_flow(&self, config: &serde_json::Value) -> FileFlow {
        let config: AssBurnInConfig = super::utils::step_config(config);
        FileFlow {
            passes_inputs: config.passthrough_inputs,
            withholds: config
                .exclude_ass_from_passthrough
                .then_some(FileKind::Subtitle),
            removed_kinds: match (
                config.delete_source_videos_on_success,
                config.delete_source_ass_on_success,
            ) {
                (true, false) => &[FileKind::Video],
                (false, true) => &[FileKind::Subtitle],
                _ => &[FileKind::Video, FileKind::Subtitle],
            },
            ..FileFlow::of(&self.contract())
        }
        .removing_sources(
            "delete_source_ass_on_success",
            config.delete_source_ass_on_success,
        )
        .removing_sources(
            "delete_source_videos_on_success",
            config.delete_source_videos_on_success,
        )
    }

    fn written_file(&self, config: &serde_json::Value) -> Option<WrittenFile> {
        let config: AssBurnInConfig = super::utils::step_config(config);
        Some(
            WrittenFile::version(
                MadeFrom::EachWith(Partner {
                    ext: "ass",
                    beside_danmu: config.match_strategy == AssMatchStrategy::Manifest,
                    required: config.require_ass,
                }),
                VideoRole::Burned,
                config.output_extension.as_deref(),
            )
            .with_suffix("_burnin")
            .overwriting(config.overwrite),
        )
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        super::utils::step_config_error::<AssBurnInConfig>(config).map(ConfigProblem::Ignored)
    }

    fn tool_command(&self, tool: Tool, config: Option<&str>) -> Option<String> {
        let config: AssBurnInConfig = config
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default();
        (tool == Tool::Ffmpeg).then(|| Self::resolve_ffmpeg_path(&config))
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Cpu
    }

    fn job_types(&self) -> Vec<&'static str> {
        vec!["ass_burnin", "burn_ass", "burn_subtitles"]
    }

    fn name(&self) -> &'static str {
        "AssBurnInProcessor"
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        let start = std::time::Instant::now();
        let mut logs = Vec::new();

        let config: AssBurnInConfig =
            parse_config_or_default(input.config.as_deref(), ctx, "ass_burnin", Some(&mut logs));

        if input.inputs.is_empty() {
            return Err(srec_core::CoreError::PipelineError(
                "No input files specified for ass_burnin".to_string(),
            ));
        }

        let ffmpeg = Self::resolve_ffmpeg_path(&config);
        let ffprobe = srec_core::utils::tools::resolve(None, "FFPROBE_PATH", "ffprobe");
        let removes_sources =
            config.delete_source_videos_on_success || config.delete_source_ass_on_success;

        let ass_by_stem = Self::build_ass_index(&input.inputs);

        // Determine which inputs are videos.
        let mut video_inputs = Vec::new();
        for p in &input.inputs {
            let ext = get_extension(p).unwrap_or_default();
            if is_video(&ext) {
                video_inputs.push(p.clone());
            }
        }

        if video_inputs.is_empty() {
            let duration = start.elapsed().as_secs_f64();
            logs.push(JobLogEntry::info("No video inputs found; passing through"));
            let outputs = if config.passthrough_inputs {
                Self::build_passthrough_outputs(
                    &input.inputs,
                    config.exclude_ass_from_passthrough,
                    &HashSet::new(),
                )
            } else {
                vec![]
            };
            let skipped_inputs = input
                .inputs
                .iter()
                .map(|path| {
                    SkippedInput::new(path.as_str(), SkipReason::WrongKind, outputs.contains(path))
                })
                .collect();
            return Ok(ProcessorOutput {
                outputs,
                skipped_inputs,
                duration_secs: duration,
                metadata: Some(
                    serde_json::json!({
                        "status": "skipped",
                        "reason": "no_video_inputs",
                    })
                    .to_string(),
                ),
                logs,
                ..Default::default()
            });
        }

        // Output mapping contract: map outputs[] against video_inputs (not full inputs list).
        let plan = super::planning::OutputPlan::selected(&video_inputs, &input.outputs)
            .map_err(|_| srec_core::CoreError::PipelineError(format!("ass_burnin batch job requires outputs to be empty or have the same length as selected video inputs (videos={}, outputs={})", video_inputs.len(), input.outputs.len())))?;
        let output_paths = plan
            .items()
            .map(|(video, output)| Self::determine_output_path_for_video(video, &config, output))
            .collect::<Result<Vec<_>>>()?;

        let mut batch = OutputBatch::new(&input.inputs, ctx);
        for video in &video_inputs {
            batch.protect(Path::new(video));
        }
        let mut produced = Vec::new();
        let mut succeeded_inputs = Vec::new();
        let mut skipped_inputs = Vec::new();
        let mut removable_videos = Vec::new();
        let mut removable_ass = Vec::new();
        let mut consumed_ass = HashSet::<String>::new();
        let mut total_duration = 0.0;
        let mut input_size_bytes = 0u64;
        let mut output_size_bytes = 0u64;

        for (idx, video_path) in video_inputs.iter().enumerate() {
            ctx.progress
                .set_batch_item(idx, video_inputs.len(), video_path);
            let output_path = &output_paths[idx];

            if !super::utils::try_exists(Path::new(video_path)).await? {
                return Err(srec_core::CoreError::PipelineError(format!(
                    "Video input does not exist: {}",
                    video_path
                )));
            }

            let ass_path = Self::resolve_ass_for_video(
                video_path,
                config.match_strategy,
                input.manifest.as_deref(),
                &input.inputs,
                &ass_by_stem,
            )
            .await?;

            let Some(ass_path) = ass_path else {
                if config.require_ass {
                    return Err(srec_core::CoreError::PipelineError(format!(
                        "No ASS subtitle found for video input: {}",
                        video_path
                    )));
                }
                skipped_inputs.push(SkippedInput::new(
                    video_path.as_str(),
                    SkipReason::NoMatchingSubtitle,
                    true,
                ));
                continue;
            };

            if !super::utils::try_exists(Path::new(&ass_path)).await? {
                if config.require_ass {
                    return Err(srec_core::CoreError::PipelineError(format!(
                        "Matched ASS subtitle does not exist for video {}: {}",
                        video_path, ass_path
                    )));
                }
                skipped_inputs.push(
                    SkippedInput::new(video_path.as_str(), SkipReason::SubtitleMissing, true)
                        .with_detail(ass_path),
                );
                continue;
            }

            // Only a subtitle that exists can be consumed: a missing match must
            // not mark later videos of the same recording as already burned.
            if !consumed_ass.insert(Self::consumed_key(&ass_path)) {
                let reason =
                    format!("subtitle {ass_path} was already burned into an earlier video");
                logs.push(JobLogEntry::warn(format!(
                    "Skipping {video_path}: {reason}"
                )));
                skipped_inputs.push(
                    SkippedInput::new(video_path.as_str(), SkipReason::SubtitleAlreadyUsed, true)
                        .with_detail(ass_path),
                );
                continue;
            }

            if !config.overwrite && super::utils::try_exists(Path::new(output_path)).await? {
                return Err(srec_core::CoreError::PipelineError(format!(
                    "Output already exists and overwrite is disabled: {}",
                    output_path
                )));
            }

            batch.protect(Path::new(&ass_path));
            let temp_path = batch
                .stage(Path::new(output_path), config.overwrite)
                .await?;
            let temp_path_str = temp_path.to_string_lossy().into_owned();
            let args = Self::build_args(video_path, &ass_path, &temp_path_str, &config);

            info!("Burning ASS into {} -> {}", video_path, output_path);
            debug!("FFmpeg args: {:?}", args);

            let mut cmd = Command::new(&ffmpeg);
            srec_core::utils::configure_ffmpeg_locale(&mut cmd);
            cmd.args(&args);

            let command_output = crate::processors::utils::run_ffmpeg_with_progress(
                &mut cmd,
                &ctx.progress,
                Some(ctx.log_sink.clone()),
                None,
            )
            .await?;

            total_duration += command_output.duration;
            let run_logs_start = logs.len();
            logs.extend(command_output.logs);

            if !command_output.status.success() {
                return Err(srec_core::CoreError::PipelineError(format!(
                    "ffmpeg burn-in failed for {}",
                    video_path
                )));
            }

            output_size_bytes = output_size_bytes.saturating_add(output_size(&temp_path).await?);
            if removes_sources
                && Self::content_check(&config, &ffprobe, video_path, &temp_path)
                    .with_run_logs(&logs[run_logs_start..])
                    .sources_may_be_removed(ctx)
                    .await?
            {
                removable_videos.push(video_path.clone());
                removable_ass.push(ass_path);
            }
            if let Ok(metadata) = tokio::fs::metadata(video_path).await {
                input_size_bytes = input_size_bytes.saturating_add(metadata.len());
            }
            produced.push(output_path.clone());
            succeeded_inputs.push(video_path.clone());
        }

        batch.commit().await?;

        // Delete sources only after all burn-ins have succeeded (best-effort).
        let mut deleted_paths = HashSet::<String>::new();
        let mut removed_video_count = 0usize;
        let mut failed_remove_video_count = 0usize;
        if config.delete_source_videos_on_success {
            let summary =
                super::utils::remove_sources(&removable_videos, "source video", ctx).await;
            removed_video_count = summary.removed.len();
            failed_remove_video_count = summary.failed.len();
            deleted_paths.extend(summary.removed);
        }

        let mut removed_ass_count = 0usize;
        let mut failed_remove_ass_count = 0usize;
        if config.delete_source_ass_on_success {
            let mut seen = HashSet::new();
            let unique: Vec<&String> = removable_ass
                .iter()
                .filter(|ass| seen.insert(*ass))
                .collect();
            let summary = super::utils::remove_sources(unique, "source ass", ctx).await;
            removed_ass_count = summary.removed.len();
            failed_remove_ass_count = summary.failed.len();
            deleted_paths.extend(summary.removed);
        }

        // Outputs for chaining: pass the inputs through when configured; otherwise
        // only the videos this job did not burn stay available downstream.
        let mut outputs = Vec::new();
        if config.passthrough_inputs {
            outputs.extend(Self::build_passthrough_outputs(
                &input.inputs,
                config.exclude_ass_from_passthrough,
                &deleted_paths,
            ));
        } else {
            outputs.extend(skipped_inputs.iter().map(|skipped| skipped.path.clone()));
        }
        // Append produced burn-in videos (dedup).
        let mut seen = outputs.iter().cloned().collect::<HashSet<_>>();
        for p in &produced {
            if seen.insert(p.clone()) {
                outputs.push(p.clone());
            }
        }

        Ok(ProcessorOutput {
            outputs,
            duration_secs: start.elapsed().as_secs_f64().max(total_duration),
            metadata: Some(
                serde_json::json!({
                    "videos": video_inputs.len(),
                    "produced": produced.len(),
                    "require_ass": config.require_ass,
                    "match_strategy": format!("{:?}", config.match_strategy),
                    "delete_source_videos_on_success": config.delete_source_videos_on_success,
                    "delete_source_ass_on_success": config.delete_source_ass_on_success,
                    "removed_video_count": removed_video_count,
                    "failed_remove_video_count": failed_remove_video_count,
                    "removed_ass_count": removed_ass_count,
                    "failed_remove_ass_count": failed_remove_ass_count,
                })
                .to_string(),
            ),
            items_produced: produced,
            input_size_bytes: (!succeeded_inputs.is_empty()).then_some(input_size_bytes),
            output_size_bytes: (!succeeded_inputs.is_empty()).then_some(output_size_bytes),
            succeeded_inputs,
            skipped_inputs,
            logs,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// ffmpeg unescapes the filtergraph layer and then the option layer, which
    /// gives back each original path: the drive colon and backslashes stay in
    /// the filename, and only the bare `:` separates `fontsdir`.
    #[test]
    fn subtitles_filter_keeps_windows_paths_spaces_and_fontsdir_intact() {
        assert_eq!(
            AssBurnInProcessor::make_subtitles_filter(r"C:\rec\a b.ass", None),
            r"subtitles=filename=C\\:\\\\rec\\\\a\\\ b.ass"
        );
        assert_eq!(
            AssBurnInProcessor::make_subtitles_filter(
                "/rec/My Show's [1], part:2.ass",
                Some("/fonts/Noto Sans")
            ),
            r"subtitles=filename=/rec/My\\\ Show\\\'s\\\ \[1\]\,\\\ part\\:2.ass:fontsdir=/fonts/Noto\\\ Sans"
        );
    }

    #[tokio::test]
    #[ignore = "requires an installed FFmpeg binary with the subtitles filter"]
    async fn subtitle_filter_opens_paths_with_apostrophes_and_graph_delimiters() {
        let dir = tempfile::tempdir().unwrap();
        let subtitles = dir.path().join("Let's [play], now.srt");
        let fonts = dir.path().join("Font's [collection], now");
        tokio::fs::create_dir(&fonts).await.unwrap();
        tokio::fs::write(&subtitles, "1\n00:00:00,000 --> 00:00:01,000\nHello\n")
            .await
            .unwrap();
        let filter = AssBurnInProcessor::make_subtitles_filter(
            &subtitles.to_string_lossy(),
            Some(&fonts.to_string_lossy()),
        );
        let mut command = Command::new("ffmpeg");
        command
            .args([
                "-hide_banner",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=s=32x32:d=0.1",
                "-vf",
            ])
            .arg(filter)
            .args(["-frames:v", "1", "-f", "null", "-"]);
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            super::super::utils::run_command_with_logs(&mut command, None),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(output.status.success(), "{:?}", output.logs);
    }

    fn manifest(segments: &[(u32, &[&str], &[&str])]) -> PipelineInputManifest {
        use srec_core::domain::processor::{ManifestScope, ManifestSegment};
        PipelineInputManifest::new(
            "session",
            "streamer",
            ManifestScope::Session,
            segments
                .iter()
                .map(|(index, video, danmu)| ManifestSegment {
                    segment_index: *index,
                    video: video.iter().map(|path| path.to_string()).collect(),
                    danmu: danmu.iter().map(|path| path.to_string()).collect(),
                    paired: Vec::new(),
                })
                .collect(),
        )
    }

    fn strings(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    /// A segment without danmu leaves its own video unpaired and does not shift
    /// the pairs of later segments.
    #[tokio::test]
    async fn session_pairing_survives_a_missing_middle_danmu() {
        let temp = TempDir::new().unwrap();
        let path = |name: &str| temp.path().join(name).to_string_lossy().into_owned();
        let manifest = manifest(&[
            (0, &[&path("0.mp4")], &[&path("0.xml")]),
            (1, &[&path("1.mp4")], &[]),
            (2, &[&path("2.mp4")], &[&path("2.xml")]),
        ]);
        let inputs = strings(&[
            &path("0.mp4"),
            &path("1.mp4"),
            &path("2.mp4"),
            &path("0.ass"),
            &path("2.ass"),
        ]);
        let ass_by_stem = AssBurnInProcessor::build_ass_index(&inputs);
        for (video, expected) in [
            ("0.mp4", Some(path("0.ass"))),
            ("1.mp4", None),
            ("2.mp4", Some(path("2.ass"))),
        ] {
            let resolved = AssBurnInProcessor::resolve_ass_for_video(
                &path(video),
                AssMatchStrategy::Manifest,
                Some(&manifest),
                &inputs,
                &ass_by_stem,
            )
            .await
            .unwrap();
            assert_eq!(resolved, expected, "{video}");
        }
    }

    /// The `.ass` derived from the recorded danmu path may be absent when an
    /// upstream step wrote it elsewhere: a subtitle with the video's stem among
    /// the inputs is used, and it keeps winning over a stale file next to the
    /// danmu. Only when no input carries a subtitle is the file on disk used.
    #[tokio::test]
    async fn derived_ass_prefers_inputs_over_a_file_next_to_the_danmu() {
        let temp = TempDir::new().unwrap();
        let path = |name: &str| temp.path().join(name).to_string_lossy().into_owned();
        let manifest = manifest(&[(0, &[&path("rec.mp4")], &[&path("orig/rec.xml")])]);
        let with_ass = strings(&[&path("rec.mp4"), &path("out/rec.ass")]);
        let video_only = strings(&[&path("rec.mp4")]);
        async fn resolve(
            video: &str,
            inputs: &[String],
            manifest: Option<&PipelineInputManifest>,
        ) -> Option<String> {
            AssBurnInProcessor::resolve_ass_for_video(
                video,
                AssMatchStrategy::Manifest,
                manifest,
                inputs,
                &AssBurnInProcessor::build_ass_index(inputs),
            )
            .await
            .unwrap()
        }
        let video = path("rec.mp4");
        assert_eq!(
            resolve(&video, &with_ass, Some(&manifest)).await,
            Some(path("out/rec.ass"))
        );
        assert_eq!(resolve(&video, &video_only, Some(&manifest)).await, None);

        tokio::fs::create_dir(temp.path().join("orig"))
            .await
            .unwrap();
        tokio::fs::write(temp.path().join("orig/rec.ass"), b"[Script Info]")
            .await
            .unwrap();
        assert_eq!(
            resolve(&video, &with_ass, Some(&manifest)).await,
            Some(path("out/rec.ass")),
            "a stale subtitle next to the danmu must not outrank the job's input"
        );
        assert_eq!(
            resolve(&video, &video_only, Some(&manifest)).await,
            Some(path("orig/rec.ass")),
            "with no subtitle among the inputs the recorded one on disk is used"
        );
        assert_eq!(
            resolve(&video, &with_ass, None).await,
            Some(path("out/rec.ass")),
            "without a pairing the stem index applies"
        );
    }

    /// Two videos from different branches that share a stem resolve to the same
    /// subtitle; only the first is burned and the second is skipped with a reason.
    /// A subtitle that is matched but missing on disk consumes nothing, so a
    /// later video of the same recording reports the missing file, not a burn
    /// that never happened.
    #[tokio::test]
    async fn duplicate_video_stems_consume_an_existing_subtitle_once() {
        let temp = TempDir::new().unwrap();
        let ffmpeg = super::super::output_tests::fake_success_ffmpeg(temp.path());
        let first = temp.path().join("a").join("rec.mp4");
        let second = temp.path().join("b").join("rec.mp4");
        let ass = temp.path().join("rec.ass");
        let lost_first = temp.path().join("a").join("lost.mp4");
        let lost_second = temp.path().join("b").join("lost.mp4");
        let lost_ass = temp.path().join("lost.ass");
        for video in [&first, &second, &lost_first, &lost_second] {
            tokio::fs::create_dir_all(video.parent().unwrap())
                .await
                .unwrap();
            tokio::fs::write(video, b"video").await.unwrap();
        }
        tokio::fs::write(&ass, b"[Script Info]").await.unwrap();
        let input = ProcessorInput {
            inputs: strings(&[
                &lost_first.to_string_lossy(),
                &lost_second.to_string_lossy(),
                &first.to_string_lossy(),
                &second.to_string_lossy(),
                &ass.to_string_lossy(),
                &lost_ass.to_string_lossy(),
            ]),
            config: Some(
                serde_json::json!({
                    "ffmpeg_path": ffmpeg,
                    "match_strategy": "stem",
                    "passthrough_inputs": false,
                    "require_ass": false,
                })
                .to_string(),
            ),
            ..Default::default()
        };

        let output = AssBurnInProcessor::new()
            .process(&input, &ProcessorContext::noop("test"))
            .await
            .unwrap();
        assert_eq!(output.succeeded_inputs, vec![first.to_string_lossy()]);
        // Passthrough is off: the burned video plus every video this job did
        // not burn, so the skipped copies still reach the next step.
        assert_eq!(
            output.outputs,
            vec![
                lost_first.to_string_lossy().into_owned(),
                lost_second.to_string_lossy().into_owned(),
                second.to_string_lossy().into_owned(),
                temp.path()
                    .join("a")
                    .join("rec_burnin.mp4")
                    .to_string_lossy()
                    .into_owned(),
            ]
        );
        assert_eq!(output.input_size_bytes, Some(b"video".len() as u64));
        assert!(output.output_size_bytes.is_some_and(|size| size > 0));
        assert_eq!(
            output
                .skipped_inputs
                .iter()
                .map(|skipped| (
                    skipped.path.clone(),
                    skipped.reason == SkipReason::SubtitleAlreadyUsed
                ))
                .collect::<Vec<_>>(),
            vec![
                (lost_first.to_string_lossy().into_owned(), false),
                (lost_second.to_string_lossy().into_owned(), false),
                (second.to_string_lossy().into_owned(), true),
            ]
        );
        assert!(!temp.path().join("b").join("rec_burnin.mp4").exists());
    }

    #[test]
    fn test_passthrough_filters_deleted_paths_and_ass() {
        let inputs = vec![
            "video.xml".to_string(),
            "video.mp4".to_string(),
            "subtitle.ass".to_string(),
        ];
        let mut exclude = HashSet::new();
        exclude.insert("video.mp4".to_string());

        let outputs = AssBurnInProcessor::build_passthrough_outputs(&inputs, true, &exclude);
        assert_eq!(outputs, vec!["video.xml"]);
    }

    #[test]
    fn test_build_args_hardware_encoders_keep_subtitles_on_cpu_and_map_flags() {
        let flag_value = |args: &[String], flag: &str| -> Option<String> {
            args.windows(2)
                .find(|pair| pair[0] == flag)
                .map(|pair| pair[1].clone())
        };

        // VA-API: subtitles render on CPU, then upload to VA-API; no `-hwaccel_output_format` or `-preset`.
        let vaapi = AssBurnInProcessor::build_args(
            "/rec/v.mp4",
            "/rec/v.ass",
            "/rec/out.mp4",
            &AssBurnInConfig {
                video_codec: Some("h264_vaapi".to_string()),
                hwaccel: Some("vaapi".to_string()),
                crf: 23,
                ..Default::default()
            },
        );
        assert_eq!(
            flag_value(&vaapi, "-vaapi_device").as_deref(),
            Some("/dev/dri/renderD128")
        );
        assert_eq!(flag_value(&vaapi, "-hwaccel_output_format"), None);
        assert_eq!(flag_value(&vaapi, "-qp").as_deref(), Some("23"));
        assert!(!vaapi.contains(&"-crf".to_string()));
        assert!(!vaapi.contains(&"-preset".to_string()));
        assert!(
            flag_value(&vaapi, "-vf")
                .unwrap()
                .ends_with(",format=nv12|vaapi,hwupload")
        );

        // NVENC: uses `-cq`, drops invalid software default preset `veryfast`, keeps valid `p4`.
        let nvenc_default_preset = AssBurnInProcessor::build_args(
            "/rec/v.mp4",
            "/rec/v.ass",
            "/rec/out.mp4",
            &AssBurnInConfig {
                video_codec: Some("h264_nvenc".to_string()),
                hwaccel: Some("cuda".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(
            flag_value(&nvenc_default_preset, "-cq").as_deref(),
            Some("23")
        );
        assert!(!nvenc_default_preset.contains(&"-crf".to_string()));
        assert!(!nvenc_default_preset.contains(&"-preset".to_string()));

        let nvenc_p4 = AssBurnInProcessor::build_args(
            "/rec/v.mp4",
            "/rec/v.ass",
            "/rec/out.mp4",
            &AssBurnInConfig {
                video_codec: Some("hevc_nvenc".to_string()),
                hwaccel: Some("cuda".to_string()),
                preset: "p4".to_string(),
                ..Default::default()
            },
        );
        assert_eq!(flag_value(&nvenc_p4, "-preset").as_deref(), Some("p4"));

        // VideoToolbox with bitrate (Intel Mac) skips `-q:v` and `-preset`.
        let vt = AssBurnInProcessor::build_args(
            "/rec/v.mp4",
            "/rec/v.ass",
            "/rec/out.mp4",
            &AssBurnInConfig {
                video_codec: Some("h264_videotoolbox".to_string()),
                hwaccel: Some("videotoolbox".to_string()),
                video_bitrate: Some("6000k".to_string()),
                output_options: vec!["-tag:v".to_string(), "avc1".to_string()],
                ..Default::default()
            },
        );
        assert_eq!(flag_value(&vt, "-b:v").as_deref(), Some("6000k"));
        assert!(!vt.contains(&"-q:v".to_string()));
        assert!(!vt.contains(&"-preset".to_string()));
        assert_eq!(flag_value(&vt, "-tag:v").as_deref(), Some("avc1"));

        // QSV with CPU subtitles explicitly downloads decoded frames to `nv12`
        // so `subtitles=` receives system-memory frames instead of `qsv` surfaces.
        let qsv = AssBurnInProcessor::build_args(
            "/rec/v.mp4",
            "/rec/v.ass",
            "/rec/out.mp4",
            &AssBurnInConfig {
                video_codec: Some("h264_qsv".to_string()),
                hwaccel: Some("qsv".to_string()),
                preset: "fast".to_string(),
                ..Default::default()
            },
        );
        assert_eq!(flag_value(&qsv, "-hwaccel").as_deref(), Some("qsv"));
        assert_eq!(
            flag_value(&qsv, "-hwaccel_output_format").as_deref(),
            Some("nv12")
        );
        assert_eq!(flag_value(&qsv, "-global_quality").as_deref(), Some("23"));
    }
}
