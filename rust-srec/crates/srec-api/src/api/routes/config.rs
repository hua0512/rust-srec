//! Configuration routes.

use axum::{
    Json, Router,
    extract::{FromRef, State},
    http::StatusCode,
    routing::{get, patch, post, put},
};
use tracing::debug;

use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::{ApiJson, ApiPath};
use crate::api::models::{GlobalConfigResponse, PlatformConfigResponse, UpdateGlobalConfigRequest};
use crate::api::server::AppState;
use crate::database::models::job::DagPipelineDefinition;
use crate::database::models::{GlobalConfigDbModel, PlatformConfigDbModel, RetentionDays};
use srec_core::domain::step_routes::PIPELINE_FIELDS;

#[derive(Clone)]
pub struct ConfigRouteState {
    config_service: std::sync::Arc<
        crate::config::ConfigService<
            crate::database::repositories::config::SqlxConfigRepository,
            crate::database::repositories::streamer::SqlxStreamerRepository,
        >,
    >,
}

type ConfigServiceHandle = crate::config::ConfigService<
    crate::database::repositories::config::SqlxConfigRepository,
    crate::database::repositories::streamer::SqlxStreamerRepository,
>;

impl FromRef<AppState> for ConfigRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            config_service: state.config_service.clone(),
        }
    }
}

/// Helper trait for apply_updates macro to handle Option wrapping/unwrapping
trait ApplyUpdate<Source> {
    fn apply_update(&mut self, source: Source);
}

// For required fields (T), we update only if the source (Option<T>) is Some.
impl<T> ApplyUpdate<Option<T>> for T {
    fn apply_update(&mut self, source: Option<T>) {
        if let Some(v) = source {
            *self = v;
        }
    }
}

// For optional fields (Option<T>), we always update (overwriting with Some or None).
impl<T> ApplyUpdate<Option<T>> for Option<T> {
    fn apply_update(&mut self, source: Option<T>) {
        *self = source;
    }
}

/// Helper macro to apply optional updates from requests.
macro_rules! apply_updates {
    // Record each supplied field name for the global configuration update log.
    ($target:ident, $source:ident, $tracker:ident; [
        $( $field:ident $(: $transform:expr)? ),* $(,)?
    ]) => {
        $(
            if let Some(val) = $source.$field {
                let result = apply_updates!(@val val, $($transform)?);
                $target.$field.apply_update(result);
                $tracker.push(stringify!($field));
            }
        )*
    };

    // Helper to handle optional transform
    (@val $val:ident, $transform:expr) => { ($transform)($val) };
    (@val $val:ident,) => { $val };
}

pub(super) fn validate_retention_days(field: &'static str, days: i64) -> ApiResult<()> {
    RetentionDays::try_from(days)
        .map(|_| ())
        .map_err(|_| ApiError::bad_request(format!("{field} must be between 0 and {}", i32::MAX)))
}

fn validate_optional_retention_days(
    field: &'static str,
    value: Option<&serde_json::Value>,
) -> ApiResult<()> {
    let Some(value) = value else {
        return Ok(());
    };
    let Some(days) = value.as_i64() else {
        return Err(ApiError::bad_request(format!("{field} must be an integer")));
    };
    validate_retention_days(field, days)
}

fn validate_global_config_request(request: &UpdateGlobalConfigRequest) -> ApiResult<()> {
    // Zero disables recording limits/retention or selects automatic CPU/IO concurrency.
    // Timeouts and probe/freshness intervals retain their existing clamps below.
    macro_rules! integers {
        ($($field:ident: ($min:expr, $max:expr)),+ $(,)?) => {
            $(if let Some(value) = &request.$field {
                let number = value.as_i64().ok_or_else(|| ApiError::bad_request(
                    concat!(stringify!($field), " must be a signed 64-bit integer"),
                ))?;
                if !($min..=$max).contains(&number) {
                    return Err(ApiError::bad_request(format!(
                        "{} must be between {} and {}", stringify!($field), $min, $max,
                    )));
                }
            })+
        };
    }
    integers! {
        min_segment_size_bytes: (0, i64::MAX),
        max_download_duration_secs: (0, i64::MAX),
        max_part_size_bytes: (0, i64::MAX),
        max_concurrent_downloads: (1, i64::from(i32::MAX)),
        max_concurrent_uploads: (1, i64::from(i32::MAX)),
        max_concurrent_cpu_jobs: (0, i64::from(i32::MAX)),
        max_concurrent_io_jobs: (0, i64::from(i32::MAX)),
        streamer_check_delay_ms: (1, crate::config::MAX_CHECK_DELAY_MS as i64),
        offline_check_delay_ms: (1, crate::config::MAX_CHECK_DELAY_MS as i64),
        offline_check_count: (1, i64::from(i32::MAX)),
        pipeline_cpu_job_timeout_secs: (i64::MIN, i64::MAX),
        pipeline_io_job_timeout_secs: (i64::MIN, i64::MAX),
        pipeline_execute_timeout_secs: (i64::MIN, i64::MAX),
        queue_freshness_threshold_ms: (i64::MIN, i64::MAX),
        gpu_health_probe_interval_secs: (i64::MIN, i64::MAX),
    }
    validate_optional_retention_days(
        "job_history_retention_days",
        request.job_history_retention_days.as_ref(),
    )?;
    validate_optional_retention_days(
        "notification_event_log_retention_days",
        request.notification_event_log_retention_days.as_ref(),
    )?;
    validate_optional_retention_days(
        "output_retention_days",
        request.output_retention_days.as_ref(),
    )?;
    // The GPU monitor constructs an Instant directly, unlike pipeline timeouts,
    // whose timer API handles durations beyond the host's representable range.
    if let Some(seconds) = request
        .gpu_health_probe_interval_secs
        .as_ref()
        .and_then(serde_json::Value::as_i64)
        && std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(
                seconds.max(1).unsigned_abs(),
            ))
            .is_none()
    {
        return Err(ApiError::bad_request(
            "gpu_health_probe_interval_secs exceeds the supported timer range",
        ));
    }

    macro_rules! typed_fields {
        ($predicate:ident, $description:literal; $($field:ident),+ $(,)?) => {
            $(if let Some(value) = &request.$field
                && !value.$predicate()
            {
                return Err(ApiError::bad_request(concat!(
                    stringify!($field), " must be ", $description,
                )));
            })+
        };
    }
    typed_fields!(is_string, "a string";
        output_folder, output_filename_template, output_file_format,
        default_download_engine, default_extractor, pipeline,
        session_complete_pipeline, paired_segment_pipeline,
    );
    typed_fields!(is_boolean, "a boolean";
        record_danmu, auto_thumbnail, stream_proxy_allow_private_targets,
    );
    if let Some(value) = &request.public_url {
        match value {
            serde_json::Value::Null => {}
            serde_json::Value::String(text) => {
                srec_core::utils::url::normalize_public_url(text).map_err(ApiError::bad_request)?;
            }
            _ => {
                return Err(ApiError::bad_request("public_url must be a string or null"));
            }
        }
    }
    reject_proxy_config(request.proxy_config.as_ref())?;
    Ok(())
}

/// Refuses cookies on a platform or template with `COOKIES_REPLACED`:
/// accounts are credential profiles that scopes select. The request types
/// accept unknown fields, so the field is checked explicitly rather than
/// silently dropped. A null or blank value asks for no cookies and is
/// accepted.
pub(crate) fn reject_cookies(value: Option<&serde_json::Value>) -> ApiResult<()> {
    let carries = match value {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::String(text)) => !text.trim().is_empty(),
        Some(_) => true,
    };
    if carries {
        return Err(ApiError::new(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "COOKIES_REPLACED",
            "cookies are not accepted here; save the account as a credential profile and select it with credential_selection instead",
        ));
    }
    Ok(())
}

/// Refuses a non-null `proxy_config` with `PROXY_CONFIG_REPLACED`: scopes
/// choose a `proxy_route`. The request types accept unknown fields, so the
/// field is checked explicitly rather than silently dropped.
pub(crate) fn reject_proxy_config(value: Option<&serde_json::Value>) -> ApiResult<()> {
    if value.is_some_and(|value| !value.is_null()) {
        return Err(crate::proxies::ProxyError::ConfigReplaced.into());
    }
    Ok(())
}

/// The pipelines of one scope: the field each is set under and its document.
pub(super) type ScopePipelines = Vec<(String, serde_json::Value)>;

/// The pipelines a scope keeps in its own columns, in the order of
/// [`PIPELINE_FIELDS`]. Text that is not JSON holds no pipeline.
pub(super) fn column_pipelines(columns: [Option<&str>; 3]) -> ScopePipelines {
    PIPELINE_FIELDS
        .into_iter()
        .zip(columns)
        .filter_map(|(field, text)| Some((field.to_owned(), serde_json::from_str(text?).ok()?)))
        .collect()
}

/// The pipelines a configuration document keeps under [`PIPELINE_FIELDS`].
/// `path` prefixes their names in errors.
pub(super) fn document_pipelines(path: &str, document: &serde_json::Value) -> ScopePipelines {
    PIPELINE_FIELDS
        .into_iter()
        .filter_map(|field| Some((format!("{path}{field}"), document.get(field)?.clone())))
        .collect()
}

/// Refuses a pipeline that could never run: one whose steps wait for each
/// other in a loop, or for a step that is missing. A pipeline `stored`
/// already holds is not checked, so a scope with such a pipeline keeps
/// accepting changes to its other settings.
pub(super) fn check_pipelines(
    requested: &ScopePipelines,
    stored: &ScopePipelines,
) -> ApiResult<()> {
    for pipeline in requested {
        let (field, document) = pipeline;
        if document.is_null() || stored.contains(pipeline) {
            continue;
        }
        let definition: DagPipelineDefinition = serde_json::from_value(document.clone())
            .map_err(|error| ApiError::validation(format!("Invalid {field}: {error}")))?;
        definition
            .validate_setting()
            .map_err(|error| ApiError::validation(format!("Invalid {field}: {error}")))?;
    }
    Ok(())
}

fn platform_i64(field: &'static str, value: Option<u64>) -> ApiResult<Option<i64>> {
    value
        .map(|value| {
            i64::try_from(value)
                .map_err(|_| ApiError::bad_request(format!("{field} must be at most {}", i64::MAX)))
        })
        .transpose()
}

/// Create the config router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/global", get(get_global_config))
        .route("/global", patch(update_global_config))
        .route("/platforms", get(list_platform_configs))
        .route("/platforms/{id}", get(get_platform_config))
        .route("/platforms/{id}", put(replace_platform_config))
        .route("/platforms/bigo/notifications", get(get_bigo_notifications))
        .route(
            "/platforms/bigo/notifications/reconnect",
            post(reconnect_bigo_notifications),
        )
}

/// Map GlobalConfigDbModel and the global route to GlobalConfigResponse.
fn map_global_config_to_response(
    config: GlobalConfigDbModel,
    proxy_route: crate::proxies::ProxyRoute,
) -> ApiResult<GlobalConfigResponse> {
    let output_retention_days = RetentionDays::try_from(config.output_retention_days)
        .map_err(|_| ApiError::internal("Stored output retention configuration is invalid"))?
        .as_u32();
    let job_history_retention_days = RetentionDays::try_from(config.job_history_retention_days)
        .map_err(|_| ApiError::internal("Stored job retention configuration is invalid"))?
        .as_u32();
    let notification_event_log_retention_days =
        RetentionDays::try_from(config.notification_event_log_retention_days)
            .map_err(|_| {
                ApiError::internal("Stored notification retention configuration is invalid")
            })?
            .as_u32();

    Ok(GlobalConfigResponse {
        output_folder: config.output_folder,
        output_filename_template: config.output_filename_template,
        output_file_format: config.output_file_format,
        min_segment_size_bytes: config.min_segment_size_bytes as u64,
        max_download_duration_secs: config.max_download_duration_secs as u64,
        max_part_size_bytes: config.max_part_size_bytes as u64,
        max_concurrent_downloads: config.max_concurrent_downloads as u32,
        max_concurrent_uploads: config.max_concurrent_uploads as u32,
        max_concurrent_cpu_jobs: config.max_concurrent_cpu_jobs as u32,
        max_concurrent_io_jobs: config.max_concurrent_io_jobs as u32,
        streamer_check_delay_ms: config.streamer_check_delay_ms as u64,
        proxy_route,
        offline_check_delay_ms: config.offline_check_delay_ms as u64,
        offline_check_count: config.offline_check_count as u32,
        default_download_engine: config.default_download_engine,
        default_extractor: config.default_extractor,
        record_danmu: config.record_danmu,
        danmu_statistics: config.danmu_statistics,
        job_history_retention_days,
        notification_event_log_retention_days,
        output_retention_days,
        output_retention_delete_files: config.output_retention_delete_files,
        pipeline: config.pipeline,
        session_complete_pipeline: config.session_complete_pipeline,
        paired_segment_pipeline: config.paired_segment_pipeline,
        log_filter_directive: config.log_filter_directive,
        auto_thumbnail: config.auto_thumbnail,

        pipeline_cpu_job_timeout_secs: config.pipeline_cpu_job_timeout_secs.max(0) as u64,
        pipeline_io_job_timeout_secs: config.pipeline_io_job_timeout_secs.max(0) as u64,
        pipeline_execute_timeout_secs: config.pipeline_execute_timeout_secs.max(0) as u64,
        queue_freshness_threshold_ms: config.queue_freshness_threshold_ms.max(0) as u64,
        gpu_health_probe_interval_secs: config.gpu_health_probe_interval_secs.max(0) as u64,
        stream_proxy_allow_private_targets: config.stream_proxy_allow_private_targets,
        public_url: config.public_url,
    })
}

/// Validate optional monitoring overrides on platform and template payloads.
/// Mirrors the server-side bounds enforced by [`crate::config::MergedConfigBuilder`].
pub(super) fn check_monitoring_overrides(
    streamer_check_delay_ms: Option<i64>,
    offline_check_count: Option<i32>,
    offline_check_delay_ms: Option<i64>,
) -> Result<(), &'static str> {
    let min_delay = crate::config::MIN_OVERRIDE_CHECK_DELAY_MS as i64;
    let max_delay = crate::config::MAX_CHECK_DELAY_MS as i64;
    if let Some(d) = streamer_check_delay_ms {
        if d < min_delay {
            return Err("streamer_check_delay_ms must be >= 1000");
        }
        if d > max_delay {
            return Err("streamer_check_delay_ms must be <= 2592000000");
        }
    }
    if offline_check_count.is_some_and(|c| c < crate::config::MIN_OFFLINE_CHECK_COUNT as i32) {
        return Err("offline_check_count must be >= 1");
    }
    if let Some(d) = offline_check_delay_ms {
        if d < min_delay {
            return Err("offline_check_delay_ms must be >= 1000");
        }
        if d > max_delay {
            return Err("offline_check_delay_ms must be <= 2592000000");
        }
    }
    Ok(())
}

#[utoipa::path(
    get,
    path = "/api/config/global",
    tag = "config",
    responses(
        (status = 200, description = "Global configuration", body = GlobalConfigResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_global_config(
    State(state): State<ConfigRouteState>,
) -> ApiResult<Json<GlobalConfigResponse>> {
    let config_service = &state.config_service;

    let config = config_service.get_global_config().await?;
    let route = config_service
        .proxy_route_of(&crate::database::repositories::proxies::RouteOwner::Global)
        .await?;

    Ok(Json(map_global_config_to_response(config, route)?))
}

#[utoipa::path(
    patch,
    path = "/api/config/global",
    tag = "config",
    request_body = UpdateGlobalConfigRequest,
    responses(
        (status = 200, description = "Configuration updated", body = GlobalConfigResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_global_config(
    State(state): State<ConfigRouteState>,
    ApiJson(request): ApiJson<UpdateGlobalConfigRequest>,
) -> ApiResult<Json<GlobalConfigResponse>> {
    validate_global_config_request(&request)?;

    let config_service = &state.config_service;

    // Only the field names are logged, via `updated_fields` after `apply_updates!` below.
    tracing::info!("Received request to update global configuration via API");

    // Get current config to apply partial updates
    let mut config = config_service.get_global_config().await?;

    check_pipelines(
        &column_pipelines([
            request
                .pipeline
                .as_ref()
                .and_then(serde_json::Value::as_str),
            request
                .session_complete_pipeline
                .as_ref()
                .and_then(serde_json::Value::as_str),
            request
                .paired_segment_pipeline
                .as_ref()
                .and_then(serde_json::Value::as_str),
        ]),
        &column_pipelines([
            config.pipeline.as_deref(),
            config.session_complete_pipeline.as_deref(),
            config.paired_segment_pipeline.as_deref(),
        ]),
    )?;

    let mut updated_fields: Vec<&'static str> = Vec::new();

    debug!(
        pipeline_before = ?config.pipeline,
        "Global config pipeline value BEFORE apply_updates"
    );

    apply_updates!(config, request, updated_fields; [
        output_folder: |v: serde_json::Value| v.as_str().map(String::from),
        output_filename_template: |v: serde_json::Value| v.as_str().map(String::from),
        output_file_format: |v: serde_json::Value| v.as_str().map(String::from),
        min_segment_size_bytes: |v: serde_json::Value| v.as_i64(),
        max_download_duration_secs: |v: serde_json::Value| v.as_i64(),
        max_part_size_bytes: |v: serde_json::Value| v.as_i64(),
        max_concurrent_downloads: |v: serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok()),
        max_concurrent_uploads: |v: serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok()),
        max_concurrent_cpu_jobs: |v: serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok()),
        max_concurrent_io_jobs: |v: serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok()),
        streamer_check_delay_ms: |v: serde_json::Value| v.as_i64(),
        offline_check_delay_ms: |v: serde_json::Value| v.as_i64(),
        offline_check_count: |v: serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok()),
        job_history_retention_days: |v: serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok()),
        notification_event_log_retention_days: |v: serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok()),
        output_retention_days: |v: serde_json::Value| v.as_i64().and_then(|n| i32::try_from(n).ok()),
        output_retention_delete_files: |v: bool| Some(v),
        default_download_engine: |v: serde_json::Value| v.as_str().map(String::from),
        // The request's Option<Value> treats JSON null like omission.
        default_extractor: |v: serde_json::Value| v.as_str().map(String::from),
        record_danmu: |v: serde_json::Value| v.as_bool(),
        // JSON-TEXT column: the object is stored verbatim and parsed at resolve
        // time, matching how the pipeline definitions are handled below. An object
        // is re-serialized; a string is taken as already-serialized JSON.
        danmu_statistics: |v: serde_json::Value| match v {
            serde_json::Value::Null => None,
            serde_json::Value::String(text) => Some(text),
            other => serde_json::to_string(&other).ok(),
        },
        pipeline: |v: serde_json::Value| v.as_str().map(String::from),
        session_complete_pipeline: |v: serde_json::Value| v.as_str().map(String::from),
        paired_segment_pipeline: |v: serde_json::Value| v.as_str().map(String::from),
        auto_thumbnail: |v: serde_json::Value| v.as_bool(),
        pipeline_cpu_job_timeout_secs: |v: serde_json::Value| v.as_i64().map(|n| n.max(1)),
        pipeline_io_job_timeout_secs: |v: serde_json::Value| v.as_i64().map(|n| n.max(1)),
        pipeline_execute_timeout_secs: |v: serde_json::Value| v.as_i64().map(|n| n.max(1)),
        // Queue-wait freshness threshold. Floor at 0 (treats `<= 0`
        // as "always refetch on a wait"); upper bound is left to
        // sanity rather than a hard cap.
        queue_freshness_threshold_ms: |v: serde_json::Value| v.as_i64().map(|n| n.max(0)),
        // GPU health probe cadence (seconds). Clamped to >= 1 because each
        // probe is a `nvidia-smi` fork+exec (~50–200 ms); sub-second polling
        // would waste CPU. The UI hint discourages going below 30 s.
        gpu_health_probe_interval_secs: |v: serde_json::Value| v.as_i64().map(|n| n.max(1)),
        stream_proxy_allow_private_targets: |v: serde_json::Value| v.as_bool(),
    ]);

    if let Some(value) = &request.public_url {
        config.public_url = match value {
            serde_json::Value::Null => None,
            serde_json::Value::String(text) => {
                srec_core::utils::url::normalize_public_url(text).map_err(ApiError::bad_request)?
            }
            _ => None,
        };
        updated_fields.push("public_url");
    }

    if request.proxy_route.is_some() {
        updated_fields.push("proxy_route");
    }
    debug!(
        pipeline_after = ?config.pipeline,
        updated_fields = ?updated_fields,
        "Global config pipeline value AFTER apply_updates"
    );

    let updated_fields_summary = if updated_fields.is_empty() {
        "none".to_string()
    } else {
        updated_fields.join(", ")
    };

    // Update config (cache invalidation is handled automatically by ConfigService)
    if let Err(e) = config_service
        .update_global_config_with_route(&config, request.proxy_route.as_ref())
        .await
    {
        tracing::error!(
            error = %e,
            updated_fields = %updated_fields_summary,
            "Failed to update global config via API"
        );
        return Err(ApiError::from(e));
    }

    tracing::info!(
        updated_fields = %updated_fields_summary,
        "Global configuration updated successfully via API"
    );
    // The write stores an engine's id where the request gave its name.
    let config = config_service.get_global_config().await?;
    let route = config_service
        .proxy_route_of(&crate::database::repositories::proxies::RouteOwner::Global)
        .await?;

    Ok(Json(map_global_config_to_response(config, route)?))
}

#[utoipa::path(
    get,
    path = "/api/config/platforms",
    tag = "config",
    responses(
        (status = 200, description = "List of platform configurations", body = Vec<PlatformConfigResponse>)
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_platform_configs(
    State(state): State<ConfigRouteState>,
) -> ApiResult<Json<Vec<PlatformConfigResponse>>> {
    let config_service = &state.config_service;

    let configs = config_service.list_platform_configs().await?;

    let selections = platform_selections(config_service).await?;
    let routes = config_service
        .proxy_routes_of_kind(
            &crate::database::repositories::proxies::RouteOwner::Platform(String::new()),
        )
        .await?;
    let responses = configs
        .into_iter()
        .map(|config| {
            let selection = selections.get(&config.id);
            let route = routes.get(&config.id).cloned().unwrap_or_default();
            PlatformConfigResponse::with_selection(config, selection, route)
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Json(responses))
}

#[utoipa::path(
    get,
    path = "/api/config/platforms/{id}",
    tag = "config",
    params(("id" = String, Path, description = "Platform config ID")),
    responses(
        (status = 200, description = "Platform configuration", body = PlatformConfigResponse),
        (status = 404, description = "Not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_platform_config(
    State(state): State<ConfigRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<PlatformConfigResponse>> {
    let config_service = &state.config_service;

    let config = config_service.get_platform_config(&id).await?;

    Ok(Json(platform_response(config_service, config).await?))
}

/// Bigo's live-notification listener and how each Bigo streamer is monitored.
#[utoipa::path(
    get,
    path = "/api/config/platforms/bigo/notifications",
    tag = "config",
    responses(
        (status = 200, description = "Bigo live-notification status", body = crate::api::schemas::BigoNotificationStatus)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_bigo_notifications(
    State(state): State<AppState>,
) -> Json<crate::monitor::BigoNotificationStatus> {
    Json(state.bigo_notifications.status())
}

/// Restarts Bigo's live-notification listener immediately, tearing down any
/// active or in-progress connection, clearing missed-notification fallback
/// state, and re-confirming subscriptions. Ignored when notifications are
/// disabled, lack a usable account, or are within the restart cooldown.
#[utoipa::path(
    post,
    path = "/api/config/platforms/bigo/notifications/reconnect",
    tag = "config",
    responses(
        (status = 204, description = "Bigo live-notification listener restart requested")
    ),
    security(("bearer_auth" = []))
)]
pub async fn reconnect_bigo_notifications(State(state): State<AppState>) -> StatusCode {
    state.bigo_notifications.reconnect();
    StatusCode::NO_CONTENT
}

/// Each platform's own stored account selection, by platform ID.
async fn platform_selections(
    config_service: &ConfigServiceHandle,
) -> ApiResult<std::collections::HashMap<String, crate::credentials::CredentialSelection>> {
    Ok(config_service
        .list_credential_selections()
        .await?
        .into_iter()
        .filter(|stored| {
            matches!(
                stored.owner,
                crate::credentials::CredentialOwner::Platform { .. }
            )
        })
        .map(|stored| (stored.platform_id, stored.selection))
        .collect())
}

/// The response for a platform with its stored account selection.
async fn platform_response(
    config_service: &ConfigServiceHandle,
    config: PlatformConfigDbModel,
) -> ApiResult<PlatformConfigResponse> {
    let selection = config_service
        .credential_selections_for(&crate::credentials::CredentialOwner::Platform {
            platform_id: config.id.clone(),
        })
        .await?
        .into_iter()
        .next()
        .map(|stored| stored.selection);
    let route = config_service
        .proxy_route_of(
            &crate::database::repositories::proxies::RouteOwner::Platform(config.id.clone()),
        )
        .await?;
    PlatformConfigResponse::with_selection(config, selection.as_ref(), route)
        .map_err(ApiError::from)
}

/// Names of the overrides carried by `request`, for logging.
///
/// `replace_platform_config` must not record the body itself:
/// `platform_specific_config` can hold secrets such as room passwords.
fn platform_config_fields_present(request: &PlatformConfigResponse) -> Vec<&'static str> {
    macro_rules! present {
        ($($field:ident),+ $(,)?) => {
            [$((stringify!($field), request.$field.is_some())),+]
                .into_iter()
                .filter_map(|(name, is_set)| is_set.then_some(name))
                .collect()
        };
    }

    present!(
        record_danmu,
        danmu_statistics,
        platform_specific_config,
        proxy_route,
        output_folder,
        output_filename_template,
        download_engine,
        extractor,
        stream_selection_config,
        output_file_format,
        min_segment_size_bytes,
        max_download_duration_secs,
        max_part_size_bytes,
        download_retry_policy,
        pipeline,
        session_complete_pipeline,
        paired_segment_pipeline,
        streamer_check_delay_ms,
        offline_check_count,
        offline_check_delay_ms,
    )
}

#[utoipa::path(
    put,
    path = "/api/config/platforms/{id}",
    tag = "config",
    params(("id" = String, Path, description = "Platform config ID")),
    request_body = PlatformConfigResponse,
    responses(
        (status = 200, description = "Platform configuration updated", body = PlatformConfigResponse),
        (status = 400, description = "Bad request", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn replace_platform_config(
    State(state): State<ConfigRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(request): ApiJson<PlatformConfigResponse>,
) -> ApiResult<Json<PlatformConfigResponse>> {
    tracing::info!(
        platform_id = %id,
        fields = %platform_config_fields_present(&request).join(", "),
        "Received request to replace platform configuration"
    );

    if request.id != id {
        return Err(ApiError::bad_request("Path ID does not match body ID"));
    }
    reject_proxy_config(request.proxy_config.as_ref())?;
    reject_cookies(request.cookies.as_ref())?;

    let config_service = &state.config_service;
    let stored = config_service.get_platform_config(&id).await?;
    if request.name != stored.platform_name {
        return Err(ApiError::bad_request("Platform name cannot be changed"));
    }

    let streamer_check_delay_ms =
        platform_i64("streamer_check_delay_ms", request.streamer_check_delay_ms)?;
    let offline_check_count = request
        .offline_check_count
        .map(|value| {
            i32::try_from(value).map_err(|_| {
                ApiError::bad_request(format!("offline_check_count must be at most {}", i32::MAX))
            })
        })
        .transpose()?;
    let offline_check_delay_ms =
        platform_i64("offline_check_delay_ms", request.offline_check_delay_ms)?;
    check_monitoring_overrides(
        streamer_check_delay_ms,
        offline_check_count,
        offline_check_delay_ms,
    )
    .map_err(ApiError::bad_request)?;

    check_pipelines(
        &column_pipelines([
            request.pipeline.as_deref(),
            request.session_complete_pipeline.as_deref(),
            request.paired_segment_pipeline.as_deref(),
        ]),
        &column_pipelines([
            stored.pipeline.as_deref(),
            stored.session_complete_pipeline.as_deref(),
            stored.paired_segment_pipeline.as_deref(),
        ]),
    )?;

    // Build the full config model from request
    let config = PlatformConfigDbModel {
        id: request.id,
        platform_name: stored.platform_name,
        streamer_check_delay_ms,
        record_danmu: request.record_danmu,
        danmu_statistics: request.danmu_statistics,
        platform_specific_config: request.platform_specific_config,
        output_folder: request.output_folder,
        output_filename_template: request.output_filename_template,
        download_engine: request.download_engine,
        extractor: request.extractor,
        stream_selection_config: request.stream_selection_config,
        output_file_format: request.output_file_format,
        min_segment_size_bytes: platform_i64(
            "min_segment_size_bytes",
            request.min_segment_size_bytes,
        )?,
        max_download_duration_secs: platform_i64(
            "max_download_duration_secs",
            request.max_download_duration_secs,
        )?,
        max_part_size_bytes: platform_i64("max_part_size_bytes", request.max_part_size_bytes)?,
        download_retry_policy: request.download_retry_policy,
        pipeline: request.pipeline,
        session_complete_pipeline: request.session_complete_pipeline,
        paired_segment_pipeline: request.paired_segment_pipeline,
        offline_check_count,
        offline_check_delay_ms,
    };

    // An omitted selection keeps the stored one.
    let selection = request
        .credential_selection
        .as_deref()
        .map(|raw| {
            serde_json::from_str(raw)
                .map_err(|_| srec_core::CoreError::validation("invalid credential selection"))
                .and_then(crate::credentials::CredentialSelection::from_value)
        })
        .transpose()?;

    // Replace config
    if let Err(e) = config_service
        .update_platform_config_scoped(&config, selection.as_ref(), request.proxy_route.as_ref())
        .await
    {
        tracing::error!(
            platform_id = %id,
            error = %e,
            "Failed to replace platform config"
        );
        return Err(ApiError::from(e));
    }

    tracing::info!(
        platform_id = %id,
        "Platform configuration replaced successfully"
    );

    // The write stores an engine's id where the request gave its name.
    let config = config_service.get_platform_config(&id).await?;
    Ok(Json(platform_response(config_service, config).await?))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::extract::State;
    use axum::http::StatusCode;

    use super::super::engines::{self, EngineRouteState, UpdateEngineRequest};
    use super::super::templates::{self, CloneTemplateRequest, TemplateRouteState};
    use super::{ConfigRouteState, get_platform_config};
    use crate::api::error::ApiError;
    use crate::api::extract::{ApiJson, ApiPath};
    use crate::config::{ConfigEventBroadcaster, ConfigService};
    use crate::database;
    use crate::database::repositories::{SqlxConfigRepository, SqlxStreamerRepository};

    /// The platform, engine and template routes answer a missing row with
    /// 404, and a database error with 500 and a generic message, even when
    /// the error's text says "not found".
    #[tokio::test]
    async fn config_routes_distinguish_typed_not_found_from_database_error_text() {
        const TABLES: [&str; 3] = ["platform_config", "engine_configuration", "template_config"];
        let pool = database::init_pool_with_size("sqlite::memory:", 1)
            .await
            .unwrap();
        for table in TABLES {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "CREATE TABLE {table} (id TEXT)"
            )))
            .execute(&pool)
            .await
            .unwrap();
        }
        let streamers = Arc::new(SqlxStreamerRepository::new(pool.clone(), pool.clone()));
        let config_service = Arc::new(ConfigService::new(
            Arc::new(SqlxConfigRepository::new(pool.clone(), pool.clone())),
            streamers.clone(),
        ));
        let config = ConfigRouteState {
            config_service: config_service.clone(),
        };
        let engine = EngineRouteState {
            config_service: config_service.clone(),
        };
        let template = TemplateRouteState {
            config_service,
            streamer_manager: Arc::new(crate::streamer::StreamerManager::new(
                streamers,
                ConfigEventBroadcaster::new(),
            )),
        };
        let missing = || ApiPath("missing".to_string());

        for status in [StatusCode::NOT_FOUND, StatusCode::INTERNAL_SERVER_ERROR] {
            let errors: [ApiError; 9] = [
                get_platform_config(State(config.clone()), missing())
                    .await
                    .unwrap_err(),
                engines::get_engine(State(engine.clone()), missing())
                    .await
                    .unwrap_err(),
                engines::update_engine(
                    State(engine.clone()),
                    missing(),
                    ApiJson(UpdateEngineRequest {
                        name: None,
                        engine_type: None,
                        config: None,
                    }),
                )
                .await
                .unwrap_err(),
                engines::delete_engine(State(engine.clone()), missing())
                    .await
                    .unwrap_err(),
                engines::test_engine(State(engine.clone()), missing())
                    .await
                    .unwrap_err(),
                templates::get_template(State(template.clone()), missing())
                    .await
                    .unwrap_err(),
                templates::update_template(
                    State(template.clone()),
                    missing(),
                    ApiJson(serde_json::from_value(serde_json::json!({})).unwrap()),
                )
                .await
                .unwrap_err(),
                templates::delete_template(State(template.clone()), missing())
                    .await
                    .unwrap_err(),
                templates::clone_template(
                    State(template.clone()),
                    missing(),
                    ApiJson(CloneTemplateRequest {
                        new_name: "cloned".to_string(),
                    }),
                )
                .await
                .unwrap_err(),
            ];
            for (index, error) in errors.into_iter().enumerate() {
                assert_eq!(error.status, status, "handler {index}: {}", error.message);
                if status == StatusCode::INTERNAL_SERVER_ERROR {
                    assert_eq!(error.message, "Database error occurred", "handler {index}");
                }
            }
            if status == StatusCode::NOT_FOUND {
                for table in TABLES {
                    sqlx::query(sqlx::AssertSqlSafe(format!("DROP TABLE {table}")))
                        .execute(&pool)
                        .await
                        .unwrap();
                    sqlx::query(sqlx::AssertSqlSafe(format!(
                        "CREATE VIEW {table} AS SELECT * FROM \"not found\""
                    )))
                    .execute(&pool)
                    .await
                    .unwrap();
                }
            }
        }
        pool.close().await;
    }
}
