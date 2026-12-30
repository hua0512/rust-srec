//! API request and response models (DTOs).
//!
//! This module defines the data transfer objects for all API endpoints.
//! These models handle serialization/deserialization between the API layer
//! and internal domain models.
//!
//! # Model Categories
//!
//! - **Pagination**: Generic pagination parameters and response wrappers
//! - **Streamer**: Streamer CRUD operations
//! - **Config**: Global and platform configuration
//! - **Template**: Recording templates
//! - **Pipeline**: Job queue and processing pipeline
//! - **Session**: Recording sessions and outputs
//! - **Health**: System health checks
//! - **Utilities**: URL metadata extraction

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::database::models::JobStatus;
use crate::domain::streamer::StreamerState;
use crate::domain::value_objects::Priority;
use crate::session::SessionEventPayload;
use crate::utils::json::deserialize_field_present_nullable;

// ============================================================================
// Pagination
// ============================================================================

/// Pagination parameters for list endpoints.
///
/// # Query Parameters
///
/// - `limit` - Maximum number of items to return (default: 20, max: 100)
/// - `offset` - Number of items to skip for pagination (default: 0)
///
/// # Example
///
/// ```text
/// GET /api/pipeline/jobs?limit=50&offset=100
/// ```
#[derive(Debug, Clone, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PaginationParams {
    /// Number of items to return (default: 20, max: 100)
    #[serde(default = "default_limit")]
    pub limit: u32,
    /// Number of items to skip
    #[serde(default)]
    pub offset: u32,
}

fn default_limit() -> u32 {
    20
}

impl Default for PaginationParams {
    fn default() -> Self {
        Self {
            limit: default_limit(),
            offset: 0,
        }
    }
}

impl PaginationParams {
    /// Largest page a list endpoint returns.
    pub const MAX_LIMIT: u32 = 100;

    /// The requested limit, capped at [`Self::MAX_LIMIT`].
    pub fn effective_limit(&self) -> u32 {
        self.limit.min(Self::MAX_LIMIT)
    }
}

/// Paginated response wrapper for list endpoints.
///
/// # Response Format
///
/// ```json
/// {
///     "items": [...],
///     "total": 100,
///     "limit": 20,
///     "offset": 0
/// }
/// ```
///
/// # Fields
///
/// - `items` - Array of items for the current page
/// - `total` - Total number of items matching the query (for calculating pages)
/// - `limit` - Number of items requested per page
/// - `offset` - Number of items skipped (for calculating current page)
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct PaginatedResponse<T> {
    /// Items in this page
    pub items: Vec<T>,
    /// Total number of items
    pub total: u64,
    /// Number of items returned
    pub limit: u32,
    /// Number of items skipped
    pub offset: u32,
}

impl<T> PaginatedResponse<T> {
    /// Create a new paginated response.
    pub fn new(items: Vec<T>, total: u64, limit: u32, offset: u32) -> Self {
        Self {
            items,
            total,
            limit,
            offset,
        }
    }
}

/// Page response wrapper for list endpoints where computing a total count is expensive.
///
/// This omits `total` and returns only the current page.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct PageResponse<T> {
    /// Items in this page
    pub items: Vec<T>,
    /// Number of items requested per page
    pub limit: u32,
    /// Number of items skipped
    pub offset: u32,
}

impl<T> PageResponse<T> {
    pub fn new(items: Vec<T>, limit: u32, offset: u32) -> Self {
        Self {
            items,
            limit,
            offset,
        }
    }
}

// ============================================================================
// Streamer DTOs
// ============================================================================

/// Request to create a new streamer.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct CreateStreamerRequest {
    /// Streamer name
    pub name: String,
    /// Streamer URL
    ///
    /// The platform configuration is derived from this; there is no `platform_config_id` input.
    pub url: String,
    /// Template ID (optional)
    pub template_id: Option<String>,
    /// Priority (default: Normal)
    #[serde(default)]
    #[schema(value_type = crate::api::schemas::Priority)]
    pub priority: Priority,
    /// Whether to enable recording
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Streamer specific configuration override (JSON object)
    pub streamer_specific_config: Option<serde_json::Value>,
}

fn default_true() -> bool {
    true
}

/// Request to update a streamer.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct UpdateStreamerRequest {
    /// Streamer name
    pub name: Option<String>,
    /// Streamer URL
    pub url: Option<String>,
    /// Template ID
    #[serde(default, deserialize_with = "deserialize_field_present_nullable")]
    pub template_id: Option<Option<String>>,
    /// Priority
    #[schema(value_type = Option<crate::api::schemas::Priority>)]
    pub priority: Option<Priority>,
    /// Whether to enable recording
    pub enabled: Option<bool>,
    /// Streamer specific configuration override (JSON object)
    pub streamer_specific_config: Option<serde_json::Value>,
}

/// Request to update streamer priority.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct UpdatePriorityRequest {
    #[schema(value_type = crate::api::schemas::Priority)]
    pub priority: Priority,
}

/// Mutation applied to every streamer in a batch request.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BatchStreamerAction {
    /// Enable or disable monitoring.
    SetEnabled { enabled: bool },
    /// Assign a template, or clear it with `null`.
    SetTemplate { template_id: Option<String> },
    /// Set the scheduling priority.
    SetPriority {
        #[schema(value_type = crate::api::schemas::Priority)]
        priority: Priority,
    },
    /// Delete the streamer.
    Delete,
}

/// Request to mutate multiple streamers.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct BatchStreamerRequest {
    /// Unique streamer IDs to process.
    pub ids: Vec<String>,
    /// Mutation applied to each streamer.
    pub action: BatchStreamerAction,
}

/// Result of a batch mutation for one streamer.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct BatchStreamerItemResult {
    /// Streamer ID supplied in the request.
    pub id: String,
    /// Whether the mutation succeeded.
    pub success: bool,
    /// Stable error code when the mutation failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Human-readable error when the mutation failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Summary of a batch streamer mutation.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct BatchStreamerResponse {
    /// Number of unique streamers requested.
    pub requested: usize,
    /// Number of successful mutations.
    pub succeeded: usize,
    /// Number of failed mutations.
    pub failed: usize,
    /// Per-streamer mutation results.
    pub results: Vec<BatchStreamerItemResult>,
}

/// Streamer response.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamerResponse {
    pub id: String,
    pub name: String,
    pub url: String,
    pub avatar_url: Option<String>,
    pub platform_config_id: String,
    pub template_id: Option<String>,
    #[schema(value_type = crate::api::schemas::StreamerState)]
    pub state: StreamerState,
    pub group: StreamerGroup,
    #[schema(value_type = crate::api::schemas::Priority)]
    pub priority: Priority,
    pub enabled: bool,
    pub consecutive_error_count: i32,
    pub disabled_until: Option<Timestamp>,
    pub last_error: Option<String>,
    pub last_live_time: Option<Timestamp>,
    /// Set while the streamer's latest check, queued start or recovery found
    /// no usable account on its platform, so nothing records until an account
    /// is fixed. Absent for streamers that are not monitored.
    #[schema(value_type = Option<crate::api::schemas::CredentialBlock>)]
    pub credential_blocked: Option<crate::credentials::CredentialBlock>,
    /// Set when the streamer's latest probe found a non-fatal platform
    /// restriction preventing recording (such as a locked, hidden, password-,
    /// or DRM-protected room). Absent for streamers that are not monitored.
    #[schema(value_type = Option<crate::api::schemas::UnrecordableInfo>)]
    pub unrecordable: Option<crate::domain::streamer::UnrecordableInfo>,
    /// Set while the running recording has lost its chat connection and keeps
    /// reconnecting. The video is not affected.
    pub danmu_down_since: Option<Timestamp>,
    /// Whether the running recording collects chat signed out because no
    /// selected account could be used, although credential usage gives chat
    /// one. The video is not affected.
    pub danmu_signed_out: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub streamer_specific_config: Option<serde_json::Value>,
}

/// What a streamer needs from the user right now. Declared in the order the
/// default list shows the groups.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StreamerGroup {
    /// Recording, or live and about to record.
    Live,
    /// Nothing records until a problem is solved or passes: an error state, a
    /// pause after errors, no usable account, or a room that cannot be
    /// recorded.
    Attention,
    /// Monitored, with nothing to record now.
    Waiting,
    /// Not monitored.
    Disabled,
}

/// How many streamers each [`StreamerGroup`] holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct StreamerGroupCounts {
    pub live: u64,
    pub attention: u64,
    pub waiting: u64,
    pub disabled: u64,
}

impl StreamerGroupCounts {
    pub fn add(&mut self, group: StreamerGroup) {
        *match group {
            StreamerGroup::Live => &mut self.live,
            StreamerGroup::Attention => &mut self.attention,
            StreamerGroup::Waiting => &mut self.waiting,
            StreamerGroup::Disabled => &mut self.disabled,
        } += 1;
    }
}

/// One page of streamers.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamerListResponse {
    /// Streamers in this page
    pub items: Vec<StreamerResponse>,
    /// Total number of streamers matching the filters
    pub total: u64,
    /// Number of streamers requested per page
    pub limit: u32,
    /// Number of streamers skipped
    pub offset: u32,
    /// Streamers matching every filter but `group`, counted by group
    pub group_counts: StreamerGroupCounts,
}

/// Filter parameters for listing streamers.
#[derive(Debug, Clone, Deserialize, Default, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StreamerFilterParams {
    /// Filter by platform
    pub platform: Option<String>,
    /// Filter by configuration template
    pub template: Option<String>,
    /// Filter by whether no configuration template is assigned
    pub template_unassigned: Option<bool>,
    /// Filter by state (comma-separated for multiple)
    pub state: Option<String>,
    /// Filter by group
    #[param(inline)]
    pub group: Option<StreamerGroup>,
    /// Filter by priority
    #[param(value_type = Option<crate::api::schemas::Priority>)]
    pub priority: Option<Priority>,
    /// Filter by enabled status
    pub enabled: Option<bool>,
    /// Sort field
    #[param(inline)]
    pub sort_by: Option<StreamerSortBy>,
    /// Sort direction (asc/desc)
    #[param(inline)]
    pub sort_dir: Option<SortDirection>,
    /// Search query (name or URL)
    pub search: Option<String>,
}

/// Sort field for the streamer list. Any other value uses the default order.
#[derive(Debug, Clone, Copy, Default, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StreamerSortBy {
    /// Case-insensitive name.
    Name,
    Priority,
    /// Live first, then error states, then offline, with cancelled and
    /// disabled streamers last; within a state, highest priority first, then
    /// name.
    State,
    /// Last edit to the streamer, including enabling or disabling it;
    /// monitoring state changes do not count.
    UpdatedAt,
    /// By group, then the same state ranking as `State`, then when each
    /// streamer last went live (most recent first, never-live last), then
    /// name and id. Ignores the sort direction.
    #[default]
    #[serde(other)]
    Default,
}

/// Sort direction. `desc` matches case-insensitively; any other value sorts
/// ascending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(from = "String")]
#[schema(rename_all = "lowercase")]
pub enum SortDirection {
    Asc,
    Desc,
}

impl From<String> for SortDirection {
    fn from(value: String) -> Self {
        if value.eq_ignore_ascii_case("desc") {
            Self::Desc
        } else {
            Self::Asc
        }
    }
}

// ============================================================================
// Config DTOs
// ============================================================================

/// Global configuration response.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct GlobalConfigResponse {
    pub output_folder: String,
    pub output_filename_template: String,
    pub output_file_format: String,
    pub min_segment_size_bytes: u64,
    pub max_download_duration_secs: u64,
    pub max_part_size_bytes: u64,
    pub record_danmu: bool,
    /// JSON `DanmuStatisticsConfig`; absent resolves to its defaults.
    pub danmu_statistics: Option<String>,
    pub max_concurrent_downloads: u32,
    pub max_concurrent_uploads: u32,
    pub streamer_check_delay_ms: u64,
    /// How requests connect unless a platform, template, streamer or account
    /// chooses otherwise; never `inherit`.
    #[schema(value_type = crate::api::schemas::ProxyRoute)]
    pub proxy_route: crate::proxies::ProxyRoute,
    pub offline_check_delay_ms: u64,
    pub offline_check_count: u32,
    /// Engine ID, or an engine type (`mesio`, `ffmpeg`, `streamlink`) for the
    /// built-in engine. A request may give an engine's name; its ID is stored.
    pub default_download_engine: String,
    /// Extractor selection ("auto" or "streamlink"); `None` resolves to auto.
    pub default_extractor: Option<String>,
    pub max_concurrent_cpu_jobs: u32,
    pub max_concurrent_io_jobs: u32,
    pub job_history_retention_days: u32,
    pub notification_event_log_retention_days: u32,
    pub output_retention_days: u32,
    pub output_retention_delete_files: bool,
    pub pipeline: Option<String>,
    pub session_complete_pipeline: Option<String>,
    pub paired_segment_pipeline: Option<String>,
    /// Log filter directive for dynamic logging (e.g., "rust_srec=debug,sqlx=warn")
    pub log_filter_directive: String,
    /// Whether to automatically generate thumbnails for new sessions
    pub auto_thumbnail: bool,

    /// Maximum execution time (seconds) for a single CPU-bound pipeline job.
    pub pipeline_cpu_job_timeout_secs: u64,
    /// Maximum execution time (seconds) for a single IO-bound pipeline job.
    pub pipeline_io_job_timeout_secs: u64,
    /// Maximum execution time (seconds) for the `execute` processor command.
    pub pipeline_execute_timeout_secs: u64,

    /// Milliseconds a queued download may wait before the pipeline
    /// re-checks the streamer to refresh URLs/headers.
    pub queue_freshness_threshold_ms: u64,

    /// Seconds between probes of nvidia-smi for the GPU health monitor
    /// in `GpuHealthMonitor`. Hot-reloaded by the monitor on the next tick.
    pub gpu_health_probe_interval_secs: u64,

    /// Whether the stream proxy may fetch targets on private networks.
    /// Read per request by the stream-proxy route, so changes apply
    /// without a restart.
    pub stream_proxy_allow_private_targets: bool,

    /// Optional externally reachable base URL of the rust-srec Web UI used to
    /// build deep links in external notifications.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
}

/// Request to update global configuration.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct UpdateGlobalConfigRequest {
    pub output_folder: Option<serde_json::Value>,
    pub output_filename_template: Option<serde_json::Value>,
    pub output_file_format: Option<serde_json::Value>,
    pub min_segment_size_bytes: Option<serde_json::Value>,
    pub max_download_duration_secs: Option<serde_json::Value>,
    pub max_part_size_bytes: Option<serde_json::Value>,
    pub max_concurrent_downloads: Option<serde_json::Value>,
    pub max_concurrent_uploads: Option<serde_json::Value>,
    pub max_concurrent_cpu_jobs: Option<serde_json::Value>,
    pub max_concurrent_io_jobs: Option<serde_json::Value>,
    pub streamer_check_delay_ms: Option<serde_json::Value>,
    pub offline_check_delay_ms: Option<serde_json::Value>,
    pub offline_check_count: Option<serde_json::Value>,
    pub job_history_retention_days: Option<serde_json::Value>,
    pub notification_event_log_retention_days: Option<serde_json::Value>,
    pub output_retention_days: Option<serde_json::Value>,
    pub output_retention_delete_files: Option<bool>,
    /// Engine ID, or an engine type (`mesio`, `ffmpeg`, `streamlink`) for the
    /// built-in engine. A request may give an engine's name; its ID is stored.
    pub default_download_engine: Option<serde_json::Value>,
    pub default_extractor: Option<serde_json::Value>,
    pub record_danmu: Option<serde_json::Value>,
    pub danmu_statistics: Option<serde_json::Value>,
    /// The global route; never `inherit`. Omitting it keeps the stored route.
    #[serde(default)]
    #[schema(value_type = Option<crate::api::schemas::ProxyRoute>)]
    pub proxy_route: Option<crate::proxies::ProxyRoute>,
    /// Not accepted: routes are set with `proxy_route`. A request carrying a
    /// non-null value is rejected with `PROXY_CONFIG_REPLACED`.
    #[serde(default)]
    #[schema(ignore)]
    pub proxy_config: Option<serde_json::Value>,
    /// Global pipeline configuration (JSON serialized `Vec<PipelineStep>`)
    pub pipeline: Option<serde_json::Value>,
    /// Session-complete pipeline configuration (JSON serialized DagPipelineDefinition)
    pub session_complete_pipeline: Option<serde_json::Value>,
    /// Paired-segment pipeline configuration (JSON serialized DagPipelineDefinition)
    pub paired_segment_pipeline: Option<serde_json::Value>,
    /// Whether to automatically generate thumbnails for new sessions
    pub auto_thumbnail: Option<serde_json::Value>,

    pub pipeline_cpu_job_timeout_secs: Option<serde_json::Value>,
    pub pipeline_io_job_timeout_secs: Option<serde_json::Value>,
    pub pipeline_execute_timeout_secs: Option<serde_json::Value>,
    /// Milliseconds a queued download may wait before the pipeline
    /// re-checks the streamer to refresh URLs/headers.
    pub queue_freshness_threshold_ms: Option<serde_json::Value>,
    /// Seconds between `GpuHealthMonitor` probes. Clamped server-side to
    /// at least 1 second; the UI hint discourages going below 30 s.
    pub gpu_health_probe_interval_secs: Option<serde_json::Value>,
    /// Whether the stream proxy may fetch targets on private networks.
    pub stream_proxy_allow_private_targets: Option<serde_json::Value>,
    /// Optional externally reachable base URL of the rust-srec Web UI.
    /// Omitting keeps the stored value; `null` or empty string clears it.
    #[serde(default, deserialize_with = "deserialize_present_value")]
    pub public_url: Option<serde_json::Value>,
}

fn deserialize_present_value<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    serde_json::Value::deserialize(deserializer).map(Some)
}

/// Platform configuration response.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PlatformConfigResponse {
    pub id: String,
    pub name: String,
    pub record_danmu: Option<bool>,
    /// JSON `DanmuStatisticsConfig`; absent inherits the layer above.
    pub danmu_statistics: Option<String>,
    /// JSON `CredentialSelection` the platform stores; absent when it stores
    /// none. In a request, absent keeps the stored selection and
    /// `{"mode":"inherit"}` removes it. Optional `usage` overrides extraction,
    /// media and danmu together, independently of the selected account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_selection: Option<String>,
    /// Not accepted: accounts are credential profiles. A request carrying
    /// nonblank cookies is rejected with `COOKIES_REPLACED`; null or blank is
    /// ignored.
    #[serde(default, skip_serializing)]
    #[schema(ignore)]
    pub cookies: Option<serde_json::Value>,
    pub platform_specific_config: Option<String>,
    /// The platform's route. In a request, absent keeps the stored route.
    #[serde(default)]
    #[schema(value_type = Option<crate::api::schemas::ProxyRoute>)]
    pub proxy_route: Option<crate::proxies::ProxyRoute>,
    /// Not accepted: routes are set with `proxy_route`. A request carrying a
    /// non-null value is rejected with `PROXY_CONFIG_REPLACED`.
    #[serde(default, skip_serializing)]
    #[schema(ignore)]
    pub proxy_config: Option<serde_json::Value>,
    pub output_folder: Option<String>,
    pub output_filename_template: Option<String>,
    /// Engine ID or engine type, as in the global configuration; `None`
    /// inherits. A request may give an engine's name; its ID is stored.
    pub download_engine: Option<String>,
    /// Extractor selection ("auto" or "streamlink"); `None` inherits the global default.
    pub extractor: Option<String>,
    pub stream_selection_config: Option<String>,
    pub output_file_format: Option<String>,
    pub min_segment_size_bytes: Option<u64>,
    pub max_download_duration_secs: Option<u64>,
    pub max_part_size_bytes: Option<u64>,
    pub download_retry_policy: Option<String>,
    /// Platform-specific pipeline configuration (JSON serialized `Vec<PipelineStep>`)
    pub pipeline: Option<String>,
    pub session_complete_pipeline: Option<String>,
    pub paired_segment_pipeline: Option<String>,
    /// Override for the global `streamer_check_delay_ms`. NULL inherits.
    pub streamer_check_delay_ms: Option<u64>,
    /// Override for the global `offline_check_count`. NULL inherits.
    pub offline_check_count: Option<u32>,
    /// Override for the global `offline_check_delay_ms`. NULL inherits.
    pub offline_check_delay_ms: Option<u64>,
    /// Whether danmu can be collected on this platform. Without it, recording
    /// danmu collects nothing and the paired segment pipeline never runs.
    /// Ignored in a request.
    #[serde(default, skip_deserializing)]
    #[schema(read_only)]
    pub danmu_supported: bool,
}

impl From<crate::database::models::PlatformConfigDbModel> for PlatformConfigResponse {
    fn from(config: crate::database::models::PlatformConfigDbModel) -> Self {
        let danmu_supported = platforms_parser::danmaku::ProviderRegistry::builtin()
            .get_by_platform(&config.platform_name)
            .is_some();
        PlatformConfigResponse {
            id: config.id,
            name: config.platform_name,
            record_danmu: config.record_danmu,
            danmu_statistics: config.danmu_statistics,
            credential_selection: None,
            cookies: None,
            platform_specific_config: config.platform_specific_config,
            proxy_route: None,
            proxy_config: None,
            output_folder: config.output_folder,
            output_filename_template: config.output_filename_template,
            download_engine: config.download_engine,
            extractor: config.extractor,
            stream_selection_config: config.stream_selection_config,
            output_file_format: config.output_file_format,
            min_segment_size_bytes: config.min_segment_size_bytes.map(|v| v as u64),
            max_download_duration_secs: config.max_download_duration_secs.map(|v| v as u64),
            max_part_size_bytes: config.max_part_size_bytes.map(|v| v as u64),
            download_retry_policy: config.download_retry_policy,
            pipeline: config.pipeline,
            session_complete_pipeline: config.session_complete_pipeline,
            paired_segment_pipeline: config.paired_segment_pipeline,
            streamer_check_delay_ms: config.streamer_check_delay_ms.map(|v| v.max(0) as u64),
            offline_check_count: config.offline_check_count.map(|v| v.max(0) as u32),
            offline_check_delay_ms: config.offline_check_delay_ms.map(|v| v.max(0) as u64),
            danmu_supported,
        }
    }
}

impl PlatformConfigResponse {
    /// The response for `config` carrying the platform's own stored account
    /// selection.
    pub fn with_selection(
        config: crate::database::models::PlatformConfigDbModel,
        selection: Option<&crate::credentials::CredentialSelection>,
        route: crate::proxies::ProxyRoute,
    ) -> crate::Result<Self> {
        let mut response = Self::from(config);
        response.credential_selection = selection.map(serde_json::to_string).transpose()?;
        response.proxy_route = Some(route);
        Ok(response)
    }
}

// ============================================================================
// Template DTOs
// ============================================================================

/// Request to create a template.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct CreateTemplateRequest {
    pub name: String,
    pub output_folder: Option<String>,
    pub output_filename_template: Option<String>,
    pub output_file_format: Option<String>,
    /// Engine ID or engine type, as in the global configuration; `None`
    /// inherits. A request may give an engine's name; its ID is stored.
    pub download_engine: Option<String>,
    /// Extractor selection ("auto" or "streamlink"); `None` inherits the platform value.
    pub extractor: Option<String>,
    pub record_danmu: Option<bool>,
    /// JSON `DanmuStatisticsConfig`; absent inherits the layer above.
    pub danmu_statistics: Option<String>,
    pub platform_overrides: Option<serde_json::Value>,
    pub engines_override: Option<serde_json::Value>,
    pub stream_selection_config: Option<String>,
    pub min_segment_size_bytes: Option<i64>,
    pub max_download_duration_secs: Option<i64>,
    pub max_part_size_bytes: Option<i64>,
    pub download_retry_policy: Option<String>,
    /// Not accepted: accounts are credential profiles. A request carrying
    /// nonblank cookies is rejected with `COOKIES_REPLACED`; null or blank is
    /// ignored.
    #[serde(default, skip_serializing)]
    #[schema(ignore)]
    pub cookies: Option<serde_json::Value>,
    /// The template's route; absent inherits.
    #[serde(default)]
    #[schema(value_type = Option<crate::api::schemas::ProxyRoute>)]
    pub proxy_route: Option<crate::proxies::ProxyRoute>,
    /// Not accepted: routes are set with `proxy_route`. A request carrying a
    /// non-null value is rejected with `PROXY_CONFIG_REPLACED`.
    #[serde(default)]
    #[schema(ignore)]
    pub proxy_config: Option<serde_json::Value>,
    pub pipeline: Option<String>,
    pub session_complete_pipeline: Option<String>,
    pub paired_segment_pipeline: Option<String>,
    pub streamer_check_delay_ms: Option<i64>,
    pub offline_check_count: Option<i32>,
    pub offline_check_delay_ms: Option<i64>,
}

/// Request to update a template.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct UpdateTemplateRequest {
    pub name: Option<String>,
    pub output_folder: Option<String>,
    pub output_filename_template: Option<String>,
    pub output_file_format: Option<String>,
    /// Engine ID or engine type, as in the global configuration; `None`
    /// inherits. A request may give an engine's name; its ID is stored.
    pub download_engine: Option<String>,
    /// Extractor selection ("auto" or "streamlink"); `None` inherits the platform value.
    pub extractor: Option<String>,
    pub record_danmu: Option<bool>,
    /// JSON `DanmuStatisticsConfig`; absent inherits the layer above.
    pub danmu_statistics: Option<String>,
    pub platform_overrides: Option<serde_json::Value>,
    pub engines_override: Option<serde_json::Value>,
    pub stream_selection_config: Option<String>,
    pub min_segment_size_bytes: Option<i64>,
    pub max_download_duration_secs: Option<i64>,
    pub max_part_size_bytes: Option<i64>,
    pub download_retry_policy: Option<String>,
    /// Not accepted: accounts are credential profiles. A request carrying
    /// nonblank cookies is rejected with `COOKIES_REPLACED`; null or blank is
    /// ignored.
    #[serde(default, skip_serializing)]
    #[schema(ignore)]
    pub cookies: Option<serde_json::Value>,
    /// The template's route; absent keeps the stored route.
    #[serde(default)]
    #[schema(value_type = Option<crate::api::schemas::ProxyRoute>)]
    pub proxy_route: Option<crate::proxies::ProxyRoute>,
    /// Not accepted: routes are set with `proxy_route`. A request carrying a
    /// non-null value is rejected with `PROXY_CONFIG_REPLACED`.
    #[serde(default)]
    #[schema(ignore)]
    pub proxy_config: Option<serde_json::Value>,
    pub pipeline: Option<String>,
    pub session_complete_pipeline: Option<String>,
    pub paired_segment_pipeline: Option<String>,
    pub streamer_check_delay_ms: Option<i64>,
    pub offline_check_count: Option<i32>,
    pub offline_check_delay_ms: Option<i64>,
}

/// Template response.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct TemplateResponse {
    pub id: String,
    pub name: String,
    pub output_folder: Option<String>,
    pub output_filename_template: Option<String>,
    pub output_file_format: Option<String>,
    /// Engine ID or engine type, as in the global configuration; `None`
    /// inherits. A request may give an engine's name; its ID is stored.
    pub download_engine: Option<String>,
    /// Extractor selection ("auto" or "streamlink"); `None` inherits the platform value.
    pub extractor: Option<String>,
    pub record_danmu: Option<bool>,
    /// JSON `DanmuStatisticsConfig`; absent inherits the layer above.
    pub danmu_statistics: Option<String>,
    pub platform_overrides: Option<serde_json::Value>,
    pub engines_override: Option<serde_json::Value>,
    pub stream_selection_config: Option<String>,
    pub min_segment_size_bytes: Option<i64>,
    pub max_download_duration_secs: Option<i64>,
    pub max_part_size_bytes: Option<i64>,
    pub download_retry_policy: Option<String>,
    /// The template's route.
    #[schema(value_type = crate::api::schemas::ProxyRoute)]
    pub proxy_route: crate::proxies::ProxyRoute,
    pub pipeline: Option<String>,
    pub session_complete_pipeline: Option<String>,
    pub paired_segment_pipeline: Option<String>,
    pub streamer_check_delay_ms: Option<i64>,
    pub offline_check_count: Option<i32>,
    pub offline_check_delay_ms: Option<i64>,
    pub usage_count: u32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

// ============================================================================
// Pipeline DTOs
// ============================================================================

/// Pipeline job response.
///
/// # Example Response
///
/// ```json
/// {
///     "id": "job-uuid-123",
///     "session_id": "session-123",
///     "streamer_id": "streamer-456",
///     "status": "COMPLETED",
///     "processor_type": "remux",
///     "input_path": ["/recordings/stream.flv"],
///     "output_path": ["/recordings/stream.mp4"],
///     "error_message": null,
///     "created_at": "2025-12-03T10:00:00Z",
///     "started_at": "2025-12-03T10:00:01Z",
///     "completed_at": "2025-12-03T10:05:00Z"
/// }
/// ```
///
/// # Fields
///
/// - `id` - Unique job identifier (UUID)
/// - `session_id` - Associated recording session ID
/// - `streamer_id` - Associated streamer ID
/// - `processor_type` - Type of processing (remux, upload, thumbnail)
/// - `input_path` - List of input file paths
/// - `output_path` - List of output file paths (set after completion)
/// - `error_message` - Error details if job failed
/// - `created_at` - When the job was created
/// - `started_at` - When processing started
/// - `completed_at` - When processing finished
/// - `duration_secs` - Processing duration in seconds
/// - `queue_wait_secs` - Time spent waiting in queue before processing started
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct JobResponse {
    pub id: String,
    pub session_id: String,
    pub streamer_id: String,
    /// Streamer display name
    pub streamer_name: Option<String>,
    pub pipeline_id: Option<String>,
    /// True when this job is one step of a workflow. Such a job cannot be retried on
    /// its own; retrying the workflow (`pipeline_id`) restarts it together with the
    /// branches that were cancelled alongside it.
    pub belongs_to_workflow: bool,
    #[schema(value_type = crate::api::schemas::JobStatus)]
    pub status: JobStatus,
    pub processor_type: String,
    pub input_path: Vec<String>,
    pub output_path: Option<Vec<String>>,
    pub error_message: Option<String>,
    pub created_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub completed_at: Option<Timestamp>,
    pub execution_info: Option<JobExecutionInfo>,
    /// Processing duration in seconds (from processor).
    pub duration_secs: Option<f64>,
    /// Time spent waiting in queue before processing started (seconds).
    pub queue_wait_secs: Option<f64>,
    /// When a failed workflow step job is scheduled to run again under its
    /// step's retry policy; `null` when no automatic retry is pending. The job
    /// lists can still report a retry of a step that has since been cancelled
    /// or failed, which never runs; `GET /api/pipeline/jobs/{id}` does not.
    pub retry_after: Option<Timestamp>,
    /// Times the job was run again after failing or being cancelled, by an
    /// automatic or a manual retry; the latest run is attempt `retry_count + 1`.
    pub retry_count: i32,
    /// Attempts the retry policy of the workflow step this job runs allows,
    /// counting the first run. Only `GET /api/pipeline/jobs/{id}` fills it;
    /// `null` elsewhere and for a job without a retry policy.
    pub max_attempts: Option<u32>,
    /// What a completed job did with its inputs: `nothing_to_do` when it
    /// skipped every input, `partially_skipped` when it skipped some, and
    /// `processed` otherwise, including for jobs that have not completed and
    /// jobs that completed before skipped inputs were recorded.
    #[schema(value_type = crate::api::schemas::JobOutcome)]
    pub outcome: srec_core::domain::processor::JobOutcome,
}

/// Execution details for a job.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct JobExecutionInfo {
    /// Current processor name.
    pub current_processor: Option<String>,
    /// Intermediate artifacts produced.
    pub items_produced: Vec<String>,
    /// Input file size in bytes.
    pub input_size_bytes: Option<u64>,
    /// Output file size in bytes.
    pub output_size_bytes: Option<u64>,
    /// Detailed execution logs.
    pub logs: Vec<JobLogEntry>,
    /// Total number of log lines captured for this job (across all steps).
    pub log_lines_total: u64,
    /// Number of WARN lines captured.
    pub log_warn_count: u64,
    /// Number of ERROR lines captured.
    pub log_error_count: u64,
    /// Inputs the completed job skipped, with why and whether each still went
    /// to the next steps.
    #[schema(value_type = Vec<crate::api::schemas::SkippedInput>)]
    pub skipped_inputs: Vec<srec_core::domain::processor::SkippedInput>,
}

/// Log entry for job execution.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct JobLogEntry {
    /// Log timestamp.
    pub timestamp: Timestamp,
    /// Log level: `DEBUG`, `INFO`, `WARN` or `ERROR`.
    pub level: String,
    /// Log message.
    pub message: String,
}

impl From<crate::pipeline::JobLogEntry> for JobLogEntry {
    fn from(log: crate::pipeline::JobLogEntry) -> Self {
        Self {
            timestamp: log.timestamp,
            level: log.level.as_str().to_string(),
            message: log.message,
        }
    }
}

/// Filter parameters for listing jobs.
///
/// # Query Parameters
///
/// - `streamer_id` - Filter by streamer ID
/// - `session_id` - Filter by session ID
/// - `from_date` - Filter jobs created after this date (ISO 8601 format)
/// - `to_date` - Filter jobs created before this date (ISO 8601 format)
///
/// # Example
///
/// ```text
/// GET /api/pipeline/jobs?status=failed&streamer_id=streamer-123&from_date=2025-01-01T00:00:00Z
/// ```
#[derive(Debug, Clone, Deserialize, Default, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct JobFilterParams {
    /// Filter by status
    #[param(value_type = Option<crate::api::schemas::JobStatus>)]
    pub status: Option<JobStatus>,
    /// Filter by streamer ID
    pub streamer_id: Option<String>,
    /// Filter by session ID
    pub session_id: Option<String>,
    /// Filter by pipeline ID
    pub pipeline_id: Option<String>,
    /// Filter by date range start
    pub from_date: Option<Timestamp>,
    /// Filter by date range end
    pub to_date: Option<Timestamp>,
    /// Literal substring of ID, streamer ID, session ID, or job type; ASCII case-insensitive.
    pub search: Option<String>,
}

/// Pipeline statistics response.
///
/// # Example Response
///
/// ```json
/// {
///     "pending_count": 5,
///     "processing_count": 2,
///     "completed_count": 100,
///     "failed_count": 3,
///     "avg_processing_time_secs": 45.5
/// }
/// ```
///
/// # Fields
///
/// - `pending_count` - Number of jobs waiting to be processed
/// - `processing_count` - Number of jobs currently being processed
/// - `completed_count` - Number of successfully completed jobs
/// - `failed_count` - Number of failed jobs
/// - `cancelled_count` - Number of cancelled jobs
/// - `avg_processing_time_secs` - Average processing time in seconds (null if no completed jobs)
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct PipelineStatsResponse {
    pub pending_count: u64,
    pub processing_count: u64,
    pub completed_count: u64,
    pub failed_count: u64,
    pub cancelled_count: u64,
    pub avg_processing_time_secs: Option<f64>,
}

/// A job that already ended (timed out, cancelled, or stopped by shutdown) while blocking work
/// it started, typically a file operation on an unresponsive disk or network share, still
/// holds a worker.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StalledOperationResponse {
    pub job_id: String,
    pub job_type: String,
    pub processor: String,
    /// Worker pool holding the operation: `cpu` or `io`.
    pub worker_type: String,
    pub streamer_id: String,
    /// File name of the job's first input.
    pub input_file_name: Option<String>,
    pub input_count: usize,
    /// When the job ended.
    pub ended_at: Timestamp,
    /// Seconds the blocking work has outlived its job.
    pub stalled_secs: u64,
}

/// Response for `GET /api/pipeline/stalled-operations`, longest-stalled first.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StalledOperationListResponse {
    pub items: Vec<StalledOperationResponse>,
}

/// Media output response.
///
/// # Example Response
///
/// ```json
/// {
///     "id": "output-uuid-123",
///     "session_id": "session-123",
///     "streamer_id": "streamer-456",
///     "file_path": "/recordings/stream.mp4",
///     "file_size_bytes": 1073741824,
///     "duration_secs": 3600.5,
///     "format": "mp4",
///     "created_at": "2025-12-03T10:05:00Z"
/// }
/// ```
///
/// # Fields
///
/// - `id` - Unique output identifier
/// - `session_id` - Associated recording session ID
/// - `streamer_id` - Associated streamer ID
/// - `file_path` - Path to the output file
/// - `file_size_bytes` - File size in bytes
/// - `duration_secs` - Duration in seconds (if applicable)
/// - `format` - File format (mp4, flv, ts, etc.)
/// - `created_at` - When the output was created
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct MediaOutputResponse {
    pub id: String,
    pub session_id: String,
    pub streamer_id: String,
    pub file_path: String,
    pub file_size_bytes: u64,
    pub duration_secs: Option<f64>,
    pub format: String,
    pub created_at: Timestamp,
    /// Upload results whose `local_path` matches `file_path` — one entry
    /// per uploader, newest record wins (DAG retries produce rows under
    /// fresh job ids). Empty (and omitted from JSON) when the file was
    /// never part of an upload job.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub uploads: Vec<MediaOutputUploadInfo>,
}

/// Upload annotation attached to a media output on the outputs page.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct MediaOutputUploadInfo {
    /// Producing processor kind (`upload_records.uploader`, e.g. "rclone").
    pub uploader: String,
    pub remote_path: Option<String>,
    /// `COMPLETED` | `FAILED` | `SKIPPED`.
    pub status: String,
    pub completed_at: Option<Timestamp>,
}

/// One durable per-file upload result (`upload_records` row).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct UploadRecordResponse {
    pub id: String,
    pub job_id: Option<String>,
    /// Producing processor kind (e.g. "rclone").
    pub uploader: String,
    pub local_path: String,
    pub remote_path: Option<String>,
    /// `COMPLETED` | `FAILED` | `SKIPPED`.
    pub status: String,
    pub size_bytes: Option<i64>,
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub completed_at: Option<Timestamp>,
}

/// Response for `GET /api/pipeline/jobs/{id}/uploads`.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct UploadRecordListResponse {
    pub items: Vec<UploadRecordResponse>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct SessionSegmentResponse {
    pub id: String,
    pub session_id: String,
    pub segment_index: u32,
    pub file_path: String,
    pub duration_secs: f64,
    pub size_bytes: u64,
    pub split_reason_code: Option<String>,
    pub split_reason_details: Option<serde_json::Value>,
    pub created_at: Option<Timestamp>,
    pub completed_at: Option<Timestamp>,
    pub persisted_at: Timestamp,
}

// ============================================================================
// Session DTOs
// ============================================================================

/// Recording session response.
///
/// # Example Response
///
/// ```json
/// {
///     "id": "session-123",
///     "streamer_id": "streamer-456",
///     "streamer_name": "StreamerName",
///     "title": "Current Stream Title",
///     "titles": [
///         {"title": "Initial Title", "timestamp": "2025-12-03T10:00:00Z"},
///         {"title": "Current Stream Title", "timestamp": "2025-12-03T12:00:00Z"}
///     ],
///     "start_time": "2025-12-03T10:00:00Z",
///     "end_time": "2025-12-03T14:00:00Z",
///     "duration_secs": 14400,
///     "output_count": 3,
///     "total_size_bytes": 5368709120,
///     "danmu_count": 15000
/// }
/// ```
///
/// # Fields
///
/// - `id` - Unique session identifier
/// - `streamer_id` - Associated streamer ID (null once that streamer is deleted)
/// - `streamer_name` - Streamer display name
/// - `title` - Current/last stream title
/// - `titles` - History of title changes during the session
/// - `start_time` - When the recording started
/// - `end_time` - When the recording ended (null if still active)
/// - `duration_secs` - Total duration in seconds (null if still active)
/// - `output_count` - Number of output files produced
/// - `total_size_bytes` - Total size of all output files
/// - `danmu_count` - Number of danmu (chat) messages recorded
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct SessionResponse {
    pub id: String,
    /// `None` for a session whose streamer has been deleted: the
    /// `live_sessions.streamer_id` foreign key is `ON DELETE SET NULL`, so the
    /// recording history stays but no streamer detail page can be linked.
    pub streamer_id: Option<String>,
    /// Live `streamers.name` when `streamer_id` still resolves, otherwise the
    /// name snapshotted on the session row. Empty only when neither is known.
    pub streamer_name: String,
    pub streamer_avatar: Option<String>,
    pub title: String,
    pub titles: Vec<TitleChange>,
    /// Lifecycle audit log for this session, oldest first. One entry per
    /// state-machine transition (`session_started`, `hysteresis_entered`,
    /// `session_resumed`, `session_ended`). Empty for sessions that ended
    /// before the `session_events` migration ran.
    #[serde(default)]
    pub events: Vec<SessionEventResponse>,
    /// When the recorder opened the session.
    pub start_time: Timestamp,
    /// When the streamer went live according to the platform, which can be
    /// earlier than `start_time`. `None` when the platform does not tell.
    pub stream_start_time: Option<Timestamp>,
    pub end_time: Option<Timestamp>,
    /// `true` when the recording is still in progress (`end_time` is null).
    ///
    /// Lets the frontend render "live" status without parsing `end_time`,
    /// and keeps the home-page vs session-detail views on the same signal.
    /// Since the recorder store atomic bundle writes `end_time` and the
    /// streamer-state flag in the same transaction, this field and
    /// `streamer.state == LIVE` cannot diverge.
    pub is_live: bool,
    pub duration_secs: Option<u64>,
    pub output_count: u32,
    pub total_size_bytes: u64,
    pub danmu_count: Option<u64>,
    pub thumbnail_url: Option<String>,
    /// What the session's post-processing could not do, such as the segments
    /// its paired-segment pipeline never ran for; null when there is nothing
    /// to note.
    #[schema(value_type = Option<crate::api::schemas::SessionPipelineNotes>)]
    pub pipeline_notes: Option<srec_core::domain::session::SessionPipelineNotes>,
}

/// One row from the `session_events` audit log, exposed on the session
/// detail Timeline tab. `payload` is the typed
/// [`crate::session::SessionEventPayload`] discriminated union (with `kind`
/// matching the top-level field) — the frontend zod schema parses it as a
/// discriminated union for exhaustive rendering.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct SessionEventResponse {
    /// Stable string discriminator: `session_started`, `hysteresis_entered`,
    /// `session_resumed`, or `session_ended`.
    pub kind: String,
    pub occurred_at: Timestamp,
    /// Typed payload. `None` when the underlying row had no payload or when
    /// the payload failed to parse. The frontend still renders a known
    /// lifecycle kind and marks only its extra details unavailable.
    #[schema(value_type = Option<crate::api::schemas::SessionEventPayload>)]
    pub payload: Option<SessionEventPayload>,
}

/// One row of the streamer's per-poll check history. Powers the bars on the
/// streamer details page's check-history strip — each row becomes one bar.
///
/// `outcome` is the discriminator (`live` | `offline` | `filtered` |
/// `transient_error` | `fatal_error`); `fatal_kind`, `filter_reason`, and
/// `error_message` are mutually-exclusive outcome detail. `streams_extracted`
/// and `stream_selected` carry the per-poll stream-selection telemetry the
/// strip's tooltip surfaces (how many candidates the platform extractor
/// returned, which one we picked).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamerCheckHistoryEntry {
    pub checked_at: Timestamp,
    pub duration_ms: i64,
    /// `live` | `offline` | `filtered` | `transient_error` | `fatal_error`.
    pub outcome: String,
    pub fatal_kind: Option<String>,
    pub filter_reason: Option<String>,
    pub error_message: Option<String>,
    pub streams_extracted: i64,
    /// Parsed JSON `{ quality, stream_format, media_format, bitrate, codec,
    /// fps }`. `None` on non-live outcomes; also `None` if the persisted
    /// JSON failed to parse (treat as missing rather than dropping the row).
    pub stream_selected: Option<serde_json::Value>,
    /// Parsed JSON array of every candidate the platform extractor returned
    /// for this poll, same per-element shape as `stream_selected`. `None`
    /// on non-live outcomes, on rows persisted before the column was added,
    /// or when the persisted JSON failed to parse. The selected element is
    /// also referenced by `stream_selected`; clients render the array with
    /// the matching element marked.
    pub streams_extracted_detail: Option<serde_json::Value>,
    pub title: Option<String>,
    pub category: Option<String>,
    pub viewer_count: Option<i64>,
    /// How the status was obtained: `individual` or `batch` (a batch status call).
    pub source: String,
    /// Non-fatal reason an `offline` probe could not record the room. `None`
    /// for plain offline and non-offline outcomes.
    pub unrecordable_reason: Option<String>,
    /// Optional scheduled end time of the restriction (e.g. lock/hide expiry).
    pub unrecordable_until: Option<Timestamp>,
}

/// Response payload for `GET /api/streamers/{id}/check-history`.
///
/// `items` is ordered oldest-first so the UI renders left → right = past →
/// now without re-sorting. The `?limit=` query parameter caps the row count;
/// the server enforces an upper bound matching the writer's per-streamer
/// retention.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamerCheckHistoryResponse {
    pub items: Vec<StreamerCheckHistoryEntry>,
}

/// Full danmu statistics for a session.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct SessionDanmuStatisticsResponse {
    pub session_id: String,
    pub total_danmus: u64,
    /// Approximate distinct senders (HyperLogLog estimate). `None` for
    /// statistics rows persisted before the metric existed.
    pub unique_talkers: Option<u64>,
    /// Messages that were not gifts or super chats.
    pub chat_count: Option<u64>,
    /// Gift and super-chat messages.
    pub gift_count: Option<u64>,
    /// Seconds from the first message to the end of collection. Together with
    /// `total_danmus` this gives an average rate over wall-clock time, which the
    /// timeseries alone cannot provide because silent buckets are absent.
    pub duration_secs: Option<u64>,
    /// First message time.
    pub start_time: Option<Timestamp>,
    /// Collection end time; `None` while the session is still recording.
    pub end_time: Option<Timestamp>,
    /// Width of one `danmu_rate_timeseries` bucket. Long sessions are coarsened,
    /// so this varies within a session and must be read rather than assumed.
    pub rate_bucket_secs: Option<u64>,
    pub danmu_rate_timeseries: Vec<DanmuRatePoint>,
    pub top_talkers: Vec<DanmuTopTalker>,
    /// Top gift senders, those who spent the most first, then those who sent the
    /// most; `message_count` holds total gift items.
    pub top_gifters: Vec<DanmuTopTalker>,
    /// Most-sent gifts by name.
    #[schema(inline)]
    pub top_gifts: Vec<DanmuGiftTally>,
    /// Most frequent normalized short catchphrases, highest count first.
    pub top_phrases: Vec<DanmuPhraseCount>,
    /// Detected chat and gift activity peaks, ordered chronologically.
    pub highlights: Vec<DanmuHighlight>,
}

/// Gift tally entry (gift name -> total items sent).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DanmuGiftTally {
    pub name: String,
    pub count: i64,
}

/// Danmu rate datapoint.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DanmuRatePoint {
    /// Unix epoch milliseconds (UTC).
    pub ts: i64,
    pub count: i64,
}

/// Top talker entry.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DanmuTopTalker {
    pub user_id: String,
    pub username: String,
    pub message_count: i64,
    /// Overestimate bound; the true count is at least `message_count - error`.
    /// Zero means exact, which is the case for every entry in a room with fewer
    /// distinct senders than the tracking capacity.
    pub error: i64,
    /// What a gift sender paid in total. Absent for chatters, and when the gifts
    /// were free or the platform gives no prices. An estimate when `error` is
    /// not zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(inline)]
    pub spent: Option<DanmuSpent>,
}

/// Money spent on gifts, in the platform's own currency.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DanmuSpent {
    pub coins: i64,
    /// `bilibili_gold`, `douyin_diamond`, `douyu_fin_cent`, `huya_coin_cent`,
    /// `redbook_coin`, `tiktok_coin`, `bigo_diamond`, `twitch_bit` or
    /// `soop_balloon`.
    pub coin: String,
}

/// Normalized catchphrase frequency entry.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DanmuPhraseCount {
    pub text: String,
    pub count: i64,
    /// Overestimate bound; the true count is at least `count - error`.
    pub error: i64,
}

/// Classification of a detected danmu activity peak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DanmuHighlightKind {
    Chat,
    Gift,
    Mixed,
}

/// Catchphrase associated with a highlight span.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DanmuHighlightPhrase {
    pub text: String,
    pub count: i64,
}

/// Detected chat or gift activity peak within a session.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DanmuHighlight {
    /// Span start, Unix epoch milliseconds (UTC).
    pub start_ts: i64,
    /// Span end, Unix epoch milliseconds (UTC).
    pub end_ts: i64,
    /// Peak slot timestamp, Unix epoch milliseconds (UTC).
    pub peak_ts: i64,
    pub kind: DanmuHighlightKind,
    pub peak_rate_per_min: i64,
    pub baseline_rate_per_min: i64,
    pub message_count: i64,
    pub unique_senders: i64,
    pub gift_count: i64,
    pub top_phrases: Vec<DanmuHighlightPhrase>,
    pub sample_messages: Vec<String>,
}

/// Title change entry representing a stream title update.
///
/// # Example
///
/// ```json
/// {
///     "title": "Playing Game XYZ",
///     "timestamp": "2025-12-03T12:00:00Z"
/// }
/// ```
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct TitleChange {
    pub title: String,
    pub timestamp: Timestamp,
}

/// Filter parameters for listing sessions.
///
/// # Query Parameters
///
/// - `streamer_id` - Filter by streamer ID
/// - `from_date` - Filter sessions started after this date (ISO 8601 format)
/// - `to_date` - Filter sessions started before this date (ISO 8601 format)
/// - `active_only` - If true, return only sessions without an end_time
///
/// # Example
///
/// ```text
/// GET /api/sessions?streamer_id=streamer-123&active_only=true
/// GET /api/sessions?from_date=2025-01-01T00:00:00Z&to_date=2025-12-31T23:59:59Z
/// ```
#[derive(Debug, Clone, Deserialize, Default, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SessionFilterParams {
    /// Filter by streamer ID
    pub streamer_id: Option<String>,
    /// Filter by date range start
    pub from_date: Option<Timestamp>,
    /// Filter by date range end
    pub to_date: Option<Timestamp>,
    /// Only include active sessions
    pub active_only: Option<bool>,
    /// Literal substring of streamer name, stored titles JSON, or session ID; ASCII case-insensitive.
    pub search: Option<String>,
    /// Include sessions that retained zero bytes (transient connection
    /// blips that produced only sub-threshold files, deleted by the
    /// small-segment guard). Default `false` so they don't clutter the
    /// dashboard. Set `true` for diagnostic access — the rows are still
    /// in the DB and reachable via `GET /sessions/:id`.
    pub include_empty: Option<bool>,
}

// ============================================================================
// Health DTOs
// ============================================================================

/// Optional license status advertised on `/api/health` when a backend enables
/// the `license_management` capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LicenseStatus {
    /// License state (`"active"`, `"updates_expired"`, `"revoked"`, `"invalid"`, or `"none"`).
    pub status: String,
    /// Optional subscription or edition plan name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Entitled feature keys unlocked by this license.
    #[serde(default)]
    pub features: Vec<String>,
    /// Unix timestamp (seconds) until which software updates are included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates_until: Option<i64>,
    /// Unix timestamp (seconds) until which cloud features remain active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// Unix timestamp (seconds) of the last successful online license refresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refreshed_at: Option<i64>,
    /// Where the active license was loaded from (`"env"`, `"file"`, or `"none"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Redacted license identifier for display only (for example a prefix; never raw credentials).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_id: Option<String>,
    /// Preferred license verification network route (`"auto"`, `"global"`, or `"asia"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_route: Option<String>,
    /// True when the license is currently operating from cached offline validation.
    #[serde(default)]
    pub offline: bool,
}

/// Health check response.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub uptime_secs: u64,
    pub cpu_usage: f32,
    pub memory_usage: f32,
    pub components: Vec<ComponentHealth>,
    /// Optional backend capabilities active in this server instance.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Optional license status when the server enables license management.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<LicenseStatus>,
}

/// Component health status.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ComponentHealth {
    pub name: String,
    pub status: String,
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_check: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_duration_ms: Option<u64>,
    /// Filesystem capacity, present on `disk:` components only.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<crate::api::schemas::DiskUsage>)]
    pub disk: Option<crate::metrics::DiskUsage>,
}

// ============================================================================
// Utilities DTOs
// ============================================================================

/// Request to extract metadata from a URL.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct ExtractMetadataRequest {
    pub url: String,
}

/// Response from metadata extraction.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ExtractMetadataResponse {
    /// Detected platform name (e.g., "Twitch", "YouTube")
    pub platform: Option<String>,
    /// List of platform configurations that match the detected platform
    pub valid_platform_configs: Vec<PlatformConfigResponse>,
    /// Detected channel ID (if available)
    pub channel_id: Option<String>,
    /// Whether danmu can be collected for this URL. Without it, recording
    /// danmu collects nothing and the paired segment pipeline never runs.
    pub danmu_supported: bool,
}

/// Request to parse a URL and extract media info.
#[derive(Clone, Deserialize, utoipa::ToSchema)]
pub struct ParseUrlRequest {
    /// URL to parse
    pub url: String,
    /// Optional cookies for authentication
    pub cookies: Option<String>,
    /// Explicit accessible profile; mutually exclusive with raw cookies.
    pub credential_id: Option<String>,
    /// Optional custom HTTP headers (e.g. Referer, User-Agent) for direct FLV/HLS URLs.
    #[serde(default)]
    pub headers: Option<std::collections::BTreeMap<String, String>>,
    /// Optional format hint (`auto`, `flv`, or `hls`) for direct FLV/HLS URLs.
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub format: Option<srec_core::domain::direct_download::DirectStreamFormat>,
}

/// Managed sources return safe playback metadata; legacy sources return media info.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ParseUrlResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playback: Option<crate::api::playback_context::ManagedPlayback>,
    /// Whether extraction was successful
    pub success: bool,
    /// Whether the stream is currently live
    pub is_live: bool,
    /// Legacy media info; absent for managed playback.
    pub media_info: Option<serde_json::Value>,
    /// Error message if extraction failed
    pub error: Option<String>,
    /// Opens `/api/parse/danmu/ws` for this stream's live chat. Present only
    /// for a live stream whose platform has chat; bound to the caller.
    pub danmu_handle: Option<String>,
}

impl ParseUrlResponse {
    /// A failed parse carrying only `message`.
    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            playback: None,
            success: false,
            is_live: false,
            media_info: None,
            error: Some(message.into()),
            danmu_handle: None,
        }
    }
}

/// Safe display metadata extracted from a URL without resolving streams or
/// registering playback or danmu handles.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ParseMetadataResponse {
    /// Whether extraction was successful
    pub success: bool,
    /// Whether the stream is currently live
    pub is_live: bool,
    /// Stream or room title, if available
    pub title: Option<String>,
    /// Streamer or channel display name, if available
    pub artist: Option<String>,
    /// Streamer avatar or profile image URL, if available
    pub artist_url: Option<String>,
    /// Stream cover image URL, if available
    pub cover_url: Option<String>,
    /// Error message if extraction failed
    pub error: Option<String>,
}

impl ParseMetadataResponse {
    /// Safe display metadata from an extractor's [`platforms_parser::media::MediaInfo`].
    ///
    /// Whitespace-only fields collapse to `None`; headers, cookies, extras
    /// and streams are never included.
    pub fn from_media_info(media: platforms_parser::media::MediaInfo) -> Self {
        fn non_blank(value: String) -> Option<String> {
            (!value.trim().is_empty()).then_some(value)
        }
        Self {
            success: true,
            is_live: media.is_live,
            title: non_blank(media.title),
            artist: non_blank(media.artist),
            artist_url: media.artist_url.and_then(non_blank),
            cover_url: media.cover_url.and_then(non_blank),
            error: None,
        }
    }

    /// A failed metadata parse carrying only `message`.
    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            success: false,
            is_live: false,
            title: None,
            artist: None,
            artist_url: None,
            cover_url: None,
            error: Some(message.into()),
        }
    }
}

/// Request to resolve the true URL for a stream.
///
/// Managed sources resolve every stream during parse and never use this route.
#[derive(Clone, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ResolveUrlRequest {
    /// The page URL (needed to create the extractor)
    pub url: String,
    /// The stream info object (as JSON) containing the stream to resolve
    pub stream_info: serde_json::Value,
    /// Optional cookies
    pub cookies: Option<String>,
}

/// Response with the resolved stream info.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ResolveUrlResponse {
    /// Whether resolution was successful
    pub success: bool,
    /// The updated stream info object (as JSON)
    pub stream_info: Option<serde_json::Value>,
    /// Error message if resolution failed
    pub error: Option<String>,
}

impl ResolveUrlResponse {
    /// A failed resolution carrying only `message`.
    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            success: false,
            stream_info: None,
            error: Some(message.into()),
        }
    }
}

// ============================================================================
// Filter DTOs
// ============================================================================

/// Filter response.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct FilterResponse {
    pub id: String,
    pub streamer_id: String,
    pub filter_type: String,
    pub config: serde_json::Value,
}

/// Request to create a new filter.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct CreateFilterRequest {
    pub streamer_id: String,
    pub filter_type: String,
    pub config: serde_json::Value,
}

/// Request to update a filter.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct UpdateFilterRequest {
    pub filter_type: Option<String>,
    pub config: Option<serde_json::Value>,
}
