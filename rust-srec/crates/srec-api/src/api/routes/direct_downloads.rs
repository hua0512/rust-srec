//! One-shot direct FLV / HLS (M3U8) download routes.
//!
//! Provides REST management endpoints, a real-time JSON WebSocket event stream,
//! and authenticated output file playback/download endpoints.

use std::collections::BTreeMap;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::{
        FromRef, Request, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{
            CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_SECURITY_POLICY, X_CONTENT_TYPE_OPTIONS,
        },
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures::{SinkExt, StreamExt};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use srec_core::domain::direct_download::{
    DirectDownloadStatus, DirectStreamFormat, MAX_DIRECT_DOWNLOAD_BATCH, ResolvedStreamFormat,
};
use srec_core::domain::proxy::ProxyRoute;
use tokio::sync::broadcast;
use tower_http::services::ServeFile;
use tracing::{debug, warn};
use utoipa::{IntoParams, ToSchema};

use crate::api::auth_request::{AccessPolicy, authorize_request, run_authenticated_session};
use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::{ApiJson, ApiPath, ApiQuery};
use crate::api::models::{PaginatedResponse, PaginationParams};
use crate::api::server::AppState;
use crate::database::models::direct_download::DirectDownloadFilters;
use crate::direct_download::{
    CreateDirectDownloadInput, DirectDownloadStats, DirectDownloadView, DirectHlsVariant,
    DirectStreamProbeResult, RetryDirectDownloadInput,
};

const WS_HEARTBEAT_INTERVAL_SECS: u64 = 30;

#[derive(Clone)]
pub struct DirectDownloadRouteState {
    auth_service: Option<std::sync::Arc<crate::api::auth_service::AuthService>>,
    service: std::sync::Arc<crate::direct_download::DirectDownloadService>,
}

impl FromRef<AppState> for DirectDownloadRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            auth_service: state.auth_service.clone(),
            service: state.direct_downloads.clone(),
        }
    }
}

/// Protected REST router for `/api/direct-downloads`.
///
/// Mounted behind [`crate::api::middleware::AuthLayer`] so unauthenticated
/// callers receive `401 UNAUTHORIZED` before request extractors run, and
/// read-only API keys receive `403 API_KEY_READ_ONLY`.
pub fn protected_router() -> Router<AppState> {
    Router::new()
        .route("/", post(create_direct_download).get(list_direct_downloads))
        .route("/batch", post(create_direct_downloads_batch))
        .route("/probe", post(probe_direct_download))
        .route("/stats", get(get_direct_download_stats))
        .route(
            "/{id}",
            get(get_direct_download).delete(delete_direct_download),
        )
        .route("/{id}/cancel", post(cancel_direct_download))
        .route("/{id}/retry", post(retry_direct_download))
}

/// Query-token / header authenticated routes for `/api/direct-downloads`
/// (WebSocket upgrades and direct file playback/download links).
pub fn query_auth_router() -> Router<AppState> {
    Router::new()
        .route("/ws", get(direct_downloads_ws))
        .route("/{id}/files/{index}", get(get_direct_download_file))
}

// ============================================================================
// Request / Response DTOs
// ============================================================================

/// Request to create and immediately start a direct FLV/HLS download.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateDirectDownloadRequest {
    /// Direct FLV or HLS (M3U8) stream URL (`http://` or `https://`).
    pub url: String,
    /// Optional display name; defaults to a name derived from the URL.
    pub name: Option<String>,
    /// Stream format: `"auto"` (default), `"flv"`, or `"hls"`.
    #[serde(default)]
    #[schema(value_type = String, example = "auto")]
    pub format: DirectStreamFormat,
    /// Optional custom HTTP headers (`Referer`, `User-Agent`, `Cookie`, etc.).
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Outbound proxy route (`inherit` uses the global proxy setting).
    #[serde(default)]
    #[schema(value_type = crate::api::schemas::ProxyRoute)]
    pub proxy_route: ProxyRoute,
    /// Optional engine ID (`default-mesio`, `default-ffmpeg`, or a custom Mesio/FFmpeg engine).
    pub engine_id: Option<String>,
    /// Optional output directory; defaults to the global output folder.
    pub output_dir: Option<String>,
    /// Optional output filename stem (without extension).
    pub output_filename: Option<String>,
    /// Optional container extension override (used by FFmpeg, e.g. `"mp4"`, `"flv"`, `"ts"`).
    pub output_format: Option<String>,
    /// Optional maximum segment duration in seconds (`0` = no limit).
    #[serde(default)]
    pub max_segment_duration_secs: u64,
    /// Optional maximum segment size in bytes (`0` = no limit).
    #[serde(default)]
    pub max_segment_size_bytes: u64,
    /// Optional pipeline preset ID or name to run once the download completes.
    pub pipeline_preset_id: Option<String>,
}

/// Request to create multiple direct downloads sharing optional defaults.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchCreateDirectDownloadRequest {
    /// Individual download items to start (max 50).
    pub items: Vec<CreateDirectDownloadRequest>,
}

/// Per-item outcome for a batch direct-download creation request.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BatchDirectDownloadItemResult {
    pub url: String,
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<DirectDownloadResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Summary of a batch direct-download creation request.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BatchCreateDirectDownloadResponse {
    pub requested: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub results: Vec<BatchDirectDownloadItemResult>,
}

/// Request to probe a direct FLV/HLS stream URL without downloading it.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProbeDirectDownloadRequest {
    pub url: String,
    #[serde(default)]
    #[schema(value_type = String, example = "auto")]
    pub format: DirectStreamFormat,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    #[schema(value_type = crate::api::schemas::ProxyRoute)]
    pub proxy_route: ProxyRoute,
}

/// Selectable variant advertised by an HLS master playlist.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DirectHlsVariantResponse {
    pub url: String,
    pub bandwidth: u64,
    pub resolution: Option<String>,
    pub codecs: Option<String>,
    pub frame_rate: Option<f64>,
}

impl From<DirectHlsVariant> for DirectHlsVariantResponse {
    fn from(v: DirectHlsVariant) -> Self {
        Self {
            url: v.url,
            bandwidth: v.bandwidth,
            resolution: v.resolution,
            codecs: v.codecs,
            frame_rate: v.frame_rate,
        }
    }
}

/// Probe result for a direct FLV/HLS stream URL.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProbeDirectDownloadResponse {
    pub final_url: String,
    #[schema(value_type = String)]
    pub format: ResolvedStreamFormat,
    pub is_live: Option<bool>,
    pub content_type: Option<String>,
    pub content_length: Option<u64>,
    pub suggested_name: String,
    pub variants: Vec<DirectHlsVariantResponse>,
}

impl From<DirectStreamProbeResult> for ProbeDirectDownloadResponse {
    fn from(r: DirectStreamProbeResult) -> Self {
        Self {
            final_url: r.final_url,
            format: r.format,
            is_live: r.is_live,
            content_type: r.content_type,
            content_length: r.content_length,
            suggested_name: r.suggested_name,
            variants: r.variants.into_iter().map(Into::into).collect(),
        }
    }
}

/// Optional overrides when retrying a failed or cancelled direct download.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RetryDirectDownloadRequest {
    /// Updated URL (for example when a signed CDN token expired).
    pub url: Option<String>,
    /// Updated stream format (`"auto"`, `"flv"`, or `"hls"`).
    #[schema(value_type = Option<String>)]
    pub format: Option<DirectStreamFormat>,
    /// Replacement custom HTTP headers map.
    pub headers: Option<BTreeMap<String, String>>,
    /// Updated outbound proxy route (omit to keep the saved proxy route).
    #[schema(value_type = Option<crate::api::schemas::ProxyRoute>)]
    pub proxy_route: Option<ProxyRoute>,
    /// Updated engine ID (set to `null` or empty string to reset to default Mesio).
    #[serde(
        default,
        deserialize_with = "crate::utils::json::deserialize_field_present_nullable"
    )]
    pub engine_id: Option<Option<String>>,
}

/// Query filters for `GET /api/direct-downloads`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DirectDownloadFilterParams {
    /// Filter by status (`PENDING`, `DOWNLOADING`, `COMPLETED`, `FAILED`, `CANCELLED`).
    pub status: Option<String>,
    /// Case-insensitive substring filter over name, URL, or ID.
    pub search: Option<String>,
}

/// Query parameters for `DELETE /api/direct-downloads/{id}`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeleteDirectDownloadParams {
    /// When true, delete finalized output files from disk before removing the row.
    #[serde(default)]
    pub delete_files: bool,
}

/// Query parameters for `GET /api/direct-downloads/{id}/files/{index}`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DirectDownloadFileQuery {
    /// Session JWT or full-access API key fallback when `Authorization` header is absent.
    pub token: Option<String>,
    /// Set to `1` or `true` to receive the file as a browser download attachment.
    pub download: Option<String>,
}

impl DirectDownloadFileQuery {
    fn wants_attachment(&self) -> bool {
        self.download.as_deref().is_some_and(|value| {
            value.eq_ignore_ascii_case("1") || value.eq_ignore_ascii_case("true")
        })
    }
}

#[derive(Debug, Deserialize)]
pub struct DirectDownloadWsParams {
    pub token: Option<String>,
}

/// One output file produced by a direct download, with its safe index and filename.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DirectDownloadFileResponse {
    pub index: usize,
    pub path: String,
    pub filename: String,
}

/// Direct download representation returned by REST endpoints.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DirectDownloadResponse {
    pub id: String,
    pub name: String,
    pub url: String,
    #[schema(value_type = String)]
    pub requested_format: DirectStreamFormat,
    #[schema(value_type = Option<String>)]
    pub detected_format: Option<ResolvedStreamFormat>,
    pub is_live: Option<bool>,
    #[schema(value_type = String)]
    pub status: DirectDownloadStatus,
    /// Names of custom HTTP headers stored for this download (values are never returned).
    pub header_names: Vec<String>,
    /// True when at least one custom HTTP header is stored for this download.
    pub has_custom_headers: bool,
    #[schema(value_type = crate::api::schemas::ProxyRoute)]
    pub proxy_route: ProxyRoute,
    pub engine_id: Option<String>,
    pub engine_type: Option<String>,
    pub output_dir: String,
    pub output_filename: String,
    pub output_format: Option<String>,
    pub max_segment_duration_secs: u64,
    pub max_segment_size_bytes: u64,
    pub pipeline_preset_id: Option<String>,
    pub pipeline_dag_id: Option<String>,
    pub output_paths: Vec<String>,
    pub files: Vec<DirectDownloadFileResponse>,
    pub bytes_downloaded: u64,
    pub duration_secs: f64,
    pub media_duration_secs: f64,
    pub speed_bytes_per_sec: u64,
    pub segments_completed: u32,
    pub error_message: Option<String>,
    pub created_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub completed_at: Option<Timestamp>,
    pub updated_at: Timestamp,
}

impl From<DirectDownloadView> for DirectDownloadResponse {
    fn from(v: DirectDownloadView) -> Self {
        let files = v
            .output_paths
            .iter()
            .enumerate()
            .map(|(index, path)| {
                let filename = path
                    .rsplit(['/', '\\'])
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("output")
                    .to_owned();
                DirectDownloadFileResponse {
                    index,
                    path: path.clone(),
                    filename,
                }
            })
            .collect();
        let header_names: Vec<String> = v.headers.into_keys().collect();
        let has_custom_headers = !header_names.is_empty();
        Self {
            id: v.id,
            name: v.name,
            url: v.url,
            requested_format: v.requested_format,
            detected_format: v.detected_format,
            is_live: v.is_live,
            status: v.status,
            header_names,
            has_custom_headers,
            proxy_route: v.proxy_route,
            engine_id: v.engine_id,
            engine_type: v.engine_type,
            output_dir: v.output_dir,
            output_filename: v.output_filename,
            output_format: v.output_format,
            max_segment_duration_secs: v.max_segment_duration_secs,
            max_segment_size_bytes: v.max_segment_size_bytes,
            pipeline_preset_id: v.pipeline_preset_id,
            pipeline_dag_id: v.pipeline_dag_id,
            output_paths: v.output_paths,
            files,
            bytes_downloaded: v.bytes_downloaded,
            duration_secs: v.duration_secs,
            media_duration_secs: v.media_duration_secs,
            speed_bytes_per_sec: v.speed_bytes_per_sec,
            segments_completed: v.segments_completed,
            error_message: v.error_message,
            created_at: v.created_at,
            started_at: v.started_at,
            completed_at: v.completed_at,
            updated_at: v.updated_at,
        }
    }
}

/// Aggregate counts and active speed across direct downloads.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DirectDownloadStatsResponse {
    pub total: u64,
    pub pending: u64,
    pub downloading: u64,
    pub completed: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub active_speed_bytes_per_sec: u64,
}

impl From<DirectDownloadStats> for DirectDownloadStatsResponse {
    fn from(s: DirectDownloadStats) -> Self {
        Self {
            total: s.total,
            pending: s.pending,
            downloading: s.downloading,
            completed: s.completed,
            failed: s.failed,
            cancelled: s.cancelled,
            active_speed_bytes_per_sec: s.active_speed_bytes_per_sec,
        }
    }
}

/// Response returned after deleting a direct download.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DeleteDirectDownloadResponse {
    pub id: String,
    pub files_deleted: usize,
    pub message: String,
}

impl From<CreateDirectDownloadRequest> for CreateDirectDownloadInput {
    fn from(r: CreateDirectDownloadRequest) -> Self {
        Self {
            url: r.url,
            name: r.name,
            format: r.format,
            headers: r.headers,
            proxy_route: r.proxy_route,
            engine_id: r.engine_id,
            output_dir: r.output_dir,
            output_filename: r.output_filename,
            output_format: r.output_format,
            max_segment_duration_secs: r.max_segment_duration_secs,
            max_segment_size_bytes: r.max_segment_size_bytes,
            pipeline_preset_id: r.pipeline_preset_id,
        }
    }
}

// ============================================================================
// REST Handlers
// ============================================================================

#[utoipa::path(
    post,
    path = "/api/direct-downloads",
    tag = "direct_downloads",
    request_body = CreateDirectDownloadRequest,
    responses(
        (status = 201, description = "Direct download created and started", body = DirectDownloadResponse),
        (status = 422, description = "Validation error", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_direct_download(
    State(state): State<DirectDownloadRouteState>,
    ApiJson(request): ApiJson<CreateDirectDownloadRequest>,
) -> ApiResult<(StatusCode, HeaderMap, Json<DirectDownloadResponse>)> {
    let view = state.service.create_and_start(request.into()).await?;
    Ok((
        StatusCode::CREATED,
        super::private_response_headers(),
        Json(view.into()),
    ))
}

#[utoipa::path(
    post,
    path = "/api/direct-downloads/batch",
    tag = "direct_downloads",
    request_body = BatchCreateDirectDownloadRequest,
    responses(
        (status = 200, description = "Batch direct download results", body = BatchCreateDirectDownloadResponse),
        (status = 422, description = "Validation error", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_direct_downloads_batch(
    State(state): State<DirectDownloadRouteState>,
    ApiJson(request): ApiJson<BatchCreateDirectDownloadRequest>,
) -> ApiResult<(HeaderMap, Json<BatchCreateDirectDownloadResponse>)> {
    if request.items.is_empty() {
        return Err(ApiError::validation(
            "At least one direct download item is required",
        ));
    }
    if request.items.len() > MAX_DIRECT_DOWNLOAD_BATCH {
        return Err(ApiError::validation(format!(
            "A batch may contain at most {MAX_DIRECT_DOWNLOAD_BATCH} direct downloads"
        )));
    }

    let requested = request.items.len();
    let mut results = Vec::with_capacity(requested);
    for item in request.items {
        let url = item.url.clone();
        match state.service.create_and_start(item.into()).await {
            Ok(view) => results.push(BatchDirectDownloadItemResult {
                url,
                success: true,
                item: Some(view.into()),
                error: None,
            }),
            Err(error) => {
                let api_err = ApiError::from(error);
                results.push(BatchDirectDownloadItemResult {
                    url,
                    success: false,
                    item: None,
                    error: Some(api_err.message),
                });
            }
        }
    }

    let succeeded = results.iter().filter(|r| r.success).count();
    Ok((
        super::private_response_headers(),
        Json(BatchCreateDirectDownloadResponse {
            requested,
            succeeded,
            failed: requested - succeeded,
            results,
        }),
    ))
}

#[utoipa::path(
    post,
    path = "/api/direct-downloads/probe",
    tag = "direct_downloads",
    request_body = ProbeDirectDownloadRequest,
    responses(
        (status = 200, description = "Direct stream metadata probed", body = ProbeDirectDownloadResponse),
        (status = 422, description = "Validation or unsupported format error", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn probe_direct_download(
    State(state): State<DirectDownloadRouteState>,
    ApiJson(request): ApiJson<ProbeDirectDownloadRequest>,
) -> ApiResult<(HeaderMap, Json<ProbeDirectDownloadResponse>)> {
    let probe = state
        .service
        .probe(
            &request.url,
            Some(&request.headers),
            request.format,
            Some(&request.proxy_route),
        )
        .await?;
    Ok((super::private_response_headers(), Json(probe.into())))
}

#[utoipa::path(
    get,
    path = "/api/direct-downloads",
    tag = "direct_downloads",
    params(PaginationParams, DirectDownloadFilterParams),
    responses(
        (status = 200, description = "Paginated direct downloads", body = PaginatedResponse<DirectDownloadResponse>)
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_direct_downloads(
    State(state): State<DirectDownloadRouteState>,
    ApiQuery(pagination): ApiQuery<PaginationParams>,
    ApiQuery(filters): ApiQuery<DirectDownloadFilterParams>,
) -> ApiResult<(HeaderMap, Json<PaginatedResponse<DirectDownloadResponse>>)> {
    let status = match filters
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
    {
        Some(raw) => Some(raw.parse::<DirectDownloadStatus>()?),
        None => None,
    };
    let db_filters = DirectDownloadFilters {
        status,
        search: filters.search,
    };
    let limit = pagination.effective_limit();
    let (items, total) = state
        .service
        .list(&db_filters, limit, pagination.offset)
        .await?;
    let response = PaginatedResponse::new(
        items.into_iter().map(Into::into).collect(),
        total,
        limit,
        pagination.offset,
    );
    Ok((super::private_response_headers(), Json(response)))
}

#[utoipa::path(
    get,
    path = "/api/direct-downloads/stats",
    tag = "direct_downloads",
    responses(
        (status = 200, description = "Direct download aggregate counts", body = DirectDownloadStatsResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_direct_download_stats(
    State(state): State<DirectDownloadRouteState>,
) -> ApiResult<(HeaderMap, Json<DirectDownloadStatsResponse>)> {
    let stats = state.service.stats().await?;
    Ok((super::private_response_headers(), Json(stats.into())))
}

#[utoipa::path(
    get,
    path = "/api/direct-downloads/{id}",
    tag = "direct_downloads",
    params(("id" = String, Path, description = "Direct download ID")),
    responses(
        (status = 200, description = "Direct download details", body = DirectDownloadResponse),
        (status = 404, description = "Direct download not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_direct_download(
    State(state): State<DirectDownloadRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<(HeaderMap, Json<DirectDownloadResponse>)> {
    let view = state.service.get(&id).await?;
    Ok((super::private_response_headers(), Json(view.into())))
}

#[utoipa::path(
    post,
    path = "/api/direct-downloads/{id}/cancel",
    tag = "direct_downloads",
    params(("id" = String, Path, description = "Direct download ID")),
    responses(
        (status = 200, description = "Direct download cancellation requested", body = DirectDownloadResponse),
        (status = 404, description = "Direct download not found", body = crate::api::error::ApiErrorResponse),
        (status = 409, description = "Direct download is already terminal", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn cancel_direct_download(
    State(state): State<DirectDownloadRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<(HeaderMap, Json<DirectDownloadResponse>)> {
    let view = state.service.cancel(&id).await?;
    Ok((super::private_response_headers(), Json(view.into())))
}

#[utoipa::path(
    post,
    path = "/api/direct-downloads/{id}/retry",
    tag = "direct_downloads",
    params(("id" = String, Path, description = "Direct download ID")),
    request_body(content = Option<RetryDirectDownloadRequest>, description = "Optional URL, format, header, proxy_route, or engine overrides"),
    responses(
        (status = 200, description = "Direct download re-queued and started", body = DirectDownloadResponse),
        (status = 404, description = "Direct download not found", body = crate::api::error::ApiErrorResponse),
        (status = 409, description = "Direct download is not in a retryable state", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn retry_direct_download(
    State(state): State<DirectDownloadRouteState>,
    ApiPath(id): ApiPath<String>,
    body: axum::body::Bytes,
) -> ApiResult<(HeaderMap, Json<DirectDownloadResponse>)> {
    let req: RetryDirectDownloadRequest = if body.iter().all(|b| b.is_ascii_whitespace()) {
        RetryDirectDownloadRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, "INVALID_JSON", e.to_string()))?
    };
    let view = state
        .service
        .retry(
            &id,
            RetryDirectDownloadInput {
                url: req.url,
                format: req.format,
                headers: req.headers,
                proxy_route: req.proxy_route,
                engine_id: req.engine_id,
            },
        )
        .await?;
    Ok((super::private_response_headers(), Json(view.into())))
}

#[utoipa::path(
    delete,
    path = "/api/direct-downloads/{id}",
    tag = "direct_downloads",
    params(
        ("id" = String, Path, description = "Direct download ID"),
        DeleteDirectDownloadParams
    ),
    responses(
        (status = 200, description = "Direct download deleted", body = DeleteDirectDownloadResponse),
        (status = 404, description = "Direct download not found", body = crate::api::error::ApiErrorResponse),
        (status = 409, description = "Direct download is still active", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_direct_download(
    State(state): State<DirectDownloadRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(params): ApiQuery<DeleteDirectDownloadParams>,
) -> ApiResult<(HeaderMap, Json<DeleteDirectDownloadResponse>)> {
    let outcome = state.service.delete(&id, params.delete_files).await?;
    let message = if outcome.files_deleted > 0 {
        format!(
            "Direct download '{}' and {} file(s) deleted",
            outcome.id, outcome.files_deleted
        )
    } else {
        format!("Direct download '{}' deleted", outcome.id)
    };
    Ok((
        super::private_response_headers(),
        Json(DeleteDirectDownloadResponse {
            id: outcome.id,
            files_deleted: outcome.files_deleted,
            message,
        }),
    ))
}

#[utoipa::path(
    get,
    path = "/api/direct-downloads/{id}/files/{index}",
    tag = "direct_downloads",
    params(
        ("id" = String, Path, description = "Direct download ID"),
        ("index" = usize, Path, description = "Zero-based output file index"),
        DirectDownloadFileQuery
    ),
    responses(
        (status = 200, description = "Finalized media file content"),
        (status = 401, description = "Unauthorized", body = crate::api::error::ApiErrorResponse),
        (status = 404, description = "Direct download or file not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_direct_download_file(
    State(state): State<DirectDownloadRouteState>,
    ApiPath((id, raw_index)): ApiPath<(String, String)>,
    ApiQuery(query): ApiQuery<DirectDownloadFileQuery>,
    req: Request,
) -> ApiResult<Response> {
    authorize_request(
        state.auth_service.as_ref(),
        req.headers(),
        query.token.as_deref(),
        AccessPolicy::Full,
    )
    .await?;

    let index: usize = raw_index
        .parse()
        .map_err(|_| ApiError::bad_request("Invalid file index"))?;

    let path = state.service.resolve_output_file_path(&id, index).await?;
    let meta = match tokio::fs::metadata(&path).await {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(ApiError::not_found(format!(
                "Direct download file not found: {id}/{index}"
            )));
        }
        Err(error) => {
            return Err(ApiError::from(crate::Error::io_path(
                "metadata", &path, error,
            )));
        }
    };
    if !meta.is_file() {
        return Err(ApiError::not_found(format!(
            "Direct download file not found: {id}/{index}"
        )));
    }

    let wants_attachment = query.wants_attachment();
    let path_str = path.to_string_lossy().into_owned();
    match ServeFile::new(path).try_call(req).await {
        Ok(response) => {
            let mut response = response.into_response();
            let headers = response.headers_mut();
            headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
            headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
            if wants_attachment
                && let Ok(value) = HeaderValue::from_str(&super::media::attachment_disposition(
                    &path_str,
                    &format!("{id}-{index}"),
                ))
            {
                response.headers_mut().insert(CONTENT_DISPOSITION, value);
            }
            Ok(response)
        }
        Err(error) => Err(ApiError::from(error)),
    }
}

// ============================================================================
// Live WebSocket stream (JSON text frames)
// ============================================================================

async fn direct_downloads_ws(
    ws: WebSocketUpgrade,
    State(state): State<DirectDownloadRouteState>,
    ApiQuery(auth): ApiQuery<DirectDownloadWsParams>,
    headers: HeaderMap,
) -> ApiResult<impl IntoResponse> {
    let principal = authorize_request(
        state.auth_service.as_ref(),
        &headers,
        auth.token.as_deref(),
        AccessPolicy::Full,
    )
    .await?;
    let ws = ws.max_message_size(1024).max_frame_size(1024);
    Ok(ws.on_upgrade(move |socket| {
        let auth_service = state.auth_service.clone();
        run_authenticated_session(
            auth_service,
            principal,
            AccessPolicy::Full,
            handle_ws(socket, state),
        )
    }))
}

#[derive(Serialize)]
struct WsSnapshotFrame {
    #[serde(rename = "type")]
    kind: &'static str,
    active: Vec<DirectDownloadResponse>,
}

async fn send_snapshot(
    sender: &mut futures::stream::SplitSink<WebSocket, Message>,
    service: &crate::direct_download::DirectDownloadService,
) -> bool {
    let active = service
        .active_views()
        .await
        .into_iter()
        .map(DirectDownloadResponse::from)
        .collect();
    let payload = match serde_json::to_string(&WsSnapshotFrame {
        kind: "snapshot",
        active,
    }) {
        Ok(json) => json,
        Err(err) => {
            warn!(error = %err, "Failed to serialize direct-downloads WS snapshot");
            return true;
        }
    };
    sender.send(Message::Text(payload.into())).await.is_ok()
}

async fn handle_ws(socket: WebSocket, state: DirectDownloadRouteState) {
    let (mut sender, mut receiver) = socket.split();
    let mut events_rx = state.service.subscribe();

    if !send_snapshot(&mut sender, &state.service).await {
        return;
    }

    let mut heartbeat = tokio::time::interval(Duration::from_secs(WS_HEARTBEAT_INTERVAL_SECS));
    heartbeat.tick().await;
    let mut awaiting_pong = false;

    loop {
        tokio::select! {
            msg = receiver.next() => {
                match msg {
                    Some(Ok(Message::Ping(data))) => {
                        if sender.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {
                        awaiting_pong = false;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(err)) => {
                        debug!(error = %err, "Direct downloads WS read error");
                        break;
                    }
                    _ => {}
                }
            }
            event = events_rx.recv() => {
                match event {
                    Ok(ev) => {
                        let json = match ev {
                            crate::direct_download::DirectDownloadEvent::Created { item } => {
                                serde_json::to_string(&serde_json::json!({
                                    "type": "created",
                                    "item": DirectDownloadResponse::from(*item),
                                }))
                            }
                            crate::direct_download::DirectDownloadEvent::Updated { item } => {
                                serde_json::to_string(&serde_json::json!({
                                    "type": "updated",
                                    "item": DirectDownloadResponse::from(*item),
                                }))
                            }
                            other => serde_json::to_string(&other),
                        };
                        if let Ok(text) = json
                            && sender.send(Message::Text(text.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        warn!(missed, "Direct downloads WS lagged; sending fresh snapshot");
                        events_rx = events_rx.resubscribe();
                        if !send_snapshot(&mut sender, &state.service).await {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = heartbeat.tick() => {
                if awaiting_pong {
                    debug!("Direct downloads WS heartbeat timeout");
                    break;
                }
                if sender.send(Message::Ping(Default::default())).await.is_err() {
                    break;
                }
                awaiting_pong = true;
            }
        }
    }
}
