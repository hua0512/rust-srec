//! DanmakuFactory processor for converting danmu XML to ASS subtitles.
//!
//! Designed for paired/session DAG pipelines where `inputs[]` may contain video and danmu files.
//! This processor:
//! - Selects danmu XML inputs (the session pairing's danmu files when the job carries one)
//! - Converts them to `.ass` files natively in-process using the built-in `danmaku` Rust engine by
//!   default (external `DanmakuFactory` CLI execution via `binary_path` or `DANMAKU_FACTORY_PATH`
//!   is deprecated and will be removed in a future release), staged and published together
//! - Returns outputs that include the original inputs plus generated `.ass` paths for downstream steps

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tokio::process::Command;
use tracing::{debug, info, warn};

use super::outputs::OutputBatch;
use super::paths::{CasePolicy, lexical_absolute, spelling_equal};
use super::traits::{Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType};
use super::utils::parse_config_or_default;
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileKind, JobLogEntry, JobProgressSnapshot, Needs, PipelineInputManifest, ProcessorContract,
    Produces, ProgressKind, SkipReason, SkippedInput, Tool,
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
            config.canvas.resolution.width = w;
        }
        if let Some(h) = self.height {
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
    fn append_structured_args(config: &DanmakuFactoryConfig, args: &mut Vec<String>) {
        fn push_kv(args: &mut Vec<String>, flag: &str, val: impl ToString) {
            args.push(flag.to_string());
            args.push(val.to_string());
        }

        if let Some(w) = config.width {
            push_kv(args, "--resx", w);
        }
        if let Some(h) = config.height {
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
    /// are resolved against the job's `.xml` inputs by spelling, then by stem so
    /// a file an upstream step relocated still converts; when none resolves,
    /// every `.xml` input is converted, as without a pairing.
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
                        let stem = Self::stem_key(danmu)?;
                        xml_inputs
                            .iter()
                            .find(|input| Self::stem_key(input).is_some_and(|key| key == stem))
                    });
                if let Some(input) = resolved
                    && seen.insert(input.as_str())
                {
                    selected.push((*input).clone());
                }
            }
            if !selected.is_empty() {
                return selected;
            }
        }

        xml_inputs.into_iter().cloned().collect()
    }

    fn stem_key(path: &str) -> Option<String> {
        Path::new(path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_lowercase())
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
        self.process_with_env(input, ctx, env_binary.as_deref())
            .await
    }
}

impl DanmakuFactoryProcessor {
    async fn process_with_env(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
        env_binary: Option<&str>,
    ) -> Result<ProcessorOutput> {
        let start = std::time::Instant::now();
        let mut logs = Vec::new();

        let config: DanmakuFactoryConfig = parse_config_or_default(
            input.config.as_deref(),
            ctx,
            "danmaku_factory",
            Some(&mut logs),
        );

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
        let mut warned_external = false;
        let mut duration_secs = 0.0;
        let mut delete_warnings: Vec<String> = Vec::new();

        info!(
            "DanmakuFactory converting {} XML files (engine={}, passthrough_inputs={})",
            xml_count,
            if external_binary.is_some() {
                "external"
            } else {
                "native"
            },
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
            let temp = temp_path.to_string_lossy().into_owned();

            if let Some(ref external) = external_binary {
                if !warned_external {
                    warned_external = true;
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

                let mut args = Self::substitute_args(&config.args, xml_path, &temp);
                Self::append_structured_args(&config, &mut args);
                args.extend(config.extra_args.iter().cloned());

                let mut cmd = Command::new(&external.binary);
                cmd.args(&args);

                debug!("DanmakuFactory args: {:?}", args);

                let command_output = crate::processors::utils::run_command_with_logs(
                    &mut cmd,
                    Some(ctx.log_sink.clone()),
                )
                .await?;

                duration_secs += command_output.duration;
                logs.extend(command_output.logs);

                if !command_output.status.success() {
                    return Err(srec_core::CoreError::PipelineError(format!(
                        "DanmakuFactory failed with exit code {:?} for input {}",
                        command_output.status.code(),
                        xml.display()
                    )));
                }

                if !super::utils::try_exists(&temp_path).await? {
                    if config.verify_output_exists {
                        return Err(srec_core::CoreError::PipelineError(format!(
                            "DanmakuFactory reported success but output file was not created: {}",
                            ass.display()
                        )));
                    }
                    let msg = format!(
                        "DanmakuFactory produced no output for {}; nothing to publish",
                        xml.display()
                    );
                    warn!("{}", msg);
                    logs.push(JobLogEntry::warn(msg));
                    batch.discard(&temp_path);
                    empty_xml.push(xml_path.clone());
                    continue;
                }
            } else {
                let base_args = Self::substitute_args(&config.args, xml_path, &temp);
                debug!(
                    "DanmakuFactory native base_args={:?} extra_args={:?}",
                    base_args, config.extra_args
                );

                let item_start = std::time::Instant::now();
                let xml_display = xml.display().to_string();
                let native_cfg = config.clone();
                let verify_output_exists = config.verify_output_exists;

                let (ignore_warnings, warnings, maybe_stats) =
                    tokio::task::spawn_blocking(move || -> Result<_> {
                        let mut inv = match danmaku::cli::parse_args(&base_args, None) {
                            Ok(danmaku::cli::CliAction::Convert(inv)) => inv,
                            Ok(
                                danmaku::cli::CliAction::Help | danmaku::cli::CliAction::Version,
                            ) => {
                                return Err(srec_core::CoreError::PipelineError(
                                    "DanmakuFactory arguments requested help/version instead of conversion"
                                        .to_string(),
                                ));
                            }
                            Err(err) => {
                                return Err(srec_core::CoreError::PipelineError(format!(
                                    "Invalid DanmakuFactory arguments for {}: {}",
                                    xml_display, err
                                )));
                            }
                        };

                        native_cfg.apply_typed_overrides(&mut inv.config)?;

                        if !native_cfg.extra_args.is_empty() {
                            let extra_warnings = danmaku::cli::apply_flags(
                                &mut inv.config,
                                &mut inv.blacklist_path,
                                &native_cfg.extra_args,
                            )
                            .map_err(|err| {
                                srec_core::CoreError::PipelineError(format!(
                                    "Invalid DanmakuFactory extra_args for {}: {}",
                                    xml_display, err
                                ))
                            })?;
                            inv.warnings.extend(extra_warnings);
                        }

                        if let Some(ref bp) = inv.blacklist_path {
                            inv.config.filter.extend_from_file(bp).map_err(|err| {
                                srec_core::CoreError::PipelineError(format!(
                                    "DanmakuFactory failed to load blacklist for {}: {}",
                                    xml_display, err
                                ))
                            })?;
                        }

                        let converter = danmaku::Converter::new(inv.config).map_err(|err| {
                            srec_core::CoreError::PipelineError(format!(
                                "Invalid DanmakuFactory configuration for {}: {}",
                                xml_display, err
                            ))
                        })?;

                        let mut pool = converter.parse_files(&inv.inputs).map_err(|err| {
                            srec_core::CoreError::PipelineError(format!(
                                "DanmakuFactory native parse failed for {}: {}",
                                xml_display, err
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
                                    "DanmakuFactory native conversion failed for {}: {}",
                                    xml_display, err
                                ))
                            })?;

                        Ok((inv.ignore_warnings, all_warnings, Some(report.stats)))
                    })
                    .await
                    .map_err(|err| {
                        srec_core::CoreError::PipelineError(format!(
                            "DanmakuFactory native conversion task failed for {}: {}",
                            xml.display(),
                            err
                        ))
                    })??;

                duration_secs += item_start.elapsed().as_secs_f64();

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
                        "DanmakuFactory input {} contained no danmaku entries; nothing to publish",
                        xml.display()
                    );
                    warn!("{}", msg);
                    let warn_entry = JobLogEntry::warn(msg);
                    ctx.log_sink.try_send(warn_entry.clone());
                    logs.push(warn_entry);
                    batch.discard(&temp_path);
                    empty_xml.push(xml_path.clone());
                    continue;
                };

                let info_entry = JobLogEntry::info(format!(
                    "Converted {} -> {} (parsed={}, active={}, blocked={}, msgbox={})",
                    xml.display(),
                    ass.display(),
                    stats.total_parsed,
                    stats.active_danmaku,
                    stats.blocked_danmaku,
                    stats.msgbox_rendered
                ));
                ctx.log_sink.try_send(info_entry.clone());
                logs.push(info_entry);
            }

            produced.push(ass_path.clone());
            converted_xml.push(xml_path.clone());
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn manifest(danmu: &[&str]) -> PipelineInputManifest {
        use srec_core::domain::processor::{ManifestScope, ManifestSegment};
        PipelineInputManifest::new(
            "session",
            "streamer",
            ManifestScope::Segment { index: 0 },
            vec![ManifestSegment {
                segment_index: 0,
                video: vec!["/rec/a.mp4".to_string()],
                danmu: danmu.iter().map(|path| path.to_string()).collect(),
            }],
        )
    }

    fn strings(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    #[test]
    fn session_pairing_selects_recorded_danmu_by_spelling_then_stem() {
        let inputs = strings(&["/rec/a.mp4", "/rec/a.xml", "/rec/b.xml", "/rec/c.ass"]);
        assert_eq!(
            DanmakuFactoryProcessor::select_danmu_xml_inputs(
                &inputs,
                Some(&manifest(&["/rec/a.xml"])),
                true
            ),
            vec!["/rec/a.xml"]
        );

        // An upstream step moved the recording: the stem still resolves it.
        let relocated = strings(&["/archive/a.mp4", "/archive/A.xml", "/archive/b.xml"]);
        assert_eq!(
            DanmakuFactoryProcessor::select_danmu_xml_inputs(
                &relocated,
                Some(&manifest(&["/rec/a.xml", "/rec/a.xml"])),
                true
            ),
            vec!["/archive/A.xml"]
        );

        // Nothing recorded is present, no pairing, or pairing disabled: every `.xml` input.
        for (manifest, prefer) in [
            (Some(manifest(&["/rec/zzz.xml"])), true),
            (None, true),
            (Some(manifest(&["/rec/a.xml"])), false),
        ] {
            assert_eq!(
                DanmakuFactoryProcessor::select_danmu_xml_inputs(
                    &inputs,
                    manifest.as_ref(),
                    prefer
                ),
                vec!["/rec/a.xml", "/rec/b.xml"]
            );
        }
    }

    /// A stand-in DanmakuFactory that writes its `-o` argument; an input named
    /// `fail*` writes and then exits non-zero, one named `nothing*` exits zero
    /// without writing anything.
    fn fake_danmaku_factory(dir: &Path) -> String {
        #[cfg(windows)]
        let (name, script) = (
            "DanmakuFactory.cmd",
            concat!(
                "@echo off\r\nsetlocal\r\n:args\r\nif \"%~1\"==\"\" goto run\r\n",
                "if \"%~1\"==\"-o\" set \"output=%~2\"\r\n",
                "if \"%~1\"==\"-i\" set \"input=%~2\"\r\n",
                "shift\r\ngoto args\r\n:run\r\n",
                "if not \"%input:nothing=%\"==\"%input%\" exit /b 0\r\n",
                "echo [Script Info]> \"%output%\"\r\n",
                "if not \"%input:fail=%\"==\"%input%\" exit /b 3\r\nexit /b 0\r\n",
            ),
        );
        #[cfg(not(windows))]
        let (name, script) = (
            "DanmakuFactory.sh",
            concat!(
                "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n",
                "    -o) output=\"$2\"; shift;;\n",
                "    -i) input=\"$2\"; shift;;\n",
                "  esac\n  shift\ndone\n",
                "case \"$input\" in *nothing*) exit 0;; esac\n",
                "printf '[Script Info]' > \"$output\"\n",
                "case \"$input\" in *fail*) exit 3;; esac\nexit 0\n",
            ),
        );
        let path = dir.join(name);
        std::fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        path.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn staged_subtitles_are_published_together_or_not_at_all() {
        let temp = TempDir::new().unwrap();
        let binary = fake_danmaku_factory(temp.path());
        let good = temp.path().join("good.xml");
        let fail = temp.path().join("fail.xml");
        tokio::fs::write(&good, "<i></i>").await.unwrap();
        tokio::fs::write(&fail, "<i></i>").await.unwrap();
        let processor = DanmakuFactoryProcessor::new();
        let ctx = ProcessorContext::noop("test");

        let failing = ProcessorInput {
            inputs: strings(&[&good.to_string_lossy(), &fail.to_string_lossy()]),
            config: Some(serde_json::json!({ "binary_path": binary }).to_string()),
            ..Default::default()
        };
        let error = processor.process(&failing, &ctx).await.unwrap_err();
        assert!(error.to_string().contains("exit code"), "{error}");
        assert!(!good.with_extension("ass").exists());
        assert!(!fail.with_extension("ass").exists());

        let succeeding = ProcessorInput {
            inputs: strings(&[&good.to_string_lossy()]),
            config: Some(serde_json::json!({ "binary_path": binary }).to_string()),
            ..Default::default()
        };
        let output = processor.process(&succeeding, &ctx).await.unwrap();
        let ass = good.with_extension("ass");
        // The Windows stand-in writes through `echo`, which appends CRLF.
        assert_eq!(
            tokio::fs::read_to_string(&ass).await.unwrap().trim_end(),
            "[Script Info]"
        );
        assert_eq!(output.items_produced, vec![ass.to_string_lossy()]);
        assert_eq!(
            output.outputs,
            vec![
                good.to_string_lossy().into_owned(),
                ass.to_string_lossy().into_owned()
            ]
        );
        let leftovers: Vec<_> = std::fs::read_dir(temp.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    /// With output verification off, an XML whose conversion wrote nothing is
    /// reported as skipped and passed through; only converted XMLs are deleted.
    #[tokio::test]
    async fn source_xml_is_deleted_only_when_its_subtitle_was_published() {
        let temp = TempDir::new().unwrap();
        let binary = fake_danmaku_factory(temp.path());
        let good = temp.path().join("good.xml");
        let nothing = temp.path().join("nothing.xml");
        tokio::fs::write(&good, "<i></i>").await.unwrap();
        tokio::fs::write(&nothing, "<i></i>").await.unwrap();
        let input = ProcessorInput {
            inputs: strings(&[&good.to_string_lossy(), &nothing.to_string_lossy()]),
            config: Some(
                serde_json::json!({
                    "binary_path": binary,
                    "verify_output_exists": false,
                    "delete_source_xml_on_success": true,
                })
                .to_string(),
            ),
            ..Default::default()
        };

        let output = DanmakuFactoryProcessor::new()
            .process(&input, &ProcessorContext::noop("test"))
            .await
            .unwrap();
        let ass = good.with_extension("ass");
        assert!(!good.exists(), "a converted XML is deleted");
        assert!(nothing.exists(), "an XML that produced nothing is kept");
        assert!(!nothing.with_extension("ass").exists());
        assert_eq!(output.succeeded_inputs, vec![good.to_string_lossy()]);
        assert_eq!(
            output.skipped_inputs,
            vec![SkippedInput::new(
                nothing.to_string_lossy(),
                SkipReason::NoOutputProduced,
                true
            )]
        );
        assert_eq!(
            output.outputs,
            vec![
                nothing.to_string_lossy().into_owned(),
                ass.to_string_lossy().into_owned()
            ]
        );
    }

    #[test]
    fn tool_command_is_none_by_default_and_some_when_binary_path_or_env_is_set() {
        let processor = DanmakuFactoryProcessor::new();

        assert_eq!(
            processor.tool_command_with_env(Tool::DanmakuFactory, None, None),
            None
        );
        assert_eq!(
            processor.tool_command_with_env(
                Tool::DanmakuFactory,
                Some(r#"{"binary_path": "   "}"#),
                Some("   ")
            ),
            None
        );
        assert_eq!(
            processor.tool_command_with_env(
                Tool::DanmakuFactory,
                None,
                Some(" /usr/local/bin/DanmakuFactory ")
            ),
            Some("/usr/local/bin/DanmakuFactory".to_string())
        );
        assert_eq!(
            processor.tool_command_with_env(
                Tool::DanmakuFactory,
                Some(r#"{"binary_path": " /opt/bin/DanmakuFactory "}"#),
                Some("/usr/local/bin/DanmakuFactory")
            ),
            Some("/opt/bin/DanmakuFactory".to_string())
        );
        assert_eq!(
            processor.tool_command_with_env(
                Tool::Ffmpeg,
                Some(r#"{"binary_path": "/opt/bin/DanmakuFactory"}"#),
                Some("/usr/local/bin/DanmakuFactory")
            ),
            None
        );
    }

    #[tokio::test]
    async fn native_in_process_conversion_applies_extra_args_and_handles_empty_xml() {
        let temp = TempDir::new().unwrap();
        let xml = temp.path().join("chat.xml");
        let empty = temp.path().join("quiet.xml");
        tokio::fs::write(
            &xml,
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><i>",
                "<d p=\"1.5,1,25,16777215,1700000000,0,12345,0\" user=\"Alice\">hello world</d>",
                "</i>"
            ),
        )
        .await
        .unwrap();
        tokio::fs::write(&empty, "<?xml version=\"1.0\" encoding=\"UTF-8\"?><i></i>")
            .await
            .unwrap();

        let processor = DanmakuFactoryProcessor::new();
        let ctx = ProcessorContext::noop("native-test");

        // 1. Native conversion with structured visual settings + extra_args override precedence.
        let input = ProcessorInput {
            inputs: strings(&[&xml.to_string_lossy()]),
            config: Some(
                serde_json::json!({
                    "width": 1280,
                    "height": 720,
                    "font_name": "SimHei",
                    "font_size": 36,
                    "bold": true,
                    "opacity": 204,
                    "outline": 1.0,
                    "shadow": 0.0,
                    "display_area": 0.75,
                    "density": -1,
                    "block_modes": ["REPEAT"],
                    "show_msgbox": false,
                    "width_mode": "proportional",
                    "scroll_speed": "constant",
                    "extra_args": [
                        "--fontsize", "48",
                        "-N", "CustomFont",
                        "--giftmergetolerance", "5"
                    ]
                })
                .to_string(),
            ),
            ..Default::default()
        };
        let output = processor
            .process_with_env(&input, &ctx, None)
            .await
            .unwrap();
        let ass = xml.with_extension("ass");
        assert!(ass.exists(), "native conversion should publish ASS file");
        let content = tokio::fs::read_to_string(&ass).await.unwrap();
        assert!(content.contains("[Script Info]"), "{content}");
        assert!(content.contains("PlayResX: 1280"), "{content}");
        assert!(content.contains("PlayResY: 720"), "{content}");
        // `extra_args` overrides structured `font_name`/`font_size`, while structured `bold`, `opacity`, and `outline` apply.
        assert!(
            content.contains(
                "Style: R2L,CustomFont,48,&H33FFFFFF,&H00FFFFFF,&H00000000,&H00000000,1,"
            ),
            "{content}"
        );
        assert!(content.contains("hello\\hworld"), "{content}");
        assert_eq!(output.items_produced, vec![ass.to_string_lossy()]);
        assert!(
            output
                .logs
                .iter()
                .any(|entry| entry.message.contains("giftmergetolerance")),
            "deprecated flag warning should be recorded in job logs"
        );
        assert!(
            !output
                .logs
                .iter()
                .any(|entry| entry.message.contains("External DanmakuFactory CLI")),
            "native conversion should not emit external CLI deprecation warning"
        );

        // 2. Empty XML with default verify_output_exists=true writes valid header-only ASS.
        let empty_keep = ProcessorInput {
            inputs: strings(&[&empty.to_string_lossy()]),
            ..Default::default()
        };
        let keep_out = processor
            .process_with_env(&empty_keep, &ctx, None)
            .await
            .unwrap();
        let empty_ass = empty.with_extension("ass");
        assert!(empty_ass.exists());
        let empty_content = tokio::fs::read_to_string(&empty_ass).await.unwrap();
        assert!(empty_content.contains("[Events]"), "{empty_content}");
        assert_eq!(keep_out.items_produced, vec![empty_ass.to_string_lossy()]);
        tokio::fs::remove_file(&empty_ass).await.unwrap();

        // 3. Empty XML with verify_output_exists=false skips publishing.
        let empty_skip = ProcessorInput {
            inputs: strings(&[&empty.to_string_lossy()]),
            config: Some(serde_json::json!({ "verify_output_exists": false }).to_string()),
            ..Default::default()
        };
        let skip_out = processor
            .process_with_env(&empty_skip, &ctx, None)
            .await
            .unwrap();
        assert!(!empty_ass.exists());
        assert!(skip_out.items_produced.is_empty());
        assert_eq!(
            skip_out.skipped_inputs,
            vec![SkippedInput::new(
                empty.to_string_lossy(),
                SkipReason::NoOutputProduced,
                true
            )]
        );
    }

    #[tokio::test]
    async fn external_binary_emits_single_deprecation_warning_to_logs_and_sink() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;

        use srec_core::domain::processor::{LogLevel, ProgressReporter};
        use tokio_util::sync::CancellationToken;

        use super::super::traits::JobLogSink;

        let temp = TempDir::new().unwrap();
        let binary = fake_danmaku_factory(temp.path());
        let first = temp.path().join("first.xml");
        let second = temp.path().join("second.xml");
        tokio::fs::write(&first, "<i></i>").await.unwrap();
        tokio::fs::write(&second, "<i></i>").await.unwrap();

        let processor = DanmakuFactoryProcessor::new();
        let cases = [
            (
                "config",
                Some(serde_json::json!({ "binary_path": binary }).to_string()),
                None,
                "binary_path",
                "DANMAKU_FACTORY_PATH",
            ),
            (
                "env",
                None,
                Some(binary.as_str()),
                "DANMAKU_FACTORY_PATH",
                "binary_path",
            ),
            (
                "config_overrides_env",
                Some(serde_json::json!({ "binary_path": binary }).to_string()),
                Some("/ignored/env/DanmakuFactory"),
                "binary_path",
                "DANMAKU_FACTORY_PATH",
            ),
        ];

        for (label, config, env_binary, expected_source, unexpected_source) in cases {
            let (log_tx, mut log_rx) = tokio::sync::mpsc::channel(32);
            let ctx = ProcessorContext::new(
                format!("deprecation-{label}"),
                ProgressReporter::noop(format!("deprecation-{label}")),
                JobLogSink::new(log_tx, Arc::new(AtomicUsize::new(0))),
                CancellationToken::new(),
            );
            let input = ProcessorInput {
                inputs: strings(&[&first.to_string_lossy(), &second.to_string_lossy()]),
                config,
                ..Default::default()
            };

            let output = processor
                .process_with_env(&input, &ctx, env_binary)
                .await
                .unwrap();

            let mut sink_logs = Vec::new();
            while let Ok(entry) = log_rx.try_recv() {
                sink_logs.push(entry);
            }

            for (channel_name, entries) in [("output.logs", &output.logs), ("log_sink", &sink_logs)]
            {
                let warnings: Vec<_> = entries
                    .iter()
                    .filter(|entry| {
                        entry.level == LogLevel::Warn
                            && entry.message.contains("External DanmakuFactory CLI")
                            && entry.message.contains("deprecated")
                    })
                    .collect();
                assert_eq!(
                    warnings.len(),
                    1,
                    "{label}/{channel_name} should record exactly one deprecation warning per job: {entries:?}"
                );
                assert!(
                    warnings[0].message.contains(expected_source),
                    "{label}/{channel_name} should identify {expected_source}: {}",
                    warnings[0].message
                );
                assert!(
                    !warnings[0].message.contains(unexpected_source),
                    "{label}/{channel_name} should not name {unexpected_source}: {}",
                    warnings[0].message
                );
            }
        }
    }
}
