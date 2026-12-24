//! Merged configuration.

use crate::downloader::StreamSelectionConfig;
use crate::proxies::ResolvedRoute;
use platforms_parser::extractor::factory::ExtractorSelection;
use platforms_parser::extractor::platform_configs::merge_platform_extras;
use srec_core::domain::{DanmuStatisticsConfig, RetryPolicy};
use srec_sqlite::models::job::DagPipelineDefinition;
use tracing::{debug, warn};

/// Minimum allowed `streamer_check_delay_ms` or `offline_check_delay_ms` override
/// on platform, template, and streamer layers (1 second).
pub const MIN_OVERRIDE_CHECK_DELAY_MS: u64 = 1_000;

/// Minimum effective `streamer_check_delay_ms` when resolved from the global layer.
pub const MIN_GLOBAL_CHECK_DELAY_MS: u64 = 100;

/// Maximum allowed `streamer_check_delay_ms` or `offline_check_delay_ms` across
/// all layers (30 days), keeping monotonic timer arithmetic well within host
/// `Instant` bounds even with jitter and expiry multipliers.
pub const MAX_CHECK_DELAY_MS: u64 = 30 * 24 * 60 * 60 * 1_000;

/// Minimum allowed `offline_check_count` across all layers.
pub const MIN_OFFLINE_CHECK_COUNT: u32 = 1;

/// Fully resolved configuration for a streamer.
///
/// This represents the result of merging the 4-layer configuration hierarchy:
/// Global → Platform → Template → Streamer
#[derive(Debug, Clone)]
pub struct MergedConfig {
    // Output settings
    pub output_folder: String,
    pub output_filename_template: String,
    pub output_file_format: String,

    // Size and duration limits
    pub min_segment_size_bytes: i64,
    pub max_download_duration_secs: i64,
    pub max_part_size_bytes: i64,

    // Danmu settings
    pub record_danmu: bool,
    /// How this streamer's danmu statistics are aggregated.
    pub danmu_statistics: DanmuStatisticsConfig,

    // Network settings
    /// The route the streamer's requests take: its own, else its template's,
    /// platform's or the global route. An account with its own route
    /// replaces it for requests made with that account.
    pub proxy_route: ResolvedRoute,
    pub credential_policy: Option<crate::credentials::ResolvedCredentialPolicy>,

    // Engine settings
    pub download_engine: String,
    /// Which extractor resolves the stream URL. Independent of `download_engine`, which only
    /// decides how the resolved URL is pulled.
    pub extractor: ExtractorSelection,
    pub download_retry_policy: RetryPolicy,

    // Stream selection settings
    pub stream_selection: StreamSelectionConfig,

    // Engine overrides from template
    pub engines_override: Option<serde_json::Value>,

    // Pipeline configuration
    pub pipeline: Option<DagPipelineDefinition>,
    pub session_complete_pipeline: Option<DagPipelineDefinition>,
    /// Optional pipeline that triggers once both video+danmu for a segment are available.
    pub paired_segment_pipeline: Option<DagPipelineDefinition>,
    // Platform-specific extractor options (merged from all layers)
    pub platform_extras: Option<serde_json::Value>,
    /// Whether to automatically generate thumbnails for new sessions
    pub auto_thumbnail: bool,

    // Monitoring and offline-confirmation cadence (used by `StreamerFsm` and
    // batch precheck). Always populated — global is the authoritative base;
    // platform/template/streamer can override.
    pub streamer_check_delay_ms: u64,
    pub offline_check_count: u32,
    pub offline_check_delay_ms: u64,
}

impl MergedConfig {
    /// Create a builder for MergedConfig.
    pub fn builder() -> MergedConfigBuilder {
        MergedConfigBuilder::default()
    }
}

/// Builder for MergedConfig.
#[derive(Debug, Default)]
pub struct MergedConfigBuilder {
    output_folder: Option<String>,
    output_filename_template: Option<String>,
    output_file_format: Option<String>,
    min_segment_size_bytes: Option<i64>,
    max_download_duration_secs: Option<i64>,
    max_part_size_bytes: Option<i64>,
    record_danmu: Option<bool>,
    danmu_statistics: Option<DanmuStatisticsConfig>,
    download_engine: Option<String>,
    extractor: Option<ExtractorSelection>,
    download_retry_policy: Option<RetryPolicy>,
    stream_selection: Option<StreamSelectionConfig>,
    engines_override: Option<serde_json::Value>,
    pipeline: Option<DagPipelineDefinition>,
    session_complete_pipeline: Option<DagPipelineDefinition>,
    paired_segment_pipeline: Option<DagPipelineDefinition>,
    platform_extras: Option<serde_json::Value>,
    auto_thumbnail: Option<bool>,
    streamer_check_delay_ms: Option<u64>,
    offline_check_count: Option<u32>,
    offline_check_delay_ms: Option<u64>,
}

/// Fully parsed global configuration layer.
pub struct GlobalConfigLayer {
    pub output_folder: String,
    pub output_filename_template: String,
    pub output_file_format: String,
    pub min_segment_size_bytes: i64,
    pub max_download_duration_secs: i64,
    pub max_part_size_bytes: i64,
    pub record_danmu: bool,
    pub danmu_statistics: Option<DanmuStatisticsConfig>,
    pub download_engine: String,
    pub extractor: Option<ExtractorSelection>,
    pub pipeline: Option<DagPipelineDefinition>,
    pub session_complete_pipeline: Option<DagPipelineDefinition>,
    pub paired_segment_pipeline: Option<DagPipelineDefinition>,
    pub auto_thumbnail: bool,
    pub streamer_check_delay_ms: u64,
    pub offline_check_count: u32,
    pub offline_check_delay_ms: u64,
}

/// Fully parsed platform configuration overrides.
#[derive(Default)]
pub struct PlatformConfigLayer {
    pub streamer_check_delay_ms: Option<i64>,
    pub record_danmu: Option<bool>,
    pub danmu_statistics: Option<DanmuStatisticsConfig>,
    pub platform_specific_config: Option<serde_json::Value>,
    pub output_folder: Option<String>,
    pub output_filename_template: Option<String>,
    pub download_engine: Option<String>,
    pub extractor: Option<ExtractorSelection>,
    pub stream_selection: Option<StreamSelectionConfig>,
    pub output_file_format: Option<String>,
    pub min_segment_size_bytes: Option<i64>,
    pub max_download_duration_secs: Option<i64>,
    pub max_part_size_bytes: Option<i64>,
    pub download_retry_policy: Option<RetryPolicy>,
    pub pipeline: Option<DagPipelineDefinition>,
    pub session_complete_pipeline: Option<DagPipelineDefinition>,
    pub paired_segment_pipeline: Option<DagPipelineDefinition>,
    pub offline_check_count: Option<i32>,
    pub offline_check_delay_ms: Option<i64>,
}

/// Fully parsed template configuration overrides.
#[derive(Default)]
pub struct TemplateConfigLayer {
    pub output_folder: Option<String>,
    pub output_filename_template: Option<String>,
    pub output_file_format: Option<String>,
    pub min_segment_size_bytes: Option<i64>,
    pub max_download_duration_secs: Option<i64>,
    pub max_part_size_bytes: Option<i64>,
    pub record_danmu: Option<bool>,
    pub danmu_statistics: Option<DanmuStatisticsConfig>,
    pub download_engine: Option<String>,
    pub extractor: Option<ExtractorSelection>,
    pub download_retry_policy: Option<RetryPolicy>,
    pub stream_selection: Option<StreamSelectionConfig>,
    pub engines_override: Option<serde_json::Value>,
    pub pipeline: Option<DagPipelineDefinition>,
    pub session_complete_pipeline: Option<DagPipelineDefinition>,
    pub paired_segment_pipeline: Option<DagPipelineDefinition>,
    pub platform_extras: Option<serde_json::Value>,
    pub streamer_check_delay_ms: Option<i64>,
    pub offline_check_count: Option<i32>,
    pub offline_check_delay_ms: Option<i64>,
}

impl MergedConfigBuilder {
    /// Apply global config as the base layer.
    pub fn with_global(mut self, layer: GlobalConfigLayer) -> Self {
        let GlobalConfigLayer {
            output_folder,
            output_filename_template,
            output_file_format,
            min_segment_size_bytes,
            max_download_duration_secs,
            max_part_size_bytes,
            record_danmu,
            danmu_statistics,
            download_engine,
            extractor,
            pipeline,
            session_complete_pipeline,
            paired_segment_pipeline,
            auto_thumbnail,
            streamer_check_delay_ms,
            offline_check_count,
            offline_check_delay_ms,
        } = layer;
        debug!(
            "[Layer 1: Global] Setting base config: output_folder={}, output_format={}, engine={}, record_danmu={}, pipeline_steps={}",
            output_folder,
            output_file_format,
            download_engine,
            record_danmu,
            pipeline.as_ref().map(|p| p.steps.len()).unwrap_or(0)
        );
        self.output_folder = Some(output_folder);
        self.output_filename_template = Some(output_filename_template);
        self.output_file_format = Some(output_file_format);
        self.min_segment_size_bytes = Some(min_segment_size_bytes);
        self.max_download_duration_secs = Some(max_download_duration_secs);
        self.max_part_size_bytes = Some(max_part_size_bytes);
        self.record_danmu = Some(record_danmu);
        // Absent at the global layer means "no explicit base", which `build`
        // resolves to `DanmuStatisticsConfig::default()`.
        self.danmu_statistics = danmu_statistics;
        self.download_engine = Some(download_engine);
        // NULL at the global layer means "no preference", leaving the default `Auto`.
        if let Some(v) = extractor {
            self.extractor = Some(v);
        }
        self.download_retry_policy = Some(RetryPolicy::default());
        self.pipeline = pipeline;
        self.session_complete_pipeline = session_complete_pipeline;
        self.paired_segment_pipeline = paired_segment_pipeline;
        self.auto_thumbnail = Some(auto_thumbnail);
        self.streamer_check_delay_ms = Some(streamer_check_delay_ms);
        self.offline_check_count = Some(offline_check_count);
        self.offline_check_delay_ms = Some(offline_check_delay_ms);
        self
    }

    /// Apply platform config layer.
    pub fn with_platform(mut self, layer: PlatformConfigLayer) -> Self {
        let PlatformConfigLayer {
            streamer_check_delay_ms,
            record_danmu,
            danmu_statistics,
            platform_specific_config,
            output_folder,
            output_filename_template,
            download_engine,
            extractor,
            stream_selection,
            output_file_format,
            min_segment_size_bytes,
            max_download_duration_secs,
            max_part_size_bytes,
            download_retry_policy,
            pipeline,
            session_complete_pipeline,
            paired_segment_pipeline,
            offline_check_count,
            offline_check_delay_ms,
        } = layer;
        debug!(
            "[Layer 2: Platform] Applying overrides: output_folder={:?}, engine={:?}, record_danmu={:?}, stream_selection={}, pipeline_steps={}",
            output_folder,
            download_engine,
            record_danmu,
            stream_selection.is_some(),
            pipeline.as_ref().map(|p| p.steps.len()).unwrap_or(0)
        );
        if let Some(danmu) = record_danmu {
            self.record_danmu = Some(danmu);
        }
        // Whole-object replacement, like the pipeline definitions: a layer either
        // states the statistics settings or inherits them entirely.
        if let Some(statistics) = danmu_statistics {
            self.danmu_statistics = Some(statistics);
        }

        if let Some(pipe) = pipeline {
            self.pipeline = Some(pipe);
        }
        if let Some(pipe) = session_complete_pipeline {
            self.session_complete_pipeline = Some(pipe);
        }
        if let Some(pipe) = paired_segment_pipeline {
            self.paired_segment_pipeline = Some(pipe);
        }

        // Apply platform-specific config overrides
        if let Some(config) = platform_specific_config {
            self.platform_extras = merge_platform_extras(self.platform_extras.take(), Some(config));
        }

        // Apply explicit overrides
        if let Some(v) = output_folder {
            self.output_folder = Some(v);
        }
        if let Some(v) = output_filename_template {
            self.output_filename_template = Some(v);
        }
        if let Some(v) = download_engine {
            self.download_engine = Some(v);
        }
        if let Some(v) = extractor {
            self.extractor = Some(v);
        }
        if let Some(v) = stream_selection {
            if let Some(existing) = &self.stream_selection {
                self.stream_selection = Some(existing.merge(&v));
            } else {
                self.stream_selection = Some(v);
            }
        }
        if let Some(v) = output_file_format {
            self.output_file_format = Some(v);
        }
        if let Some(v) = min_segment_size_bytes {
            self.min_segment_size_bytes = Some(v);
        }
        if let Some(v) = max_download_duration_secs {
            self.max_download_duration_secs = Some(v);
        }
        if let Some(v) = max_part_size_bytes {
            self.max_part_size_bytes = Some(v);
        }
        if let Some(v) = download_retry_policy {
            self.download_retry_policy = Some(v);
        }
        self.apply_monitoring_overrides(
            streamer_check_delay_ms,
            offline_check_count,
            offline_check_delay_ms,
        );

        self
    }

    /// Apply template config layer.
    pub fn with_template(mut self, layer: TemplateConfigLayer) -> Self {
        let TemplateConfigLayer {
            output_folder,
            output_filename_template,
            output_file_format,
            min_segment_size_bytes,
            max_download_duration_secs,
            max_part_size_bytes,
            record_danmu,
            danmu_statistics,
            download_engine,
            extractor,
            download_retry_policy,
            stream_selection,
            engines_override,
            pipeline,
            session_complete_pipeline,
            paired_segment_pipeline,
            platform_extras,
            streamer_check_delay_ms,
            offline_check_count,
            offline_check_delay_ms,
        } = layer;
        debug!(
            "[Layer 3: Template] Applying overrides: output_folder={:?}, engine={:?}, record_danmu={:?}, stream_selection={}, engines_override={}, pipeline_steps={}, platform_extras={}",
            output_folder,
            download_engine,
            record_danmu,
            stream_selection.is_some(),
            engines_override.is_some(),
            pipeline.as_ref().map(|p| p.steps.len()).unwrap_or(0),
            platform_extras.is_some()
        );
        if let Some(v) = output_folder {
            self.output_folder = Some(v);
        }
        if let Some(v) = output_filename_template {
            self.output_filename_template = Some(v);
        }
        if let Some(v) = output_file_format {
            self.output_file_format = Some(v);
        }
        if let Some(v) = min_segment_size_bytes {
            self.min_segment_size_bytes = Some(v);
        }
        if let Some(v) = max_download_duration_secs {
            self.max_download_duration_secs = Some(v);
        }
        if let Some(v) = max_part_size_bytes {
            self.max_part_size_bytes = Some(v);
        }
        if let Some(v) = record_danmu {
            self.record_danmu = Some(v);
        }
        if let Some(statistics) = danmu_statistics {
            self.danmu_statistics = Some(statistics);
        }
        if let Some(v) = download_engine {
            self.download_engine = Some(v);
        }
        if let Some(v) = extractor {
            self.extractor = Some(v);
        }
        if let Some(v) = download_retry_policy {
            self.download_retry_policy = Some(v);
        }
        if let Some(v) = stream_selection {
            // Merge stream selection config
            if let Some(existing) = &self.stream_selection {
                self.stream_selection = Some(existing.merge(&v));
            } else {
                self.stream_selection = Some(v);
            }
        }
        if let Some(v) = engines_override {
            self.engines_override = Some(v);
        }
        if let Some(pipe) = pipeline {
            self.pipeline = Some(pipe);
        }
        if let Some(pipe) = session_complete_pipeline {
            self.session_complete_pipeline = Some(pipe);
        }
        if let Some(pipe) = paired_segment_pipeline {
            self.paired_segment_pipeline = Some(pipe);
        }
        // Merge platform extras from template layer
        if let Some(extras) = platform_extras {
            self.platform_extras = merge_platform_extras(self.platform_extras.take(), Some(extras));
        }
        self.apply_monitoring_overrides(
            streamer_check_delay_ms,
            offline_check_count,
            offline_check_delay_ms,
        );
        self
    }

    fn apply_monitoring_overrides(
        &mut self,
        streamer_check_delay_ms: Option<i64>,
        offline_check_count: Option<i32>,
        offline_check_delay_ms: Option<i64>,
    ) {
        if let Some(v) = streamer_check_delay_ms {
            self.streamer_check_delay_ms =
                Some((v.max(MIN_OVERRIDE_CHECK_DELAY_MS as i64) as u64).min(MAX_CHECK_DELAY_MS));
        }
        if let Some(v) = offline_check_count {
            self.offline_check_count = Some(v.max(MIN_OFFLINE_CHECK_COUNT as i32) as u32);
        }
        if let Some(v) = offline_check_delay_ms {
            self.offline_check_delay_ms =
                Some((v.max(MIN_OVERRIDE_CHECK_DELAY_MS as i64) as u64).min(MAX_CHECK_DELAY_MS));
        }
    }

    /// Apply streamer-specific config layer.
    pub fn with_streamer(mut self, streamer_config: Option<&serde_json::Value>) -> Self {
        debug!(
            "[Layer 4: Streamer] Applying overrides: streamer_config={}",
            streamer_config.is_some()
        );

        // Parse streamer-specific config JSON
        if let Some(config) = streamer_config {
            // Only the key set is logged: values are user-supplied and may be sensitive.
            debug!(
                keys = ?config.as_object().map(|fields| fields.keys().collect::<Vec<_>>()),
                "Applying streamer-specific config overrides"
            );
            if let Some(v) = config.get("output_folder").and_then(|v| v.as_str()) {
                self.output_folder = Some(v.to_string());
            }
            if let Some(v) = config
                .get("output_filename_template")
                .and_then(|v| v.as_str())
            {
                self.output_filename_template = Some(v.to_string());
            }
            if let Some(v) = config.get("extractor").and_then(|v| v.as_str()) {
                match v.parse::<ExtractorSelection>() {
                    Ok(selection) => {
                        self.extractor = Some(selection);
                    }
                    // An unrecognized name inherits rather than failing the whole resolution.
                    Err(e) => warn!("Ignoring streamer config override: {}", e),
                }
            }

            if let Some(v) = config.get("download_engine").and_then(|v| v.as_str()) {
                self.download_engine = Some(v.to_string());
            }
            if let Some(v) = config.get("record_danmu").and_then(|v| v.as_bool()) {
                self.record_danmu = Some(v);
            }
            // A malformed value means "inherit", matching how every other nested
            // key behaves here: a bad streamer blob must not fail a recording.
            if let Some(value) = config.get("danmu_statistics")
                && let Ok(statistics) =
                    serde_json::from_value::<DanmuStatisticsConfig>(value.clone())
            {
                self.danmu_statistics = Some(statistics);
            }
            if let Some(v) = whole_number(config, "max_part_size_bytes") {
                self.max_part_size_bytes = Some(v);
            }
            if let Some(v) = whole_number(config, "max_download_duration_secs") {
                self.max_download_duration_secs = Some(v);
            }
            if let Some(v) = config.get("output_file_format").and_then(|v| v.as_str()) {
                self.output_file_format = Some(v.to_string());
            }
            if let Some(v) = whole_number(config, "min_segment_size_bytes") {
                self.min_segment_size_bytes = Some(v);
            }

            // Parse stream selection config from streamer-specific config
            if let Some(stream_sel) = config.get("stream_selection_config")
                && let Ok(v) = serde_json::from_value::<StreamSelectionConfig>(stream_sel.clone())
            {
                if let Some(existing) = &self.stream_selection {
                    self.stream_selection = Some(existing.merge(&v));
                } else {
                    self.stream_selection = Some(v);
                }
            }

            // Parse pipeline config from streamer-specific config (Flexible: Enum untagged)
            if let Some(pipeline_val) = config.get(super::PIPELINE_FIELD)
                && let Ok(v) = serde_json::from_value::<DagPipelineDefinition>(pipeline_val.clone())
            {
                self.pipeline = Some(v);
            }

            if let Some(pipeline_val) = config.get(super::SESSION_COMPLETE_PIPELINE_FIELD)
                && let Ok(v) = serde_json::from_value::<DagPipelineDefinition>(pipeline_val.clone())
            {
                self.session_complete_pipeline = Some(v);
            }

            if let Some(pipeline_val) = config.get(super::PAIRED_SEGMENT_PIPELINE_FIELD)
                && let Ok(v) = serde_json::from_value::<DagPipelineDefinition>(pipeline_val.clone())
            {
                self.paired_segment_pipeline = Some(v);
            }

            if let Some(v) = config.get("download_retry_policy")
                && let Ok(v) = serde_json::from_value::<RetryPolicy>(v.clone())
            {
                self.download_retry_policy = Some(v);
            }

            // Merge platform extras from streamer layer. `ConfigResolver` removes
            // account fields from the merged extras before they reach extractors.
            if let Some(extras) = config.get("platform_extras").cloned() {
                self.platform_extras =
                    merge_platform_extras(self.platform_extras.take(), Some(extras));
            }

            if let Some(v) =
                whole_number(config, "streamer_check_delay_ms").and_then(|v| u64::try_from(v).ok())
            {
                self.streamer_check_delay_ms =
                    Some(v.clamp(MIN_OVERRIDE_CHECK_DELAY_MS, MAX_CHECK_DELAY_MS));
            }
            if let Some(v) =
                whole_number(config, "offline_check_count").and_then(|v| u32::try_from(v).ok())
            {
                self.offline_check_count = Some(v.max(MIN_OFFLINE_CHECK_COUNT));
            }
            if let Some(v) =
                whole_number(config, "offline_check_delay_ms").and_then(|v| u64::try_from(v).ok())
            {
                self.offline_check_delay_ms =
                    Some(v.clamp(MIN_OVERRIDE_CHECK_DELAY_MS, MAX_CHECK_DELAY_MS));
            }
        }
        self
    }

    /// Override the per-segment pipeline (used by template platform overrides).
    pub fn override_pipeline(mut self, pipeline: DagPipelineDefinition) -> Self {
        debug!("Template platform override: pipeline");
        self.pipeline = Some(pipeline);
        self
    }

    /// Override the session-complete pipeline (used by template platform overrides).
    pub fn override_session_complete_pipeline(mut self, pipeline: DagPipelineDefinition) -> Self {
        debug!("Template platform override: session_complete_pipeline");
        self.session_complete_pipeline = Some(pipeline);
        self
    }

    /// Override the paired-segment pipeline (used by template platform overrides).
    pub fn override_paired_segment_pipeline(mut self, pipeline: DagPipelineDefinition) -> Self {
        debug!("Template platform override: paired_segment_pipeline");
        self.paired_segment_pipeline = Some(pipeline);
        self
    }

    /// Build the final MergedConfig.
    pub fn build(self) -> MergedConfig {
        let output_folder = self
            .output_folder
            .unwrap_or_else(|| "/app/output".to_string());
        let output_filename_template = self
            .output_filename_template
            .unwrap_or_else(|| "{streamer}-%Y%m%d-%H%M%S-{title}".to_string());
        let output_file_format = self.output_file_format.unwrap_or_else(|| "flv".to_string());
        let download_engine = self
            .download_engine
            .unwrap_or_else(|| "default-mesio".to_string());
        // No layer expressed a preference: dispatch on the URL regex registry.
        let extractor = self.extractor.unwrap_or_default();
        let record_danmu = self.record_danmu.unwrap_or(false);
        // Clamped here rather than at each write boundary, so every path into the
        // config — API, import, streamer blob — lands on workable values.
        let danmu_statistics = self.danmu_statistics.unwrap_or_default().sanitized();
        let stream_selection = self.stream_selection.unwrap_or_default();
        let pipeline = self.pipeline;

        debug!(
            "[Config Merge Complete] Final config: output_folder={}, format={}, engine={}, record_danmu={}, stream_selection={:?}, pipeline_steps={}",
            output_folder,
            output_file_format,
            download_engine,
            record_danmu,
            stream_selection,
            pipeline.as_ref().map(|p| p.steps.len()).unwrap_or(0)
        );

        MergedConfig {
            output_folder,
            output_filename_template,
            output_file_format,
            min_segment_size_bytes: self.min_segment_size_bytes.unwrap_or(1048576),
            max_download_duration_secs: self.max_download_duration_secs.unwrap_or(0),
            max_part_size_bytes: self.max_part_size_bytes.unwrap_or(8589934592),
            record_danmu,
            danmu_statistics,
            proxy_route: ResolvedRoute::default(),
            credential_policy: None,
            download_engine,
            extractor,
            download_retry_policy: self.download_retry_policy.unwrap_or_default(),
            stream_selection,
            engines_override: self.engines_override,
            pipeline,
            session_complete_pipeline: self.session_complete_pipeline,
            paired_segment_pipeline: self.paired_segment_pipeline,
            platform_extras: self.platform_extras,
            auto_thumbnail: self.auto_thumbnail.unwrap_or(true),
            streamer_check_delay_ms: self
                .streamer_check_delay_ms
                .unwrap_or(crate::recorder::ports::DEFAULT_CHECK_INTERVAL_MS)
                .clamp(MIN_GLOBAL_CHECK_DELAY_MS, MAX_CHECK_DELAY_MS),
            offline_check_count: self
                .offline_check_count
                .unwrap_or(crate::streamer::metadata::DEFAULT_OFFLINE_CHECK_COUNT)
                .max(MIN_OFFLINE_CHECK_COUNT),
            offline_check_delay_ms: self
                .offline_check_delay_ms
                .unwrap_or(crate::streamer::metadata::DEFAULT_OFFLINE_CHECK_DELAY_MS)
                .clamp(MIN_OVERRIDE_CHECK_DELAY_MS, MAX_CHECK_DELAY_MS),
        }
    }
}

/// A whole number from a streamer's settings document.
///
/// The document is free-form JSON and can hold a size or duration with a
/// fraction, which counts as the nearest whole number. A positive value stays
/// above zero, because zero turns a limit off.
fn whole_number(config: &serde_json::Value, key: &str) -> Option<i64> {
    let value = config.get(key)?;
    value.as_i64().or_else(|| {
        let value = value.as_f64()?;
        let rounded = value.round() as i64;
        Some(if value > 0.0 { rounded.max(1) } else { rounded })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn global_layer(download_engine: &str) -> GlobalConfigLayer {
        GlobalConfigLayer {
            output_folder: "/app/output".to_string(),
            output_filename_template: "{streamer}".to_string(),
            output_file_format: "flv".to_string(),
            min_segment_size_bytes: 1_024,
            max_download_duration_secs: 0,
            max_part_size_bytes: 8_589_934_592,
            record_danmu: false,
            danmu_statistics: None,
            download_engine: download_engine.to_string(),
            extractor: None,
            pipeline: None,
            session_complete_pipeline: None,
            paired_segment_pipeline: None,
            auto_thumbnail: true,
            streamer_check_delay_ms: 60_000,
            offline_check_count: 3,
            offline_check_delay_ms: 20_000,
        }
    }

    /// Global → platform → template → streamer: a layer that states a value
    /// overrides the ones above it, a silent layer inherits, and a streamer value
    /// that does not parse inherits as well. Danmu statistics are replaced as a
    /// whole object, never merged field by field.
    #[test]
    fn layers_override_in_order_and_silent_or_malformed_layers_inherit() {
        let statistics = |top_talkers| DanmuStatisticsConfig {
            top_talkers,
            ..Default::default()
        };
        let build = |template_extractor, streamer: serde_json::Value| {
            MergedConfig::builder()
                .with_global(global_layer("mesio"))
                .with_platform(PlatformConfigLayer {
                    streamer_check_delay_ms: Some(45_000),
                    offline_check_count: Some(5),
                    offline_check_delay_ms: Some(25_000),
                    record_danmu: Some(true),
                    extractor: Some(ExtractorSelection::Streamlink),
                    danmu_statistics: Some(statistics(10)),
                    ..Default::default()
                })
                .with_template(TemplateConfigLayer {
                    streamer_check_delay_ms: Some(30_000),
                    offline_check_delay_ms: Some(30_000),
                    extractor: template_extractor,
                    danmu_statistics: Some(statistics(20)),
                    ..Default::default()
                })
                .with_streamer(Some(&streamer))
                .build()
        };

        let streamer_wins = build(
            Some(ExtractorSelection::Auto),
            serde_json::json!({
                "streamer_check_delay_ms": 15_000,
                "offline_check_count": 7,
                "record_danmu": false,
                "extractor": "streamlink",
                "danmu_statistics": { "top_phrases": 25 },
            }),
        );
        assert_eq!(
            (
                streamer_wins.streamer_check_delay_ms,
                streamer_wins.offline_check_count,
                streamer_wins.offline_check_delay_ms,
                streamer_wins.record_danmu,
                streamer_wins.extractor
            ),
            (15_000, 7, 30_000, false, ExtractorSelection::Streamlink)
        );
        assert_eq!(
            streamer_wins.danmu_statistics,
            DanmuStatisticsConfig {
                top_phrases: 25,
                ..Default::default()
            }
        );

        let template_wins = build(Some(ExtractorSelection::Auto), serde_json::json!({}));
        assert_eq!(
            (
                template_wins.streamer_check_delay_ms,
                template_wins.offline_check_count,
                template_wins.record_danmu,
                template_wins.extractor,
                template_wins.danmu_statistics.top_talkers
            ),
            (30_000, 5, true, ExtractorSelection::Auto, 20)
        );

        let malformed = build(
            None,
            serde_json::json!({
                "streamer_check_delay_ms": "not-a-number",
                "extractor": "not-an-extractor",
                "danmu_statistics": "not an object",
            }),
        );
        assert_eq!(
            (
                malformed.streamer_check_delay_ms,
                malformed.extractor,
                malformed.danmu_statistics
            ),
            (30_000, ExtractorSelection::Streamlink, statistics(20))
        );
    }

    /// A streamer's limits hold when they are stored with a fraction, however
    /// small, and only a stored zero turns one off.
    #[test]
    fn fractional_streamer_limits_are_rounded_rather_than_dropped() {
        let build = |streamer: serde_json::Value| {
            let merged = MergedConfig::builder()
                .with_global(global_layer("mesio"))
                .with_streamer(Some(&streamer))
                .build();
            (
                merged.max_part_size_bytes,
                merged.max_download_duration_secs,
                merged.min_segment_size_bytes,
                merged.offline_check_count,
            )
        };

        assert_eq!(
            build(serde_json::json!({
                "max_part_size_bytes": 1_610_612_736.5,
                "max_download_duration_secs": 5400.0,
                "min_segment_size_bytes": 0.2,
                "offline_check_count": 4.4,
            })),
            (1_610_612_737, 5_400, 1, 4)
        );
        assert_eq!(
            build(serde_json::json!({
                "max_part_size_bytes": 0.0,
                "max_download_duration_secs": "90",
                "offline_check_count": -1.5,
            })),
            (0, 0, 1_024, 3)
        );
    }

    /// With no layer stating anything, the resolved danmu statistics are the
    /// default rather than zeros, and `build` clamps whatever it is handed:
    /// statistics limits, and the check intervals/count (count >= 1,
    /// override delays within [1000, MAX_CHECK_DELAY_MS], global check delay
    /// within [100, MAX_CHECK_DELAY_MS]) so a typo can't spin tight loops or
    /// park sessions in a pathological hysteresis window.
    #[test]
    fn build_defaults_and_clamps_unsafe_values() {
        let unset = MergedConfig::builder()
            .with_global(GlobalConfigLayer {
                streamer_check_delay_ms: 0,
                ..global_layer("mesio")
            })
            .build();
        assert_eq!(unset.danmu_statistics, DanmuStatisticsConfig::default());
        assert_eq!(unset.streamer_check_delay_ms, MIN_GLOBAL_CHECK_DELAY_MS);

        let clamped = MergedConfig::builder()
            .with_global(global_layer("mesio"))
            .with_platform(PlatformConfigLayer {
                danmu_statistics: Some(DanmuStatisticsConfig {
                    top_talkers: 100_000,
                    rate_bucket_secs: 0,
                    ..Default::default()
                }),
                streamer_check_delay_ms: Some(50),
                offline_check_count: Some(0),
                offline_check_delay_ms: Some(50),
                ..Default::default()
            })
            .build();
        assert!(clamped.danmu_statistics.top_talkers <= 500);
        assert_eq!(clamped.danmu_statistics.rate_bucket_secs, 1);
        assert_eq!(clamped.streamer_check_delay_ms, MIN_OVERRIDE_CHECK_DELAY_MS);
        assert_eq!(clamped.offline_check_count, MIN_OFFLINE_CHECK_COUNT);
        assert_eq!(clamped.offline_check_delay_ms, MIN_OVERRIDE_CHECK_DELAY_MS);

        let capped = MergedConfig::builder()
            .with_global(global_layer("mesio"))
            .with_platform(PlatformConfigLayer {
                streamer_check_delay_ms: Some(i64::MAX),
                offline_check_delay_ms: Some(i64::MAX),
                ..Default::default()
            })
            .build();
        assert_eq!(capped.streamer_check_delay_ms, MAX_CHECK_DELAY_MS);
        assert_eq!(capped.offline_check_delay_ms, MAX_CHECK_DELAY_MS);
    }
}
