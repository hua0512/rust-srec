//! Streamer management routes.

use std::collections::HashSet;

use axum::{
    Json, Router,
    extract::{FromRef, State},
    http::StatusCode,
    routing::{delete, get, patch, post, put},
};
use srec_core::CoreError;

use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::{ApiJson, ApiPath, ApiQuery};
use crate::api::models::{
    BatchStreamerAction, BatchStreamerItemResult, BatchStreamerRequest, BatchStreamerResponse,
    CreateStreamerRequest, ExtractMetadataRequest, ExtractMetadataResponse, PaginationParams,
    PlatformConfigResponse, SortDirection, StreamerCheckHistoryEntry, StreamerCheckHistoryResponse,
    StreamerFilterParams, StreamerGroup, StreamerGroupCounts, StreamerListResponse,
    StreamerResponse, StreamerSortBy, UpdatePriorityRequest, UpdateStreamerRequest,
};
use crate::api::server::AppState;
use crate::database::models::PlatformConfigDbModel;
use crate::domain::streamer::StreamerState;
use crate::domain::value_objects::{STREAMLINK_PLATFORM, StreamerUrl};
use crate::streamer::{StreamerMetadata, manager::StreamerUpdateParams};
use crate::utils::json::{self, JsonContext};

/// The `ConfigService` instantiation carried by [`StreamerRouteState`].
type StreamerConfigService = crate::config::ConfigService<
    crate::database::repositories::config::SqlxConfigRepository,
    crate::database::repositories::streamer::SqlxStreamerRepository,
>;

#[derive(Clone)]
pub struct StreamerRouteState {
    config_service: std::sync::Arc<StreamerConfigService>,
    streamer_manager: std::sync::Arc<
        crate::streamer::StreamerManager<
            crate::database::repositories::streamer::SqlxStreamerRepository,
        >,
    >,
    streamer_check_history_repository:
        std::sync::Arc<dyn crate::database::repositories::StreamerCheckHistoryRepository>,
    actor_registry: std::sync::Arc<crate::recorder::ActorRegistry>,
    credential_blocks: std::sync::Arc<crate::credentials::CredentialBlocks>,
    unrecordable_rooms: std::sync::Arc<crate::monitor::UnrecordableRooms>,
    danmu_outages: std::sync::Arc<crate::danmu::DanmuOutages>,
    download_manager: std::sync::Arc<crate::downloader::DownloadManager>,
}

impl FromRef<AppState> for StreamerRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            config_service: state.config_service.clone(),
            streamer_manager: state.streamer_manager.clone(),
            streamer_check_history_repository: state.streamer_check_history_repository.clone(),
            actor_registry: state.services.actor_registry.clone(),
            credential_blocks: state.services.credential_blocks.clone(),
            unrecordable_rooms: state.services.unrecordable_rooms.clone(),
            danmu_outages: state.services.danmu_outages.clone(),
            download_manager: state.download_manager.clone(),
        }
    }
}

/// Metadata for a streamer the caller may still act on.
///
/// A row carrying `deleted_at` is gone as far as the API is concerned:
/// `ActorRegistry::retire_streamer` is standing its runtime down and the
/// reaper removes the row once that finishes. `StreamerManager::get_streamer`
/// keeps returning it because the runtime decides on
/// `StreamerMetadata::is_active`, so every route has to reject it here.
fn live_streamer(
    streamer_manager: &crate::streamer::StreamerManager<
        crate::database::repositories::streamer::SqlxStreamerRepository,
    >,
    id: &str,
) -> ApiResult<StreamerMetadata> {
    streamer_manager
        .get_streamer(id)
        .filter(|metadata| !metadata.is_deleted())
        .ok_or_else(|| ApiError::not_found(format!("Streamer with id '{}' not found", id)))
}

/// Create the streamers router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", post(create_streamer))
        .route("/", get(list_streamers))
        .route("/batch", post(batch_streamers))
        .route("/{id}", get(get_streamer))
        .route("/{id}", put(update_streamer))
        .route("/{id}", delete(delete_streamer))
        .route("/{id}/clear-error", post(clear_error))
        .route("/{id}/priority", patch(update_priority))
        .route("/{id}/check-history", get(get_check_history))
        .route("/{id}/trace", get(get_input_trace))
        .route("/extract-metadata", post(extract_metadata))
}

const MAX_BATCH_SIZE: usize = 100;

fn validate_batch_ids(ids: &[String]) -> ApiResult<()> {
    if ids.is_empty() {
        return Err(ApiError::validation("At least one streamer ID is required"));
    }
    if ids.len() > MAX_BATCH_SIZE {
        return Err(ApiError::validation(format!(
            "A batch may contain at most {MAX_BATCH_SIZE} streamer IDs"
        )));
    }
    if ids.iter().any(|id| id.trim().is_empty()) {
        return Err(ApiError::validation("Streamer IDs cannot be empty"));
    }

    let unique_ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
    if unique_ids.len() != ids.len() {
        return Err(ApiError::validation(
            "Streamer IDs must be unique within a batch",
        ));
    }

    Ok(())
}

fn state_for_enabled(current: Option<StreamerState>, enabled: bool) -> Option<StreamerState> {
    if !enabled {
        return Some(StreamerState::Disabled);
    }

    match current {
        Some(state) if state == StreamerState::Disabled || state.is_error() => state
            .can_transition_to(StreamerState::NotLive)
            .then_some(StreamerState::NotLive),
        Some(_) => None,
        None => Some(StreamerState::NotLive),
    }
}

/// The group a streamer is listed under. A running recording outranks its
/// problems: a later check that finds no usable account, for example, does not
/// stop a recording that already has one.
fn streamer_group(
    metadata: &StreamerMetadata,
    is_recording: bool,
    is_blocked: bool,
    is_unrecordable: bool,
    now: jiff::Timestamp,
) -> StreamerGroup {
    let is_paused = metadata.disabled_until.is_some_and(|until| until > now);
    match metadata.state {
        StreamerState::Disabled => StreamerGroup::Disabled,
        _ if is_recording => StreamerGroup::Live,
        StreamerState::Error
        | StreamerState::FatalError
        | StreamerState::OutOfSpace
        | StreamerState::NotFound
        | StreamerState::TemporalDisabled => StreamerGroup::Attention,
        _ if is_paused || is_blocked => StreamerGroup::Attention,
        StreamerState::NotLive if is_unrecordable => StreamerGroup::Attention,
        StreamerState::Live => StreamerGroup::Live,
        StreamerState::NotLive | StreamerState::OutOfSchedule | StreamerState::InspectingLive => {
            StreamerGroup::Waiting
        }
    }
}

/// Convert StreamerMetadata to StreamerResponse, carrying the streamer's
/// stored account selection and proxy route inside its specific
/// configuration and its runtime diagnostics. A streamer that is no longer
/// monitored shows no runtime diagnostic: nothing would lift it.
fn metadata_to_response(
    metadata: &StreamerMetadata,
    group: StreamerGroup,
    selection: Option<&crate::credentials::CredentialSelection>,
    route: Option<&crate::proxies::ProxyRoute>,
    credential_blocked: Option<crate::credentials::CredentialBlock>,
    unrecordable: Option<crate::domain::streamer::UnrecordableInfo>,
    danmu_link: crate::danmu::DanmuLink,
) -> StreamerResponse {
    StreamerResponse {
        id: metadata.id.clone(),
        name: metadata.name.clone(),
        url: metadata.url.clone(),
        platform_config_id: metadata.platform_config_id.clone(),
        template_id: metadata.template_config_id.clone(),
        state: metadata.state,
        group,
        priority: metadata.priority,
        enabled: metadata.state != StreamerState::Disabled,
        consecutive_error_count: metadata.consecutive_error_count,
        disabled_until: metadata.disabled_until,
        last_error: metadata.last_error.clone(),
        avatar_url: metadata.avatar_url.clone(),
        last_live_time: metadata.last_live_time,
        credential_blocked: credential_blocked.filter(|_| metadata.is_active()),
        unrecordable: unrecordable.filter(|_| metadata.is_active()),
        danmu_down_since: danmu_link.down_since,
        danmu_signed_out: danmu_link.signed_out,
        created_at: metadata.created_at,
        updated_at: metadata.updated_at,
        streamer_specific_config: crate::database::repositories::proxies::inject_document(
            crate::database::repositories::credential_selections::inject_document(
                json::parse_optional_value_non_null(
                    metadata.streamer_specific_config.as_deref(),
                    JsonContext::StreamerField {
                        streamer_id: &metadata.id,
                        field: "streamer_specific_config",
                    },
                    "Invalid JSON field; omitting from response",
                ),
                selection,
            ),
            route,
        ),
    }
}

/// The response for one streamer with its stored account selection.
async fn streamer_response(
    state: &StreamerRouteState,
    metadata: &StreamerMetadata,
) -> ApiResult<StreamerResponse> {
    let selection = state
        .config_service
        .credential_selections_for(&crate::credentials::CredentialOwner::Streamer {
            streamer_id: metadata.id.clone(),
        })
        .await?
        .into_iter()
        .next()
        .map(|stored| stored.selection);
    // A streamer being created has no row yet and inherits.
    let route = match state
        .config_service
        .proxy_route_of(
            &crate::database::repositories::proxies::RouteOwner::Streamer(metadata.id.clone()),
        )
        .await
    {
        Ok(route) => route,
        Err(srec_recorder::RecorderError::Core(CoreError::NotFound { .. })) => {
            crate::proxies::ProxyRoute::Inherit
        }
        Err(error) => return Err(error.into()),
    };
    let blocked = state.credential_blocks.get(&metadata.id);
    let unrecordable = state.unrecordable_rooms.get(&metadata.id);
    let group = streamer_group(
        metadata,
        state.download_manager.has_active_download(&metadata.id),
        blocked.is_some(),
        unrecordable.is_some(),
        jiff::Timestamp::now(),
    );
    Ok(metadata_to_response(
        metadata,
        group,
        selection.as_ref(),
        Some(&route),
        blocked,
        unrecordable,
        state.danmu_outages.link(&metadata.id),
    ))
}

/// A URL's platform and the `platform_config` row it belongs to.
struct ResolvedPlatform {
    /// The name as reported by [`crate::streamer::detect_platform_name`] (capitalised, e.g. `Bilibili`), or
    /// [`STREAMLINK_PLATFORM`]. Differs in case from `config.platform_name`, which is stored
    /// lowercase.
    name: String,
    config: PlatformConfigDbModel,
}

/// Ask the external `streamlink` CLI whether it can handle a URL.
///
/// Runs the binary the Streamlink extractor would use for the streamlink platform: its
/// `streamlink.binary_path` extra, else `$STREAMLINK_PATH`, else `streamlink`. A missing or
/// failing binary counts as "no", so detection falls through to "unsupported" rather than
/// erroring.
async fn streamlink_can_handle(url: &str, configs: &[PlatformConfigDbModel]) -> bool {
    let configured = configs
        .iter()
        .find(|config| {
            config
                .platform_name
                .eq_ignore_ascii_case(STREAMLINK_PLATFORM)
        })
        .and_then(|config| config.platform_specific_config.as_deref())
        .and_then(|extras| serde_json::from_str::<serde_json::Value>(extras).ok())
        .and_then(|extras| {
            extras["streamlink"]["binary_path"]
                .as_str()
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
        });
    let binary = configured
        .or_else(|| {
            std::env::var("STREAMLINK_PATH")
                .ok()
                .map(|path| path.trim().to_owned())
                .filter(|path| !path.is_empty())
        })
        .unwrap_or_else(|| "streamlink".to_string());
    let mut cmd = process_utils::tokio_command(binary);
    cmd.arg(format!("--can-handle-url-no-redirect={url}"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    tokio::time::timeout(std::time::Duration::from_secs(5), cmd.status())
        .await
        .ok()
        .and_then(Result::ok)
        .is_some_and(|s| s.success())
}

/// Resolve the platform configuration a streamer URL belongs to.
///
/// `platform_config.platform_name` is `UNIQUE`, so a URL maps to at most one row and the caller
/// never has a choice to make. Returns `Ok(None)` when the platform cannot be determined at all;
/// callers decide whether that is fatal.
///
/// `probe_streamlink` gates [`streamlink_can_handle`], the only way to classify a URL that matches
/// no built-in regex. Callers that are not changing a streamer's URL pass `false` to keep the
/// subprocess off the write path.
async fn resolve_platform_for_url(
    url: &StreamerUrl,
    config_service: &StreamerConfigService,
    probe_streamlink: bool,
) -> ApiResult<Option<ResolvedPlatform>> {
    let mut name = crate::streamer::detect_platform_name(url).map(str::to_string);
    if name.is_none() && !probe_streamlink {
        return Ok(None);
    }

    let configs = config_service.list_platform_configs().await?;

    if name.is_none() && streamlink_can_handle(url.as_str(), &configs).await {
        name = Some(STREAMLINK_PLATFORM.to_string());
    }

    let Some(name) = name else {
        return Ok(None);
    };

    let config = find_platform_config(configs, &name).ok_or_else(|| {
        ApiError::validation(format!("No platform configuration exists for '{name}'"))
    })?;

    Ok(Some(ResolvedPlatform { name, config }))
}

/// Pick the platform config for a detected platform name.
///
/// [`crate::streamer::detect_platform_name`] reports capitalised names (`Bilibili`) while `platform_name` is
/// seeded lowercase, so the comparison must ignore case. `platform_name` is `UNIQUE`, so at most
/// one row can match.
fn find_platform_config(
    configs: Vec<PlatformConfigDbModel>,
    name: &str,
) -> Option<PlatformConfigDbModel> {
    configs
        .into_iter()
        .find(|config| config.platform_name.eq_ignore_ascii_case(name))
}

/// Normalize a user-supplied streamer URL (prepending `https://` for
/// scheme-less domains) and validate it, returning both the stored form and the
/// parsed [`StreamerUrl`].
fn parse_user_streamer_url(raw: &str) -> ApiResult<(String, StreamerUrl)> {
    let normalized = StreamerUrl::normalize_user_input(raw);
    let url = StreamerUrl::new(&normalized).map_err(|e| ApiError::validation(e.to_string()))?;
    Ok((normalized, url))
}

/// Checks the pipelines of a streamer's configuration against the document
/// already stored for it.
fn check_config_pipelines(
    requested: Option<&serde_json::Value>,
    stored: Option<&str>,
) -> ApiResult<()> {
    let Some(requested) = requested else {
        return Ok(());
    };
    let stored = stored
        .and_then(|text| serde_json::from_str(text).ok())
        .map(|document| super::config::document_pipelines("", &document))
        .unwrap_or_default();
    super::config::check_pipelines(&super::config::document_pipelines("", requested), &stored)
}

#[utoipa::path(
    post,
    path = "/api/streamers",
    tag = "streamers",
    request_body = CreateStreamerRequest,
    responses(
        (status = 201, description = "Streamer created", body = StreamerResponse),
        (status = 404, description = "Template not found", body = crate::api::error::ApiErrorResponse),
        (status = 409, description = "Streamer URL already exists", body = crate::api::error::ApiErrorResponse),
        (status = 422, description = "Validation error", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_streamer(
    State(state): State<StreamerRouteState>,
    ApiJson(request): ApiJson<CreateStreamerRequest>,
) -> ApiResult<(StatusCode, Json<StreamerResponse>)> {
    let (stored_url, url) = parse_user_streamer_url(&request.url)?;
    check_config_pipelines(request.streamer_specific_config.as_ref(), None)?;

    // Get streamer manager from state
    let streamer_manager = &state.streamer_manager;

    // Check URL uniqueness (case-insensitive) before resolving, so a duplicate never pays for
    // the streamlink probe.
    // A streamer marked deleted still owns its URL under the
    // `streamers.url COLLATE NOCASE UNIQUE` constraint until the reaper removes
    // the row, so say which of the two conflicts this is.
    if let Some(existing) = streamer_manager.get_streamer_by_url(&stored_url) {
        return Err(if existing.is_deleted() {
            ApiError::conflict("A streamer with this URL is still being removed; try again shortly")
        } else {
            ApiError::conflict("A streamer with this URL already exists")
        });
    }

    // The platform configuration is derived from the URL; `request.platform_config_id` is ignored.
    let platform_config_id = resolve_platform_for_url(&url, &state.config_service, true)
        .await?
        .ok_or_else(|| {
            ApiError::validation("Unsupported URL: no platform recognizes this address")
        })?
        .config
        .id;

    // Generate a new ID for the streamer
    let id = uuid::Uuid::new_v4().to_string();

    // Create metadata from request
    let metadata = StreamerMetadata {
        platform_metadata: None,
        id: id.clone(),
        name: request.name.clone(),
        url: stored_url,
        platform_config_id,
        template_config_id: request.template_id.clone(),
        state: if request.enabled {
            StreamerState::NotLive
        } else {
            StreamerState::Disabled
        },
        priority: request.priority,
        consecutive_error_count: 0,
        disabled_until: None,
        last_error: None,
        avatar_url: None,
        last_live_time: None,
        streamer_specific_config: request.streamer_specific_config.as_ref().and_then(|v| {
            if v.is_null() {
                None
            } else {
                Some(v.to_string())
            }
        }),
        offline_check_count: crate::streamer::metadata::DEFAULT_OFFLINE_CHECK_COUNT,
        offline_check_delay_ms: crate::streamer::metadata::DEFAULT_OFFLINE_CHECK_DELAY_MS,
        created_at: jiff::Timestamp::now(),
        updated_at: jiff::Timestamp::now(),
        deleted_at: None,
    };

    // Create streamer using manager
    streamer_manager.create_streamer(metadata).await?;
    // The write stores an engine's id where the request gave its name.
    let metadata = live_streamer(streamer_manager, &id)?;

    Ok((
        StatusCode::CREATED,
        Json(streamer_response(&state, &metadata).await?),
    ))
}

/// States ranked by [`state_rank`]; within a state, the most recently live
/// first and streamers that have never been live last, then name and id.
fn default_streamer_order(a: &StreamerMetadata, b: &StreamerMetadata) -> std::cmp::Ordering {
    state_rank(&a.state)
        .cmp(&state_rank(&b.state))
        // `None < Some`, so comparing `b` to `a` puts never-live streamers last.
        .then_with(|| b.last_live_time.cmp(&a.last_live_time))
        .then_with(|| compare_names(&a.name, &b.name))
        .then_with(|| a.id.cmp(&b.id))
}

/// Live first so active streamers stay visible, then the states that need
/// attention, then the other monitored states, and streamers that are not
/// monitored at all last.
fn state_rank(state: &StreamerState) -> u8 {
    match state {
        StreamerState::Live => 0,
        StreamerState::Error => 1,
        StreamerState::FatalError => 2,
        StreamerState::OutOfSpace => 3,
        StreamerState::NotFound => 4,
        StreamerState::TemporalDisabled => 5,
        StreamerState::InspectingLive => 6,
        StreamerState::OutOfSchedule => 7,
        StreamerState::NotLive => 8,
        StreamerState::Disabled => 9,
    }
}

/// Case-insensitive name order, so "alice" and "Bob" sort as people expect.
fn compare_names(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

#[utoipa::path(
    get,
    path = "/api/streamers",
    tag = "streamers",
    params(PaginationParams, StreamerFilterParams),
    responses(
        (status = 200, description = "List of streamers", body = StreamerListResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_streamers(
    State(state): State<StreamerRouteState>,
    ApiQuery(pagination): ApiQuery<PaginationParams>,
    ApiQuery(filters): ApiQuery<StreamerFilterParams>,
) -> ApiResult<Json<StreamerListResponse>> {
    // Get streamer manager from state
    let streamer_manager = &state.streamer_manager;

    // Resolve every filter once and apply them while walking the manager's map.
    // The matches are shared snapshots, so filtering, sorting and paging copy
    // no streamer metadata.
    let platform = filters.platform.as_deref();
    let template = filters.template.as_deref();
    let template_unassigned = filters.template_unassigned == Some(true);
    let states: Option<Vec<StreamerState>> = filters
        .state
        .as_deref()
        .filter(|state_str| !state_str.is_empty())
        .map(|state_str| {
            state_str
                .split(',')
                .filter_map(|s| StreamerState::parse(&s.trim().to_uppercase()))
                .collect()
        });
    let priority = filters.priority.as_ref();
    let enabled = filters.enabled;
    let search = filters
        .search
        .as_deref()
        .filter(|search| !search.is_empty())
        .map(str::to_lowercase);

    let matches = streamer_manager.get_filtered_snapshots(|s| {
        platform.is_none_or(|platform| s.platform_config_id == platform)
            && template.is_none_or(|template| s.template_config_id.as_deref() == Some(template))
            && (!template_unassigned || s.template_config_id.is_none())
            && states
                .as_ref()
                .is_none_or(|states| states.contains(&s.state))
            && priority.is_none_or(|priority| s.priority == *priority)
            && enabled.is_none_or(|enabled| (s.state != StreamerState::Disabled) == enabled)
            && search.as_ref().is_none_or(|search| {
                s.name.to_lowercase().contains(search) || s.url.to_lowercase().contains(search)
            })
    });

    let recording = state.download_manager.recording_streamer_ids();
    let now = jiff::Timestamp::now();
    let mut group_counts = StreamerGroupCounts::default();
    let mut streamers: Vec<_> = matches
        .into_iter()
        .map(|s| {
            let group = streamer_group(
                &s,
                recording.contains(&s.id),
                state.credential_blocks.get(&s.id).is_some(),
                state.unrecordable_rooms.get(&s.id).is_some(),
                now,
            );
            group_counts.add(group);
            (group, s)
        })
        .filter(|(group, _)| filters.group.is_none_or(|wanted| *group == wanted))
        .collect();

    // Sort for stable pagination
    let sort_by = filters.sort_by.unwrap_or_default();
    let desc = filters.sort_dir == Some(SortDirection::Desc);
    streamers.sort_by(|(group_a, a), (group_b, b)| {
        let ordering = match sort_by {
            StreamerSortBy::Name => compare_names(&a.name, &b.name),
            StreamerSortBy::Priority => a.priority.cmp(&b.priority),
            StreamerSortBy::State => state_rank(&a.state).cmp(&state_rank(&b.state)),
            StreamerSortBy::UpdatedAt => a.updated_at.cmp(&b.updated_at),
            StreamerSortBy::Default => {
                return group_a
                    .cmp(group_b)
                    .then_with(|| default_streamer_order(a, b));
            }
        };
        let ordering = if desc { ordering.reverse() } else { ordering };
        // Ties break the same way whatever the direction.
        let ordering = match sort_by {
            StreamerSortBy::State => ordering
                .then_with(|| b.priority.cmp(&a.priority))
                .then_with(|| compare_names(&a.name, &b.name)),
            StreamerSortBy::Priority => ordering.then_with(|| compare_names(&a.name, &b.name)),
            _ => ordering,
        };
        ordering.then_with(|| a.id.cmp(&b.id))
    });

    // Calculate total before pagination
    let total = streamers.len() as u64;

    // Apply pagination
    let offset = pagination.offset as usize;
    let effective_limit = pagination.effective_limit();
    let limit = effective_limit as usize;
    let page: Vec<_> = streamers.into_iter().skip(offset).take(limit).collect();
    // Writes validate selections and routes, so only the page's own rows are
    // read; an empty page reads none.
    let page_ids: Vec<&str> = page.iter().map(|(_, s)| s.id.as_str()).collect();
    let selections: std::collections::HashMap<String, crate::credentials::CredentialSelection> =
        state
            .config_service
            .selections_of_streamers(&page_ids)
            .await?
            .into_iter()
            .filter_map(|stored| match stored.owner {
                crate::credentials::CredentialOwner::Streamer { streamer_id } => {
                    Some((streamer_id, stored.selection))
                }
                _ => None,
            })
            .collect();
    let routes = state
        .config_service
        .proxy_routes_of(
            &crate::database::repositories::proxies::RouteOwner::Streamer(String::new()),
            &page_ids,
        )
        .await?;
    let streamers: Vec<_> = page
        .iter()
        .map(|(group, s)| {
            let blocked = state.credential_blocks.get(&s.id);
            let unrecordable = state.unrecordable_rooms.get(&s.id);
            metadata_to_response(
                s,
                *group,
                selections.get(&s.id),
                routes.get(&s.id),
                blocked,
                unrecordable,
                state.danmu_outages.link(&s.id),
            )
        })
        .collect();

    Ok(Json(StreamerListResponse {
        items: streamers,
        total,
        limit: effective_limit,
        offset: pagination.offset,
        group_counts,
    }))
}

/// Apply one mutation to multiple streamers.
///
/// Valid requests are processed independently in request order. The response
/// reports failures per streamer so successful cache updates and lifecycle
/// events are not rolled back when another item fails.
///
/// # Errors
///
/// Returns a validation error when IDs are empty, duplicated, or exceed the
/// batch limit. Assigning an unknown template returns a not-found error before
/// any streamer is mutated.
#[utoipa::path(
    post,
    path = "/api/streamers/batch",
    tag = "streamers",
    request_body = BatchStreamerRequest,
    responses(
        (status = 200, description = "Batch mutation results", body = BatchStreamerResponse),
        (status = 404, description = "Template not found", body = crate::api::error::ApiErrorResponse),
        (status = 422, description = "Invalid batch request", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn batch_streamers(
    State(state): State<StreamerRouteState>,
    ApiJson(request): ApiJson<BatchStreamerRequest>,
) -> ApiResult<Json<BatchStreamerResponse>> {
    validate_batch_ids(&request.ids)?;

    let streamer_manager = &state.streamer_manager;

    if let BatchStreamerAction::SetTemplate {
        template_id: Some(template_id),
    } = &request.action
    {
        let config_service = &state.config_service;
        config_service.get_template_config(template_id).await?;
    }

    let requested = request.ids.len();
    let mut results = Vec::with_capacity(requested);

    for id in request.ids {
        let result: crate::Result<()> = async {
            match &request.action {
                BatchStreamerAction::SetEnabled { enabled } => {
                    let current = streamer_manager
                        .get_streamer(&id)
                        .filter(|metadata| !metadata.is_deleted())
                        .ok_or_else(|| crate::Error::not_found("Streamer", &id))?;
                    if let Some(new_state) = state_for_enabled(Some(current.state), *enabled)
                        && new_state != current.state
                    {
                        streamer_manager
                            .partial_update_streamer(StreamerUpdateParams {
                                id: id.clone(),
                                name: None,
                                url: None,
                                platform_config_id: None,
                                template_config_id: None,
                                priority: None,
                                state: Some(new_state),
                                streamer_specific_config: None,
                            })
                            .await?;
                    }
                }
                BatchStreamerAction::SetTemplate { template_id } => {
                    streamer_manager
                        .partial_update_streamer(StreamerUpdateParams {
                            id: id.clone(),
                            name: None,
                            url: None,
                            platform_config_id: None,
                            template_config_id: Some(template_id.clone()),
                            priority: None,
                            state: None,
                            streamer_specific_config: None,
                        })
                        .await?;
                }
                BatchStreamerAction::SetPriority { priority } => {
                    streamer_manager
                        .partial_update_streamer(StreamerUpdateParams {
                            id: id.clone(),
                            name: None,
                            url: None,
                            platform_config_id: None,
                            template_config_id: None,
                            priority: Some(*priority),
                            state: None,
                            streamer_specific_config: None,
                        })
                        .await?;
                }
                BatchStreamerAction::Delete => {
                    // `OBSERVE_RETIREMENT` rather than the single-delete bounds:
                    // these run in sequence for up to `MAX_BATCH_SIZE` ids, so
                    // waiting per streamer would add up inside one request.
                    // Everything still in flight keeps its `deleted_at` marker
                    // and `ServiceContainer::spawn_streamer_reaper` removes it.
                    if !state
                        .actor_registry
                        .delete_streamer(&id, crate::recorder::OBSERVE_RETIREMENT)
                        .await?
                    {
                        return Err(crate::Error::not_found("Streamer", &id));
                    }
                }
            }
            Ok(())
        }
        .await;

        match result {
            Ok(()) => results.push(BatchStreamerItemResult {
                id,
                success: true,
                code: None,
                error: None,
            }),
            Err(error) => {
                let api_error = ApiError::from(error);
                tracing::warn!(
                    streamer_id = %id,
                    error_code = %api_error.code,
                    "Batch streamer mutation failed"
                );
                results.push(BatchStreamerItemResult {
                    id,
                    success: false,
                    code: Some(api_error.code),
                    error: Some(api_error.message),
                });
            }
        }
    }

    let succeeded = results.iter().filter(|result| result.success).count();
    Ok(Json(BatchStreamerResponse {
        requested,
        succeeded,
        failed: requested - succeeded,
        results,
    }))
}

#[utoipa::path(
    get,
    path = "/api/streamers/{id}",
    tag = "streamers",
    params(("id" = String, Path, description = "Streamer ID")),
    responses(
        (status = 200, description = "Streamer details", body = StreamerResponse),
        (status = 404, description = "Streamer not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_streamer(
    State(state): State<StreamerRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<StreamerResponse>> {
    // Get streamer manager from state
    let streamer_manager = &state.streamer_manager;

    // Get streamer by ID
    let metadata = live_streamer(streamer_manager, &id)?;

    Ok(Json(streamer_response(&state, &metadata).await?))
}

#[utoipa::path(
    put,
    path = "/api/streamers/{id}",
    tag = "streamers",
    params(("id" = String, Path, description = "Streamer ID")),
    request_body = UpdateStreamerRequest,
    responses(
        (status = 200, description = "Streamer updated", body = StreamerResponse),
        (status = 404, description = "Streamer or template not found", body = crate::api::error::ApiErrorResponse),
        (status = 409, description = "URL already exists", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_streamer(
    State(state): State<StreamerRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(request): ApiJson<UpdateStreamerRequest>,
) -> ApiResult<Json<StreamerResponse>> {
    // Get streamer manager from state
    let streamer_manager = &state.streamer_manager;

    let current = live_streamer(streamer_manager, &id)?;
    let current_state = Some(current.state);
    check_config_pipelines(
        request.streamer_specific_config.as_ref(),
        current.streamer_specific_config.as_deref(),
    )?;

    let parsed_url = request
        .url
        .as_deref()
        .map(parse_user_streamer_url)
        .transpose()?;

    // Check URL uniqueness if URL is being changed (case-insensitive). Same two
    // conflicts as `create_streamer`: a streamer marked deleted still owns its
    // URL under `streamers.url COLLATE NOCASE UNIQUE` until the reaper removes
    // the row.
    if let Some((ref new_url, _)) = parsed_url
        && streamer_manager.url_exists_for_other(new_url, &id)
    {
        let retiring = streamer_manager
            .get_streamer_by_url(new_url)
            .is_some_and(|existing| existing.is_deleted());
        return Err(if retiring {
            ApiError::conflict("A streamer with this URL is still being removed; try again shortly")
        } else {
            ApiError::conflict("A streamer with this URL already exists")
        });
    }

    tracing::debug!(
        streamer_id = %id,
        current_state = ?current_state,
        request_enabled = ?request.enabled,
        "Processing update_streamer state transition"
    );

    // Re-derive the platform configuration from the incoming URL. Doing this on every request that
    // carries a `url` — not just on a change — is what lets a plain save correct a streamer whose
    // stored `platform_config_id` disagrees with its URL.
    let mut url_changed = false;
    let (normalized_url, platform_config_id) = match parsed_url {
        Some((new_url, url)) => {
            // Case counts as a change: paths are case-sensitive on most platforms.
            url_changed = current.url != new_url;
            // The streamlink probe spawns a subprocess, so only pay for it when the URL changed
            // or the streamer is not already on streamlink.
            let should_probe_streamlink = url_changed
                || !current
                    .platform_config_id
                    .eq_ignore_ascii_case("platform-streamlink");
            let platform_config_id = match resolve_platform_for_url(
                &url,
                &state.config_service,
                should_probe_streamlink,
            )
            .await?
            {
                Some(resolved) => Some(resolved.config.id),
                // An unchanged URL that nothing claims keeps the platform it already has, so
                // a streamer stays editable when streamlink is missing or slow to answer.
                None if url_changed => {
                    return Err(ApiError::validation(
                        "Unsupported URL: no platform recognizes this address",
                    ));
                }
                None => None,
            };
            (Some(new_url), platform_config_id)
        }
        None => (None, None),
    };

    let new_state = request
        .enabled
        .and_then(|enabled| state_for_enabled(current_state, enabled));

    tracing::debug!(
        streamer_id = %id,
        new_state = ?new_state,
        "Computed new state for update"
    );

    let new_priority = request.priority;

    // `template_id` supports "missing" (no update) vs explicit `null` (clear).
    let template_config_id = request.template_id;

    // Use partial_update_streamer for atomic update
    let metadata = streamer_manager
        .partial_update_streamer(StreamerUpdateParams {
            id: id.clone(),
            name: request.name,
            url: normalized_url,
            platform_config_id,
            template_config_id,
            priority: new_priority,
            state: new_state,
            streamer_specific_config: request.streamer_specific_config.map(|v| {
                if v.is_null() {
                    None
                } else {
                    Some(v.to_string())
                }
            }),
        })
        .await?;

    if url_changed {
        state.unrecordable_rooms.clear(&id);
    }

    Ok(Json(streamer_response(&state, &metadata).await?))
}

#[utoipa::path(
    delete,
    path = "/api/streamers/{id}",
    tag = "streamers",
    params(("id" = String, Path, description = "Streamer ID")),
    responses(
        (status = 200, description = "Streamer deleted", body = crate::api::openapi::MessageResponse),
        (status = 404, description = "Streamer not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_streamer(
    State(state): State<StreamerRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<serde_json::Value>> {
    live_streamer(&state.streamer_manager, &id)?;
    // `false` means another caller already owns this streamer's retirement,
    // which for the client is the same outcome as this call performing it.
    let _marked = delete_streamer_through_runtime(&state, &id).await?;

    Ok(Json(serde_json::json!({
        "success": true,
        "message": format!("Streamer '{}' deleted successfully", id)
    })))
}

/// The one deletion path behind `DELETE /api/streamers/{id}`,
/// `BatchStreamerAction::Delete` and the MCP `streamer_delete` tool.
///
/// `ActorRegistry::delete_streamer` commits the `streamers.deleted_at`
/// marker before it waits on anything, so the streamer is gone from every list
/// the moment this returns whether or not its last recording's post-processing
/// has finished; `ServiceContainer::spawn_streamer_reaper` removes the row when
/// it has. `Ok(false)` means no row was marked, which after
/// [`live_streamer`] can only be a concurrent delete of the same streamer.
async fn delete_streamer_through_runtime(state: &StreamerRouteState, id: &str) -> ApiResult<bool> {
    state
        .actor_registry
        .delete_streamer(id, crate::recorder::INTERACTIVE_RETIREMENT)
        .await
        .map_err(ApiError::from)
}

#[utoipa::path(
    post,
    path = "/api/streamers/{id}/clear-error",
    tag = "streamers",
    params(("id" = String, Path, description = "Streamer ID")),
    responses(
        (status = 200, description = "Error cleared", body = StreamerResponse),
        (status = 404, description = "Streamer not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn clear_error(
    State(state): State<StreamerRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<StreamerResponse>> {
    // Get streamer manager from state
    let streamer_manager = &state.streamer_manager;

    live_streamer(streamer_manager, &id)?;

    // Clear error state (resets consecutive_error_count and disabled_until)
    streamer_manager.clear_error_state(&id).await?;

    // Get updated metadata
    let metadata = streamer_manager
        .get_streamer(&id)
        .ok_or_else(|| ApiError::internal("Failed to retrieve streamer after clearing error"))?;

    Ok(Json(streamer_response(&state, &metadata).await?))
}

#[utoipa::path(
    patch,
    path = "/api/streamers/{id}/priority",
    tag = "streamers",
    params(("id" = String, Path, description = "Streamer ID")),
    request_body = UpdatePriorityRequest,
    responses(
        (status = 200, description = "Priority updated", body = StreamerResponse),
        (status = 404, description = "Streamer not found", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_priority(
    State(state): State<StreamerRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(request): ApiJson<UpdatePriorityRequest>,
) -> ApiResult<Json<StreamerResponse>> {
    // Get streamer manager from state
    let streamer_manager = &state.streamer_manager;

    live_streamer(streamer_manager, &id)?;

    // Update priority
    streamer_manager
        .update_priority(&id, request.priority)
        .await?;

    // Get updated metadata
    let metadata = streamer_manager
        .get_streamer(&id)
        .ok_or_else(|| ApiError::internal("Failed to retrieve streamer after priority update"))?;

    Ok(Json(streamer_response(&state, &metadata).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Priority;

    fn monitored_streamer() -> StreamerMetadata {
        StreamerMetadata {
            platform_metadata: None,
            id: "test-id".to_string(),
            name: "Test".to_string(),
            url: "https://example.com".to_string(),
            avatar_url: None,
            platform_config_id: "platform-twitch".to_string(),
            template_config_id: None,
            state: StreamerState::NotLive,
            priority: Priority::Normal,
            consecutive_error_count: 0,
            disabled_until: None,
            last_error: None,
            last_live_time: None,
            streamer_specific_config: None,
            offline_check_count: 3,
            offline_check_delay_ms: 20_000,
            created_at: jiff::Timestamp::now(),
            deleted_at: None,
            updated_at: jiff::Timestamp::now(),
        }
    }

    #[test]
    fn a_problem_groups_a_streamer_under_attention_unless_it_records() {
        let now = jiff::Timestamp::from_second(1_700_000_000).unwrap();
        let hour = jiff::SignedDuration::from_hours(1);
        let mut metadata = monitored_streamer();
        let group = |metadata: &StreamerMetadata, recording, blocked, unrecordable| {
            streamer_group(metadata, recording, blocked, unrecordable, now)
        };

        // A live streamer without a usable account records nothing, while one
        // that already records keeps going.
        metadata.state = StreamerState::Live;
        assert_eq!(group(&metadata, false, false, false), StreamerGroup::Live);
        assert_eq!(
            group(&metadata, false, true, false),
            StreamerGroup::Attention
        );
        assert_eq!(group(&metadata, true, true, false), StreamerGroup::Live);

        metadata.state = StreamerState::TemporalDisabled;
        metadata.disabled_until = Some(now + hour);
        assert_eq!(
            group(&metadata, false, false, false),
            StreamerGroup::Attention
        );
        assert_eq!(group(&metadata, true, false, false), StreamerGroup::Live);

        // A pause counts only until it ends.
        metadata.state = StreamerState::NotLive;
        assert_eq!(
            group(&metadata, false, false, false),
            StreamerGroup::Attention
        );
        metadata.disabled_until = Some(now - hour);
        assert_eq!(
            group(&metadata, false, false, false),
            StreamerGroup::Waiting
        );

        metadata.state = StreamerState::Disabled;
        assert_eq!(group(&metadata, true, true, true), StreamerGroup::Disabled);
    }

    #[test]
    fn a_credential_block_is_shown_only_while_the_streamer_is_monitored() {
        let mut metadata = monitored_streamer();
        let since = jiff::Timestamp::from_millisecond(1_700_000_000_000).unwrap();
        let block = crate::credentials::CredentialBlock {
            reason: crate::credentials::UnavailableReason::LoginRequired,
            platform_id: "platform-twitch".to_string(),
            since,
        };

        let response = metadata_to_response(
            &metadata,
            StreamerGroup::Attention,
            None,
            None,
            Some(block.clone()),
            None,
            Default::default(),
        );
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(
            json["credential_blocked"],
            serde_json::json!({
                "reason": "login_required",
                "platform_id": "platform-twitch",
                "since": since,
            })
        );
        assert!(json["unrecordable"].is_null());
        assert!(
            serde_json::to_value(metadata_to_response(
                &metadata,
                StreamerGroup::Waiting,
                None,
                None,
                None,
                None,
                Default::default()
            ))
            .unwrap()["credential_blocked"]
                .is_null()
        );

        let unrecordable = crate::domain::streamer::UnrecordableInfo {
            reason: crate::domain::streamer::UnrecordableReason::Banned,
            until: Some(since),
            account: None,
        };
        let diag_json = serde_json::to_value(metadata_to_response(
            &metadata,
            StreamerGroup::Attention,
            None,
            None,
            None,
            Some(unrecordable.clone()),
            Default::default(),
        ))
        .unwrap();
        assert_eq!(
            diag_json["unrecordable"],
            serde_json::json!({
                "reason": "banned",
                "until": since,
            })
        );

        metadata.state = StreamerState::Disabled;
        let disabled = metadata_to_response(
            &metadata,
            StreamerGroup::Attention,
            None,
            None,
            Some(block.clone()),
            Some(unrecordable.clone()),
            Default::default(),
        );
        assert!(disabled.credential_blocked.is_none());
        assert!(disabled.unrecordable.is_none());
        metadata.state = StreamerState::NotLive;
        metadata.deleted_at = Some(jiff::Timestamp::now());
        let deleted = metadata_to_response(
            &metadata,
            StreamerGroup::Attention,
            None,
            None,
            Some(block),
            Some(unrecordable),
            Default::default(),
        );
        assert!(deleted.credential_blocked.is_none());
        assert!(deleted.unrecordable.is_none());
    }

    #[test]
    fn test_state_for_enabled_matches_single_update_semantics() {
        assert_eq!(
            state_for_enabled(Some(StreamerState::Disabled), true),
            Some(StreamerState::NotLive)
        );
        assert_eq!(
            state_for_enabled(Some(StreamerState::FatalError), true),
            Some(StreamerState::NotLive)
        );
        assert_eq!(state_for_enabled(Some(StreamerState::Live), true), None);
        assert_eq!(
            state_for_enabled(Some(StreamerState::Live), false),
            Some(StreamerState::Disabled)
        );
        assert_eq!(state_for_enabled(None, true), Some(StreamerState::NotLive));
    }
}

#[utoipa::path(
    post,
    path = "/api/streamers/extract-metadata",
    tag = "streamers",
    request_body = ExtractMetadataRequest,
    responses(
        (status = 200, description = "Metadata extracted", body = ExtractMetadataResponse),
        (status = 422, description = "Invalid URL", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn extract_metadata(
    State(state): State<StreamerRouteState>,
    ApiJson(request): ApiJson<ExtractMetadataRequest>,
) -> ApiResult<Json<ExtractMetadataResponse>> {
    let (_, url) = parse_user_streamer_url(&request.url)?;
    let channel_id = url.channel_id();

    let resolved = resolve_platform_for_url(&url, &state.config_service, true).await?;

    // A resolved URL yields exactly the one config it maps to. When nothing matched, fall back to
    // listing every config so the caller can still show what exists.
    let (platform, configs) = match resolved {
        Some(ResolvedPlatform { name, config }) => (Some(name), vec![config]),
        None => (None, state.config_service.list_platform_configs().await?),
    };

    Ok(Json(ExtractMetadataResponse {
        platform,
        valid_platform_configs: configs
            .into_iter()
            .map(PlatformConfigResponse::from)
            .collect(),
        channel_id,
        danmu_supported: platforms_parser::danmaku::ProviderRegistry::builtin()
            .get_by_url(url.as_str())
            .is_some(),
    }))
}

/// Default check-history page size; requests are capped at the writer's
/// per-streamer retention limit.
const CHECK_HISTORY_DEFAULT_LIMIT: i64 = 60;
const CHECK_HISTORY_MAX_LIMIT: i64 = crate::database::repositories::KEEP_PER_STREAMER;

/// Query parameters for `GET /api/streamers/{id}/check-history`.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CheckHistoryParams {
    /// Maximum rows to return. Defaults to 60. Server-clamped to the writer's
    /// per-streamer retention cap.
    pub limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/api/streamers/{id}/check-history",
    tag = "streamers",
    params(
        ("id" = String, Path, description = "Streamer ID"),
        CheckHistoryParams,
    ),
    responses(
        (status = 200, description = "Recent check-history rows, oldest first", body = StreamerCheckHistoryResponse),
        (status = 404, description = "Streamer not found", body = crate::api::error::ApiErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_check_history(
    State(state): State<StreamerRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(params): ApiQuery<CheckHistoryParams>,
) -> ApiResult<Json<StreamerCheckHistoryResponse>> {
    // Confirm the streamer exists so a 404 is unambiguous (vs. "no rows yet"
    // for a brand-new streamer, which we want to render as an empty strip).
    live_streamer(&state.streamer_manager, &id)?;

    let limit = params
        .limit
        .unwrap_or(CHECK_HISTORY_DEFAULT_LIMIT)
        .clamp(1, CHECK_HISTORY_MAX_LIMIT);

    let rows = state
        .streamer_check_history_repository
        .list_recent(&id, limit)
        .await?;

    // Repository returns newest-first; reverse so the client renders
    // left → right = past → now without re-sorting.
    let mut items: Vec<StreamerCheckHistoryEntry> =
        rows.into_iter().rev().map(map_check_history_row).collect();

    // The reverse above costs nothing for typical 60-row payloads; an
    // in-place reverse would be marginally cheaper but harder to read.
    items.shrink_to_fit();

    Ok(Json(StreamerCheckHistoryResponse { items }))
}

/// The recent inputs of the streamer's state machine, for diagnosing
/// monitoring and recording problems. Inputs leave out signed stream URLs,
/// request headers and credential material.
#[utoipa::path(
    get,
    path = "/api/streamers/{id}/trace",
    tag = "streamers",
    params(("id" = String, Path, description = "Streamer ID")),
    responses(
        (status = 200, description = "Recent state machine inputs, oldest first", body = crate::api::schemas::InputTraceDump),
        (status = 404, description = "Streamer not found or not monitored", body = crate::api::error::ApiErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_input_trace(
    State(state): State<StreamerRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<crate::recorder::InputTraceDump>> {
    live_streamer(&state.streamer_manager, &id)?;
    state
        .actor_registry
        .input_trace(&id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("Streamer '{id}' is not being monitored")))
}

/// Map one DB row to the wire format. A row with malformed JSON in
/// `stream_selected` or `streams_extracted_json` degrades to `None`
/// rather than dropping the row — the bar should still render (with the
/// outcome color), even if the tooltip's stream-list block is missing.
fn map_check_history_row(
    row: crate::database::models::StreamerCheckHistoryDbModel,
) -> StreamerCheckHistoryEntry {
    let stream_selected = row
        .stream_selected
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok());
    let streams_extracted_detail = row
        .streams_extracted_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok());
    StreamerCheckHistoryEntry {
        checked_at: crate::database::time::ms_to_datetime(row.checked_at),
        duration_ms: row.duration_ms,
        outcome: row.outcome,
        fatal_kind: row.fatal_kind,
        filter_reason: row.filter_reason,
        error_message: row.error_message,
        streams_extracted: row.streams_extracted,
        stream_selected,
        streams_extracted_detail,
        title: row.title,
        category: row.category,
        viewer_count: row.viewer_count,
        source: row.source,
        unrecordable_reason: row.unrecordable_reason,
        unrecordable_until: row
            .unrecordable_until
            .map(crate::database::time::ms_to_datetime),
    }
}
