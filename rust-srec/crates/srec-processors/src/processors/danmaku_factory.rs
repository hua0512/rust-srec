//! DanmakuFactory processor for converting danmu XML to ASS subtitles.
//!
//! Designed for paired/session DAG pipelines where `inputs[]` may contain video and danmu files.
//! This processor:
//! - Selects danmu XML inputs (the session pairing's danmu files when the job carries one)
//! - Automatically resolves per-segment canvas dimensions from the paired video natively for
//!   FLV, MP4/MOV/M4S, and MPEG-TS/M2TS (falling back to `ffprobe` for other containers)
//!   (unless configured in `fixed` mode or overridden by explicit dimensions/flags)
//! - Converts them to `.ass` files natively in-process using the built-in `danmaku` Rust engine by
//!   default (external `DanmakuFactory` CLI execution via `binary_path` or `DANMAKU_FACTORY_PATH`
//!   is deprecated and will be removed in a future release), staged and published together
//! - Returns outputs that include the original inputs plus generated `.ass` paths for downstream steps

mod resolution;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tracing::{debug, info, warn};

pub use resolution::DanmakuResolutionMode;

use super::outputs::OutputBatch;
use super::paths::{CasePolicy, lexical_absolute, spelling_equal};
use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
};
use super::utils::parse_config_or_default;
use resolution::{
    VideoResolutionResolver, adapt_default_msgbox_for_canvas, inspect_msgbox_flags,
    inspect_resolution_flags, normalized_danmu_stem_key, stem_key,
};
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileFlow, FileKind, JobLogEntry, JobProgressSnapshot, MadeFrom, Needs, PipelineInputManifest,
    ProcessorContract, Produces, ProgressKind, SkipReason, SkippedInput, Tool, WrittenFile,
};

fn default_true() -> bool {
    true
}

fn default_args_template() -> Vec<String> {
    vec![
        "-i".to_string(),
        "{input}".to_string(),
        "-o".to_string(),
        "{output}".to_string(),
    ]
}

fn default_false() -> bool {
    false
}

/// Configuration for DanmakuFactory conversion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanmakuFactoryConfig {
    /// **Deprecated:** Optional path to an external `DanmakuFactory` binary (or command name in
    /// `PATH`).
    ///
    /// External `DanmakuFactory` CLI support (`binary_path` and `DANMAKU_FACTORY_PATH`) is
    /// deprecated and will be removed in a future release. Leave this unset (along with
    /// `DANMAKU_FACTORY_PATH`) to run conversion natively in-process using the built-in `danmaku`
    /// Rust engine, which is enabled by default.
    #[serde(default)]
    pub binary_path: Option<String>,

    /// Command args template. Supports `{input}` and `{output}` placeholders.
    #[serde(default = "default_args_template")]
    pub args: Vec<String>,

    /// Extra args appended after templated args.
    #[serde(default)]
    pub extra_args: Vec<String>,

    /// If true, overwrite existing output files.
    #[serde(default = "default_true")]
    pub overwrite: bool,

    /// If true, verifies the output file exists after the command succeeds.
    #[serde(default = "default_true")]
    pub verify_output_exists: bool,

    /// Convert only the danmu files recorded by the session pairing when the
    /// job carries one, instead of every `.xml` input.
    #[serde(default = "default_true")]
    pub prefer_manifest: bool,

    /// Include original inputs in outputs for downstream chaining.
    #[serde(default = "default_true")]
    pub passthrough_inputs: bool,

    /// If true, delete selected source XML files after all conversions succeed.
    ///
    /// When enabled and `passthrough_inputs=true`, the deleted XML paths are NOT passed through
    /// in the job outputs (to avoid dangling paths); manifest/video inputs are still preserved.
    #[serde(default = "default_false")]
    pub delete_source_xml_on_success: bool,

    // --- Optional visual, layout & filtering overrides (applied after `args` and before `extra_args`) ---
    /// How canvas resolution (`PlayResX` × `PlayResY`) is selected. When omitted, defaults to
    /// [`DanmakuResolutionMode::MatchAspect`] if both `width` and `height` are unset, or
    /// [`DanmakuResolutionMode::Fixed`] when explicit dimensions are configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_mode: Option<DanmakuResolutionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_area: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_area: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_time: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_time: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_speed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_margin: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_margin: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size_strict: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size_norm: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_blur: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_opacity: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_modes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_blocked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_usernames: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_msgbox: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msgbox_font_size: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msgbox_duration: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gift_min_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stat_modes: Vec<String>,
}

impl Default for DanmakuFactoryConfig {
    fn default() -> Self {
        Self {
            binary_path: None,
            args: default_args_template(),
            extra_args: Vec::new(),
            overwrite: true,
            verify_output_exists: true,
            prefer_manifest: true,
            passthrough_inputs: true,
            delete_source_xml_on_success: false,
            resolution_mode: None,
            width: None,
            height: None,
            display_area: None,
            scroll_area: None,
            scroll_time: None,
            fix_time: None,
            scroll_speed: None,
            density: None,
            line_spacing: None,
            top_margin: None,
            bottom_margin: None,
            width_mode: None,
            font_name: None,
            font_size: None,
            font_size_strict: None,
            font_size_norm: None,
            bold: None,
            opacity: None,
            outline: None,
            outline_blur: None,
            outline_opacity: None,
            shadow: None,
            block_modes: Vec::new(),
            save_blocked: None,
            show_usernames: None,
            show_msgbox: None,
            msgbox_font_size: None,
            msgbox_duration: None,
            gift_min_price: None,
            stat_modes: Vec::new(),
        }
    }
}

impl DanmakuFactoryConfig {
    /// Effective resolution mode after applying defaults for configs that omit `resolution_mode`.
    pub fn effective_resolution_mode(&self) -> DanmakuResolutionMode {
        match self.resolution_mode {
            Some(mode) => mode,
            None if self.width.is_some() || self.height.is_some() => DanmakuResolutionMode::Fixed,
            None => DanmakuResolutionMode::MatchAspect,
        }
    }

    /// Resolution mode accounting for CLI resolution flags in `args` and `extra_args`.
    fn runtime_resolution_mode(&self) -> DanmakuResolutionMode {
        let args_flags = inspect_resolution_flags(&self.args);
        let extra_flags = inspect_resolution_flags(&self.extra_args);
        if extra_flags.sets_both() {
            return DanmakuResolutionMode::Fixed;
        }
        if self.resolution_mode.is_none() && (args_flags.sets_any() || extra_flags.sets_any()) {
            return DanmakuResolutionMode::Fixed;
        }
        self.effective_resolution_mode()
    }

    /// Apply typed configuration overrides directly onto a native [`danmaku::Config`].
    fn apply_typed_overrides(&self, config: &mut danmaku::Config) -> Result<()> {
        let invalid = |msg: String| {
            srec_core::CoreError::PipelineError(format!(
                "Invalid DanmakuFactory configuration: {msg}"
            ))
        };
        let parse_pos_dur = |label: &str, secs: f64| -> Result<std::time::Duration> {
            if !secs.is_finite() || secs <= 0.0 {
                return Err(invalid(format!("{label} must be > 0.0s, got {secs}")));
            }
            std::time::Duration::try_from_secs_f64(secs)
                .map_err(|_| invalid(format!("{label} duration {secs}s is out of range")))
        };

        if let Some(w) = self.width {
            if !(1..=danmaku::MAX_CANVAS_DIM).contains(&w) {
                return Err(invalid(format!(
                    "width must be in 1..={}, got {w}",
                    danmaku::MAX_CANVAS_DIM
                )));
            }
            config.canvas.resolution.width = w;
        }
        if let Some(h) = self.height {
            if !(1..=danmaku::MAX_CANVAS_DIM).contains(&h) {
                return Err(invalid(format!(
                    "height must be in 1..={}, got {h}",
                    danmaku::MAX_CANVAS_DIM
                )));
            }
            config.canvas.resolution.height = h;
        }
        if let Some(v) = self.display_area {
            config.canvas.display_area = v;
        }
        if let Some(v) = self.scroll_area {
            config.canvas.scroll_area = v;
        }
        if let Some(v) = self.scroll_time {
            config.scroll.scroll_time = parse_pos_dur("scroll_time", v)?;
        }
        if let Some(v) = self.fix_time {
            config.scroll.fix_time = parse_pos_dur("fix_time", v)?;
        }
        if let Some(ref sp) = self.scroll_speed {
            let trimmed = sp.trim();
            if !trimmed.is_empty() {
                config.scroll.speed_mode = trimmed
                    .parse::<danmaku::ScrollSpeedMode>()
                    .map_err(|e| invalid(e.to_string()))?;
            }
        }
        if let Some(v) = self.density {
            config.scroll.density =
                danmaku::DensityMode::from_legacy_int(v).map_err(|e| invalid(e.to_string()))?;
        }
        if let Some(v) = self.line_spacing {
            config.scroll.line_spacing = v;
        }
        if let Some(v) = self.top_margin {
            config.canvas.top_margin = v;
        }
        if let Some(v) = self.bottom_margin {
            config.canvas.bottom_margin = v;
        }
        if let Some(ref wm) = self.width_mode {
            let trimmed = wm.trim();
            if !trimmed.is_empty() {
                config.scroll.width_mode = trimmed
                    .parse::<danmaku::WidthMode>()
                    .map_err(|e| invalid(e.to_string()))?;
            }
        }
        if let Some(ref font) = self.font_name {
            let trimmed = font.trim();
            if !trimmed.is_empty() {
                config.typography.font_name = trimmed.to_owned();
            }
        }
        if let Some(v) = self.font_size {
            config.typography.font_size =
                u32::try_from(v).map_err(|_| invalid(format!("font_size must be > 0, got {v}")))?;
        }
        if let Some(b) = self.font_size_strict {
            config.typography.font_size_strict = b;
        }
        if let Some(b) = self.font_size_norm {
            config.typography.font_size_norm = b;
        }
        if let Some(b) = self.bold {
            config.typography.bold = b;
        }
        if let Some(v) = self.opacity {
            config.typography.opacity = v;
        }
        if let Some(v) = self.outline {
            config.typography.outline = v;
        }
        if let Some(v) = self.outline_blur {
            config.typography.outline_blur = v;
        }
        if let Some(v) = self.outline_opacity {
            config.typography.outline_opacity = v;
        }
        if let Some(v) = self.shadow {
            config.typography.shadow = v;
        }
        let block_joined: Vec<&str> = self
            .block_modes
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !block_joined.is_empty() {
            config.filter.block_rules = block_joined
                .join("-")
                .parse::<danmaku::BlockRules>()
                .map_err(|e| invalid(e.to_string()))?;
        }
        if let Some(b) = self.save_blocked {
            config.output.save_blocked = b;
        }
        if let Some(b) = self.show_usernames {
            config.scroll.show_usernames = b;
        }
        if let Some(b) = self.show_msgbox {
            config.msgbox.enabled = b;
        }
        if let Some(v) = self.msgbox_font_size {
            config.msgbox.font_size = u32::try_from(v)
                .map_err(|_| invalid(format!("msgbox_font_size must be > 0, got {v}")))?;
        }
        if let Some(v) = self.msgbox_duration {
            if !v.is_finite() || v < 0.0 {
                return Err(invalid(format!("msgbox_duration must be >= 0.0s, got {v}")));
            }
            config.msgbox.duration_override = if v == 0.0 {
                None
            } else {
                Some(
                    std::time::Duration::try_from_secs_f64(v)
                        .map_err(|_| invalid(format!("msgbox_duration {v}s is out of range")))?,
                )
            };
        }
        if let Some(v) = self.gift_min_price {
            config.msgbox.gift_min_price = v;
        }
        let stat_joined: Vec<&str> = self
            .stat_modes
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !stat_joined.is_empty() {
            config.output.stat_mode = stat_joined
                .join("-")
                .parse::<danmaku::StatFlags>()
                .map_err(|e| invalid(e.to_string()))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExternalBinarySource {
    Config,
    Env,
}

impl ExternalBinarySource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Config => "binary_path",
            Self::Env => "DANMAKU_FACTORY_PATH",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExternalBinarySelection {
    binary: String,
    source: ExternalBinarySource,
}

enum ConversionOutcome {
    Produced { duration_secs: f64 },
    Empty { duration_secs: f64 },
}

pub struct DanmakuFactoryProcessor;

impl DanmakuFactoryProcessor {
    pub fn new() -> Self {
        Self
    }

    /// Resolve an explicit external `DanmakuFactory` CLI binary and where it was configured.
    ///
    /// **Deprecated:** External `DanmakuFactory` CLI execution (`binary_path` and
    /// `DANMAKU_FACTORY_PATH`) is deprecated and will be removed in a future release. When
    /// neither is set, conversion runs natively in-process via the built-in `danmaku` Rust
    /// engine.
    fn explicit_external_binary_with_env(
        config: &DanmakuFactoryConfig,
        env_binary: Option<&str>,
    ) -> Option<ExternalBinarySelection> {
        if let Some(binary) = config
            .binary_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(ExternalBinarySelection {
                binary: binary.to_owned(),
                source: ExternalBinarySource::Config,
            });
        }
        env_binary
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|binary| ExternalBinarySelection {
                binary: binary.to_owned(),
                source: ExternalBinarySource::Env,
            })
    }

    /// Return the external command path only when the deprecated external `DanmakuFactory` CLI
    /// override is explicitly configured via `binary_path` or `DANMAKU_FACTORY_PATH`.
    fn tool_command_with_env(
        &self,
        tool: Tool,
        config: Option<&str>,
        env_binary: Option<&str>,
    ) -> Option<String> {
        if tool != Tool::DanmakuFactory {
            return None;
        }
        let config: DanmakuFactoryConfig = config
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default();
        Self::explicit_external_binary_with_env(&config, env_binary).map(|sel| sel.binary)
    }

    fn substitute_args(template: &[String], input: &str, output: &str) -> Vec<String> {
        template
            .iter()
            .map(|arg| arg.replace("{input}", input).replace("{output}", output))
            .collect()
    }

    /// Append structured CLI flags for the deprecated external `DanmakuFactory` binary path.
    ///
    /// Native-only extensions (`width_mode` and `scroll_speed`) are intentionally omitted.
    /// External CLI support is deprecated and will be removed in a future release.
    fn append_structured_args(
        config: &DanmakuFactoryConfig,
        resolved_canvas: Option<danmaku::Resolution>,
        args: &mut Vec<String>,
    ) {
        fn push_kv(args: &mut Vec<String>, flag: &str, val: impl ToString) {
            args.push(flag.to_string());
            args.push(val.to_string());
        }

        if let Some(w) = resolved_canvas.map(|c| c.width).or(config.width) {
            push_kv(args, "--resx", w);
        }
        if let Some(h) = resolved_canvas.map(|c| c.height).or(config.height) {
            push_kv(args, "--resy", h);
        }
        if let Some(v) = config.display_area {
            push_kv(args, "--displayarea", v);
        }
        if let Some(v) = config.scroll_area {
            push_kv(args, "--scrollarea", v);
        }
        if let Some(v) = config.scroll_time {
            push_kv(args, "--scrolltime", v);
        }
        if let Some(v) = config.fix_time {
            push_kv(args, "--fixtime", v);
        }
        if let Some(v) = config.density {
            push_kv(args, "--density", v);
        }
        if let Some(v) = config.line_spacing {
            push_kv(args, "--line-spacing", v);
        }
        if let Some(v) = config.top_margin {
            push_kv(args, "--top-margin", v);
        }
        if let Some(v) = config.bottom_margin {
            push_kv(args, "--bottom-margin", v);
        }
        if let Some(ref font) = config.font_name {
            let trimmed = font.trim();
            if !trimmed.is_empty() {
                push_kv(args, "--fontname", trimmed);
            }
        }
        if let Some(v) = config.font_size {
            push_kv(args, "--fontsize", v);
        }
        if config.font_size_strict == Some(true) {
            args.push("--font-size-strict".to_string());
        }
        if config.font_size_norm == Some(true) {
            args.push("--font-size-norm".to_string());
        }
        if let Some(b) = config.bold {
            push_kv(args, "--bold", b);
        }
        if let Some(v) = config.opacity {
            push_kv(args, "--opacity", v);
        }
        if let Some(v) = config.outline {
            push_kv(args, "--outline", v);
        }
        if let Some(v) = config.outline_blur {
            push_kv(args, "--outline-blur", v);
        }
        if let Some(v) = config.outline_opacity {
            push_kv(args, "--outline-opacity", v);
        }
        if let Some(v) = config.shadow {
            push_kv(args, "--shadow", v);
        }
        let block_joined: Vec<&str> = config
            .block_modes
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !block_joined.is_empty() {
            push_kv(args, "--blockmode", block_joined.join("-"));
        }
        if let Some(b) = config.save_blocked {
            push_kv(args, "--saveblocked", b);
        }
        if let Some(b) = config.show_usernames {
            push_kv(args, "--showusernames", b);
        }
        if let Some(b) = config.show_msgbox {
            push_kv(args, "--showmsgbox", b);
        }
        if let Some(v) = config.msgbox_font_size {
            push_kv(args, "--msgboxfontsize", v);
        }
        if let Some(v) = config.msgbox_duration {
            push_kv(args, "--msgboxduration", v);
        }
        if let Some(v) = config.gift_min_price {
            push_kv(args, "--giftminprice", v);
        }
        let stat_joined: Vec<&str> = config
            .stat_modes
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !stat_joined.is_empty() {
            push_kv(args, "--statmode", stat_joined.join("-"));
        }
    }

    fn default_ass_output_for_xml(xml_path: &str) -> String {
        let path = Path::new(xml_path);
        let parent = path.parent().unwrap_or(Path::new("."));
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        parent
            .join(format!("{}.ass", stem))
            .to_string_lossy()
            .to_string()
    }

    fn is_xml(path: &str) -> bool {
        path.to_lowercase().ends_with(".xml")
    }

    /// XML inputs to convert. With a session pairing, the recorded danmu paths
    /// are resolved against the job's `.xml` inputs by spelling, then by exact or
    /// `_danmaku`-stripped stem so a relocated file still converts. An `.xml` input
    /// named like a video input, such as the chat of a merged video, converts too.
    /// When no recorded path resolves, every `.xml` input is converted, as without a
    /// pairing.
    fn select_danmu_xml_inputs(
        inputs: &[String],
        manifest: Option<&PipelineInputManifest>,
        prefer_manifest: bool,
    ) -> Vec<String> {
        let xml_inputs: Vec<&String> = inputs.iter().filter(|p| Self::is_xml(p)).collect();
        if prefer_manifest && let Some(manifest) = manifest {
            let mut selected = Vec::new();
            let mut seen = HashSet::<&str>::new();
            for danmu in manifest.danmu_inputs() {
                let danmu_abs = lexical_absolute(danmu);
                let resolved = xml_inputs
                    .iter()
                    .find(|input| {
                        spelling_equal(&lexical_absolute(input), &danmu_abs, CasePolicy::Windows)
                    })
                    .or_else(|| {
                        let stem = stem_key(danmu)?;
                        xml_inputs
                            .iter()
                            .find(|input| stem_key(input).is_some_and(|key| key == stem))
                    })
                    .or_else(|| {
                        let stem = normalized_danmu_stem_key(danmu)?;
                        xml_inputs.iter().find(|input| {
                            normalized_danmu_stem_key(input).is_some_and(|key| key == stem)
                        })
                    });
                if let Some(input) = resolved
                    && seen.insert(input.as_str())
                {
                    selected.push((*input).clone());
                }
            }
            if !selected.is_empty() {
                let videos: HashSet<String> = inputs
                    .iter()
                    .filter(|path| FileKind::of_path(path) == FileKind::Video)
                    .filter_map(|path| stem_key(path))
                    .collect();
                selected.extend(
                    xml_inputs
                        .into_iter()
                        .filter(|input| {
                            stem_key(input).is_some_and(|stem| videos.contains(&stem))
                                && !seen.contains(input.as_str())
                        })
                        .cloned(),
                );
                return selected;
            }
        }

        xml_inputs.into_iter().cloned().collect()
    }

    fn build_outputs_for_chaining(
        inputs: &[String],
        ass_outputs: &[String],
        passthrough: bool,
        exclude_passthrough: &HashSet<String>,
    ) -> Vec<String> {
        let mut seen = HashSet::<String>::new();
        let mut out = Vec::new();

        if passthrough {
            for path in inputs {
                if exclude_passthrough.contains(path) {
                    continue;
                }
                if seen.insert(path.clone()) {
                    out.push(path.clone());
                }
            }
        }

        for path in ass_outputs {
            if seen.insert(path.clone()) {
                out.push(path.clone());
            }
        }

        out
    }

    #[allow(clippy::too_many_arguments)]
    async fn convert_one_external(
        external: &ExternalBinarySelection,
        warned_external: &mut bool,
        config: &DanmakuFactoryConfig,
        resolved_canvas: Option<danmaku::Resolution>,
        xml_path: &str,
        ass: &Path,
        temp_path: &Path,
        ctx: &ProcessorContext,
        logs: &mut Vec<JobLogEntry>,
    ) -> Result<ConversionOutcome> {
        if !*warned_external {
            *warned_external = true;
            let source = external.source.as_str();
            let recommendation = match external.source {
                ExternalBinarySource::Config => {
                    "Clear `binary_path` to use the built-in Rust engine."
                }
                ExternalBinarySource::Env => {
                    "Unset `DANMAKU_FACTORY_PATH` to use the built-in Rust engine."
                }
            };
            let deprecation_msg = format!(
                "External DanmakuFactory CLI configured via `{source}` is deprecated and will be removed in a future release. {recommendation}"
            );
            warn!(
                job_id = %ctx.job_id,
                source,
                binary = %external.binary,
                "{deprecation_msg}"
            );
            let warn_entry = JobLogEntry::warn(deprecation_msg);
            ctx.log_sink.try_send(warn_entry.clone());
            logs.push(warn_entry);
        }

        let temp = temp_path.to_string_lossy().into_owned();
        let mut args = Self::substitute_args(&config.args, xml_path, &temp);
        Self::append_structured_args(config, resolved_canvas, &mut args);
        args.extend(config.extra_args.iter().cloned());

        let mut cmd = Command::new(&external.binary);
        cmd.args(&args);
        debug!("DanmakuFactory args: {:?}", args);

        let command_output =
            crate::processors::utils::run_command_with_logs(&mut cmd, Some(ctx.log_sink.clone()))
                .await?;
        logs.extend(command_output.logs);

        if !command_output.status.success() {
            return Err(srec_core::CoreError::PipelineError(format!(
                "DanmakuFactory failed with exit code {:?} for input {}",
                command_output.status.code(),
                xml_path
            )));
        }

        if !super::utils::try_exists(temp_path).await? {
            if config.verify_output_exists {
                return Err(srec_core::CoreError::PipelineError(format!(
                    "DanmakuFactory reported success but output file was not created: {}",
                    ass.display()
                )));
            }
            let msg =
                format!("DanmakuFactory produced no output for {xml_path}; nothing to publish");
            warn!("{}", msg);
            logs.push(JobLogEntry::warn(msg));
            return Ok(ConversionOutcome::Empty {
                duration_secs: command_output.duration,
            });
        }

        Ok(ConversionOutcome::Produced {
            duration_secs: command_output.duration,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn convert_one_native(
        config: Arc<DanmakuFactoryConfig>,
        resolved_canvas: Option<danmaku::Resolution>,
        xml_path: &str,
        ass: &Path,
        temp_path: &Path,
        ctx: &ProcessorContext,
        logs: &mut Vec<JobLogEntry>,
    ) -> Result<ConversionOutcome> {
        let temp = temp_path.to_string_lossy().into_owned();
        let base_args = Self::substitute_args(&config.args, xml_path, &temp);
        debug!(
            "DanmakuFactory native base_args={:?} extra_args={:?}",
            base_args, config.extra_args
        );

        let item_start = std::time::Instant::now();
        let xml_display = xml_path.to_owned();
        let verify_output_exists = config.verify_output_exists;

        let (ignore_warnings, warnings, maybe_stats) =
            tokio::task::spawn_blocking(move || -> Result<_> {
                let mut inv = match danmaku::cli::parse_args(&base_args, None) {
                    Ok(danmaku::cli::CliAction::Convert(inv)) => inv,
                    Ok(danmaku::cli::CliAction::Help | danmaku::cli::CliAction::Version) => {
                        return Err(srec_core::CoreError::PipelineError(
                            "DanmakuFactory arguments requested help/version instead of conversion"
                                .to_string(),
                        ));
                    }
                    Err(err) => {
                        return Err(srec_core::CoreError::PipelineError(format!(
                            "Invalid DanmakuFactory arguments for {xml_display}: {err}"
                        )));
                    }
                };

                let default_msgbox = danmaku::MsgBoxConfig::default();
                let args_msgbox = inspect_msgbox_flags(&base_args);
                let extra_msgbox = inspect_msgbox_flags(&config.extra_args);
                let args_customized_msgbox = args_msgbox.sets_geometry
                    || inv.config.msgbox.size != default_msgbox.size
                    || inv.config.msgbox.pos != default_msgbox.pos;
                let user_set_msgbox_font = config.msgbox_font_size.is_some()
                    || args_msgbox.sets_font_size
                    || inv.config.msgbox.font_size != default_msgbox.font_size;

                config.apply_typed_overrides(&mut inv.config)?;
                if let Some(canvas) = resolved_canvas {
                    inv.config.canvas.resolution = canvas;
                }
                if !args_customized_msgbox {
                    adapt_default_msgbox_for_canvas(&mut inv.config, user_set_msgbox_font);
                }

                let resolution_before_extra = inv.config.canvas.resolution;
                if !config.extra_args.is_empty() {
                    let extra_warnings = danmaku::cli::apply_flags(
                        &mut inv.config,
                        &mut inv.blacklist_path,
                        &config.extra_args,
                    )
                    .map_err(|err| {
                        srec_core::CoreError::PipelineError(format!(
                            "Invalid DanmakuFactory extra_args for {xml_display}: {err}"
                        ))
                    })?;
                    inv.warnings.extend(extra_warnings);

                    if !args_customized_msgbox
                        && !extra_msgbox.sets_geometry
                        && inv.config.canvas.resolution != resolution_before_extra
                    {
                        let final_user_font = user_set_msgbox_font || extra_msgbox.sets_font_size;
                        if !final_user_font {
                            inv.config.msgbox.font_size = default_msgbox.font_size;
                        }
                        adapt_default_msgbox_for_canvas(&mut inv.config, final_user_font);
                    }
                }

                if let Some(ref bp) = inv.blacklist_path {
                    inv.config.filter.extend_from_file(bp).map_err(|err| {
                        srec_core::CoreError::PipelineError(format!(
                            "DanmakuFactory failed to load blacklist for {xml_display}: {err}"
                        ))
                    })?;
                }

                let converter = danmaku::Converter::new(inv.config).map_err(|err| {
                    srec_core::CoreError::PipelineError(format!(
                        "Invalid DanmakuFactory configuration for {xml_display}: {err}"
                    ))
                })?;

                let mut pool = converter.parse_files(&inv.inputs).map_err(|err| {
                    srec_core::CoreError::PipelineError(format!(
                        "DanmakuFactory native parse failed for {xml_display}: {err}"
                    ))
                })?;

                let mut all_warnings = inv.warnings;
                all_warnings.extend_from_slice(pool.warnings());

                if pool.is_empty() && !verify_output_exists {
                    return Ok((inv.ignore_warnings, all_warnings, None));
                }

                let write_opts = danmaku::WriteOptions::new()
                    .maybe_format(inv.write_options.format)
                    .overwrite(true)
                    .atomic(false);

                let report = converter
                    .write_pool_file(&mut pool, &inv.output_path, write_opts)
                    .map_err(|err| {
                        srec_core::CoreError::PipelineError(format!(
                            "DanmakuFactory native conversion failed for {xml_display}: {err}"
                        ))
                    })?;

                Ok((inv.ignore_warnings, all_warnings, Some(report.stats)))
            })
            .await
            .map_err(|err| {
                srec_core::CoreError::PipelineError(format!(
                    "DanmakuFactory native conversion task failed for {xml_path}: {err}"
                ))
            })??;

        let elapsed = item_start.elapsed().as_secs_f64();

        if !ignore_warnings {
            for warning in &warnings {
                let msg = warning.to_string();
                warn!("DanmakuFactory warning: {}", msg);
                let entry = JobLogEntry::warn(msg);
                ctx.log_sink.try_send(entry.clone());
                logs.push(entry);
            }
        }

        let Some(stats) = maybe_stats else {
            let msg = format!(
                "DanmakuFactory input {xml_path} contained no danmaku entries; nothing to publish"
            );
            warn!("{}", msg);
            let warn_entry = JobLogEntry::warn(msg);
            ctx.log_sink.try_send(warn_entry.clone());
            logs.push(warn_entry);
            return Ok(ConversionOutcome::Empty {
                duration_secs: elapsed,
            });
        };

        let info_entry = JobLogEntry::info(format!(
            "Converted {} -> {} (parsed={}, active={}, blocked={}, msgbox={})",
            xml_path,
            ass.display(),
            stats.total_parsed,
            stats.active_danmaku,
            stats.blocked_danmaku,
            stats.msgbox_rendered
        ));
        ctx.log_sink.try_send(info_entry.clone());
        logs.push(info_entry);

        Ok(ConversionOutcome::Produced {
            duration_secs: elapsed,
        })
    }
}

impl Default for DanmakuFactoryProcessor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Processor for DanmakuFactoryProcessor {
    fn contract(&self) -> ProcessorContract {
        // `passthrough_inputs` (on by default) also hands the inputs on.
        ProcessorContract {
            accepts: &[FileKind::Chat],
            needs: Needs::Single,
            produces: Produces::Kinds(&[FileKind::Subtitle]),
            passes_on_skipped: false,
            tools: &[Tool::DanmakuFactory],
            checked: true,
        }
    }

    fn file_flow(&self, config: &serde_json::Value) -> FileFlow {
        let config: DanmakuFactoryConfig = super::utils::step_config(config);
        FileFlow {
            passes_inputs: config.passthrough_inputs,
            ..FileFlow::of(&self.contract())
        }
        .removing_sources(
            "delete_source_xml_on_success",
            config.delete_source_xml_on_success,
        )
    }

    fn written_file(&self, config: &serde_json::Value) -> Option<WrittenFile> {
        let config: DanmakuFactoryConfig = super::utils::step_config(config);
        Some(
            WrittenFile::new(MadeFrom::Each, FileKind::Subtitle, "ass")
                .overwriting(config.overwrite),
        )
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        super::utils::step_config_error::<DanmakuFactoryConfig>(config).map(ConfigProblem::Ignored)
    }

    fn tool_command(&self, tool: Tool, config: Option<&str>) -> Option<String> {
        let env_binary = std::env::var("DANMAKU_FACTORY_PATH").ok();
        self.tool_command_with_env(tool, config, env_binary.as_deref())
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Cpu
    }

    fn job_types(&self) -> Vec<&'static str> {
        // All three job type names select the same XML-to-ASS processor.
        vec!["danmaku_factory", "danmu_to_ass", "danmu"]
    }

    fn name(&self) -> &'static str {
        "DanmakuFactoryProcessor"
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        let env_binary = std::env::var("DANMAKU_FACTORY_PATH").ok();
        let ffprobe_binary = srec_core::utils::tools::resolve(None, "FFPROBE_PATH", "ffprobe");
        self.process_with_tools(input, ctx, env_binary.as_deref(), &ffprobe_binary)
            .await
    }
}

impl DanmakuFactoryProcessor {
    #[cfg(test)]
    async fn process_with_env(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
        env_binary: Option<&str>,
    ) -> Result<ProcessorOutput> {
        self.process_with_tools(input, ctx, env_binary, "ffprobe")
            .await
    }

    async fn process_with_tools(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
        env_binary: Option<&str>,
        ffprobe_binary: &str,
    ) -> Result<ProcessorOutput> {
        let start = std::time::Instant::now();
        let mut logs = Vec::new();

        let config = Arc::new(parse_config_or_default::<DanmakuFactoryConfig>(
            input.config.as_deref(),
            ctx,
            "danmaku_factory",
            Some(&mut logs),
        ));

        if input.inputs.is_empty() {
            return Err(srec_core::CoreError::PipelineError(
                "No input files specified for danmaku_factory".to_string(),
            ));
        }

        let xml_inputs = Self::select_danmu_xml_inputs(
            &input.inputs,
            input.manifest.as_deref(),
            config.prefer_manifest,
        );
        let xml_count = xml_inputs.len();

        if xml_count == 0 {
            let duration = start.elapsed().as_secs_f64();
            info!("No danmu XML inputs found; passing through");
            logs.push(JobLogEntry::info(
                "No danmu XML inputs found; passing through",
            ));
            let outputs = Self::build_outputs_for_chaining(
                &input.inputs,
                &[],
                config.passthrough_inputs,
                &HashSet::new(),
            );
            let skipped_inputs = input
                .inputs
                .iter()
                .map(|path| {
                    SkippedInput::new(path.as_str(), SkipReason::WrongKind, outputs.contains(path))
                })
                .collect();
            return Ok(ProcessorOutput {
                outputs,
                duration_secs: duration,
                metadata: Some(
                    serde_json::json!({
                        "status": "skipped",
                        "reason": "no_danmu_xml_inputs",
                    })
                    .to_string(),
                ),
                logs,
                skipped_inputs,
                ..Default::default()
            });
        }

        // Batch output mapping contract applies to selected XML inputs.
        let plan = super::planning::OutputPlan::selected(&xml_inputs, &input.outputs)
            .map_err(|_| srec_core::CoreError::PipelineError(format!("danmaku_factory batch job requires outputs to be empty or have the same length as selected XML inputs (xml_inputs={}, outputs={})", xml_count, input.outputs.len())))?;
        let ass_outputs: Vec<String> = plan
            .items()
            .map(|(xml, output)| {
                output
                    .map(str::to_owned)
                    .unwrap_or_else(|| Self::default_ass_output_for_xml(xml))
            })
            .collect();

        let external_binary = Self::explicit_external_binary_with_env(&config, env_binary);
        let mut resolver = VideoResolutionResolver::new(
            ffprobe_binary,
            config.runtime_resolution_mode(),
            config.width,
            config.height,
            &input.inputs,
            input.manifest.as_deref(),
            config.prefer_manifest,
            xml_count,
        );
        let mut warned_external = false;
        let mut duration_secs = 0.0;
        let mut delete_warnings: Vec<String> = Vec::new();

        info!(
            "DanmakuFactory converting {} XML files (engine={}, resolution_mode={}, passthrough_inputs={})",
            xml_count,
            if external_binary.is_some() {
                "external"
            } else {
                "native"
            },
            resolver.mode().as_str(),
            config.passthrough_inputs
        );

        // Every `.ass` is written to a staged temporary path and published only
        // after the whole batch converted, so a failure or timeout mid-batch
        // leaves no truncated subtitle at a destination a retry would refuse
        // to overwrite.
        let mut batch = OutputBatch::new(&input.inputs, ctx);
        let mut produced = Vec::new();
        let mut converted_xml = Vec::new();
        let mut empty_xml = Vec::new();

        for (index, (xml_path, ass_path)) in xml_inputs.iter().zip(ass_outputs.iter()).enumerate() {
            // DanmakuFactory reports no progress of its own, so each file is
            // an equal share of the job, reached when its conversion starts.
            ctx.progress.set_batch_item(index, xml_count, xml_path);
            let mut snapshot = JobProgressSnapshot::new(ProgressKind::Danmaku);
            snapshot.percent = Some(0.0);
            ctx.progress.report(snapshot);

            let xml = PathBuf::from(xml_path);
            let ass = PathBuf::from(ass_path);

            if !super::utils::try_exists(&xml).await? {
                return Err(srec_core::CoreError::PipelineError(format!(
                    "DanmakuFactory input XML does not exist: {}",
                    xml.display()
                )));
            }

            if !config.overwrite && super::utils::try_exists(&ass).await? {
                return Err(srec_core::CoreError::PipelineError(format!(
                    "DanmakuFactory output already exists and overwrite is disabled: {}",
                    ass.display()
                )));
            }

            let temp_path = batch.stage(&ass, config.overwrite).await?;
            let resolved_canvas = resolver.resolve_for_xml(xml_path, ctx, &mut logs).await?;

            let outcome = if let Some(ref external) = external_binary {
                Self::convert_one_external(
                    external,
                    &mut warned_external,
                    &config,
                    resolved_canvas,
                    xml_path,
                    &ass,
                    &temp_path,
                    ctx,
                    &mut logs,
                )
                .await?
            } else {
                Self::convert_one_native(
                    Arc::clone(&config),
                    resolved_canvas,
                    xml_path,
                    &ass,
                    &temp_path,
                    ctx,
                    &mut logs,
                )
                .await?
            };

            match outcome {
                ConversionOutcome::Produced {
                    duration_secs: item_secs,
                } => {
                    duration_secs += item_secs;
                    produced.push(ass_path.clone());
                    converted_xml.push(xml_path.clone());
                }
                ConversionOutcome::Empty {
                    duration_secs: item_secs,
                } => {
                    duration_secs += item_secs;
                    batch.discard(&temp_path);
                    empty_xml.push(xml_path.clone());
                }
            }
        }

        batch.commit().await?;

        // Only an XML whose subtitle was published may be deleted; one whose
        // conversion produced nothing is the only danmu left for that segment.
        let mut removed_xml_count = 0usize;
        let mut failed_remove_xml_count = 0usize;
        if config.delete_source_xml_on_success {
            let summary = super::utils::remove_sources(&converted_xml, "source XML", ctx).await;
            removed_xml_count = summary.removed.len();
            failed_remove_xml_count = summary.failed.len();
            delete_warnings.extend(summary.failed);
        }

        let duration = start.elapsed().as_secs_f64().max(duration_secs);

        let mut exclude_passthrough = HashSet::new();
        if config.delete_source_xml_on_success && config.passthrough_inputs {
            // Avoid returning dangling paths when we deleted the sources.
            exclude_passthrough.extend(converted_xml.iter().cloned());
        }

        // For downstream steps we keep original inputs (video/xml) and append published `.ass`.
        let outputs = Self::build_outputs_for_chaining(
            &input.inputs,
            &produced,
            config.passthrough_inputs,
            &exclude_passthrough,
        );
        let skipped_inputs = empty_xml
            .into_iter()
            .map(|xml| {
                let passed_on = outputs.contains(&xml);
                SkippedInput::new(xml, SkipReason::NoOutputProduced, passed_on)
            })
            .collect();

        Ok(ProcessorOutput {
            outputs,
            duration_secs: duration,
            metadata: Some(
                serde_json::json!({
                    "xml_inputs": xml_count,
                    "ass_outputs": produced.len(),
                    "resolution_mode": resolver.mode().as_str(),
                    "passthrough_inputs": config.passthrough_inputs,
                    "delete_source_xml_on_success": config.delete_source_xml_on_success,
                    "removed_xml_count": removed_xml_count,
                    "failed_remove_xml_count": failed_remove_xml_count,
                    "delete_warnings": delete_warnings,
                })
                .to_string(),
            ),
            items_produced: produced,
            succeeded_inputs: converted_xml,
            skipped_inputs,
            logs,
            ..Default::default()
        })
    }
}
