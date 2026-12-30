//! URL parsing routes for extracting media info.

use axum::{
    Extension, Json, Router,
    extract::{FromRef, State, ws::WebSocketUpgrade},
    http::HeaderMap,
    response::IntoResponse,
    routing::{get, post},
};
use platforms_parser::extractor::error::ExtractorError;
use platforms_parser::extractor::factory::ExtractorSelection;
use platforms_parser::media::MediaInfo;
use srec_core::CoreError;
use tracing::{debug, warn};

use crate::api::auth_service::AuthPrincipal;
use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::{ApiJson, ApiQuery};
use crate::api::live_danmu::{self as live, LiveDanmuTarget};
use crate::api::models::{ParseMetadataResponse, ParseUrlRequest, ParseUrlResponse};
use crate::api::server::AppState;
use crate::credentials::OperationDeadline;

#[derive(Clone)]
pub struct ParseRouteState {
    auth_enabled: bool,
    playback: std::sync::Arc<crate::api::playback_context::PlaybackContextService>,
    execution: std::sync::Arc<crate::credentials::CredentialExecutionService>,
    admission: std::sync::Arc<crate::credentials::PlatformAdmission>,
    config_service: std::sync::Arc<
        crate::config::ConfigService<
            crate::database::repositories::config::SqlxConfigRepository,
            crate::database::repositories::streamer::SqlxStreamerRepository,
        >,
    >,
    streamer_manager: std::sync::Arc<
        crate::streamer::StreamerManager<
            crate::database::repositories::streamer::SqlxStreamerRepository,
        >,
    >,
    extractor_runner: std::sync::Arc<crate::recorder::PlatformExtractorRunner>,
}

impl FromRef<AppState> for ParseRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            auth_enabled: state.auth_service.is_some(),
            playback: state.playback_contexts.clone(),
            execution: state.credential_execution.clone(),
            admission: state.platform_admission.clone(),
            config_service: state.config_service.clone(),
            streamer_manager: state.streamer_manager.clone(),
            extractor_runner: state.extractor_runner.clone(),
        }
    }
}

/// Create the parse router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", post(parse_url))
        .route("/metadata", post(parse_metadata))
        .route("/batch", post(parse_url_batch))
        .route("/resolve", post(resolve_url))
        .route("/playback/renew", post(renew_playback))
}

/// The live danmu socket authenticates itself, like the other WebSockets, so
/// it sits outside the shared auth layer and accepts a `?token=` fallback.
pub fn danmu_router() -> Router<AppState> {
    Router::new().route("/ws", get(live_danmu_ws))
}

#[derive(Clone)]
pub struct LiveDanmuRouteState {
    auth_service: Option<std::sync::Arc<crate::api::auth_service::AuthService>>,
    parse: ParseRouteState,
    taps: std::sync::Arc<crate::danmu::DanmuTaps>,
}

impl FromRef<AppState> for LiveDanmuRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            auth_service: state.auth_service.clone(),
            parse: ParseRouteState::from_ref(state),
            taps: state.danmu_taps.clone(),
        }
    }
}

#[derive(serde::Deserialize)]
pub struct LiveDanmuQuery {
    /// A parse response's `danmu_handle`.
    handle: String,
    /// Session JWT or full-access API key, used only without an
    /// Authorization header.
    token: Option<String>,
}

/// Live chat of a parsed stream, as JSON text frames:
/// `{"type":"batch","items":[{"text","color","kind","user"}]}` at most every
/// 200 ms. The server reconnects to the platform on its own while the socket
/// is open.
///
/// A managed parse's handle is rechecked against its playback context when
/// the socket opens and on every 30 s heartbeat. After the upgrade, an
/// unusable socket closes with 4404 (unknown, expired or foreign handle, or
/// a managed playback that needs renewal), 4422 (no usable danmu
/// connection), 4429 (too many live danmu sockets) or 1011 (the check itself
/// failed; the same handle may work later). Client messages are ignored.
async fn live_danmu_ws(
    ws: WebSocketUpgrade,
    State(state): State<LiveDanmuRouteState>,
    ApiQuery(query): ApiQuery<LiveDanmuQuery>,
    headers: HeaderMap,
) -> ApiResult<impl IntoResponse> {
    use crate::api::auth_request::{AccessPolicy, authorize_request, run_authenticated_session};
    let principal = authorize_request(
        state.auth_service.as_ref(),
        &headers,
        query.token.as_deref(),
        AccessPolicy::Full,
    )
    .await?;
    let subject = principal
        .as_ref()
        .map(|principal| principal.claims.sub.as_str())
        .unwrap_or(super::LOCAL_ANONYMOUS_PRINCIPAL);
    let admitted = match state.parse.playback.get_danmu(&query.handle, subject) {
        Ok(target) => {
            match recheck_danmu_playback(&state.parse, target.playback_handle.as_deref(), subject)
                .await
            {
                Ok(()) => {
                    live::admit(&target, state.taps.clone()).map(|admitted| (admitted, target))
                }
                Err(refusal) => Err(refusal),
            }
        }
        Err(_) => Err(live::Refusal::UnknownHandle),
    };
    let subject = subject.to_owned();
    let parse = state.parse;
    // Socket client messages are ignored, so nothing larger than a close
    // frame needs to be accepted.
    let ws = ws.max_message_size(1024).max_frame_size(1024);
    Ok(ws.on_upgrade(move |socket| async move {
        let (admitted, target) = match admitted {
            Ok(admitted) => admitted,
            Err(refusal) => return live::refuse(socket, refusal).await,
        };
        let recheck = move || {
            let parse = parse.clone();
            let playback = target.playback_handle.clone();
            let subject = subject.clone();
            async move { recheck_danmu_playback(&parse, playback.as_deref(), &subject).await }
        };
        run_authenticated_session(
            state.auth_service,
            principal,
            AccessPolicy::Full,
            live::serve(socket, admitted, recheck),
        )
        .await
    }))
}

/// Run the playback account checks for a managed danmu target; unmanaged
/// targets (`playback` is `None`) have none.
async fn recheck_danmu_playback(
    state: &ParseRouteState,
    playback: Option<&str>,
    principal: &str,
) -> Result<(), live::Refusal> {
    let Some(playback) = playback else {
        return Ok(());
    };
    validate_playback(state, playback, principal)
        .await
        .map(|_| ())
        .map_err(|error| danmu_refusal(&error))
}

/// A playback that expired, belongs to someone else or needs renewal refuses
/// its danmu handle for good. Any other failure is the server's: the client
/// may retry the same handle, so it must not be told to renew playback.
fn danmu_refusal(error: &ApiError) -> live::Refusal {
    match error.code.as_str() {
        "PLAYBACK_CONTEXT_EXPIRED" | "PLAYBACK_CONTEXT_FORBIDDEN" | "PLAYBACK_RENEWAL_REQUIRED" => {
            debug!(code = %error.code, "live danmu refused: playback needs renewal");
            live::Refusal::UnknownHandle
        }
        _ => {
            warn!(code = %error.code, error = %error.message, "live danmu: playback check failed");
            live::Refusal::ServerError
        }
    }
}

#[derive(Default)]
struct ResolvedExtractorConfig {
    platform_id: Option<String>,
    cookies: Option<String>,
    platform_extras: Option<serde_json::Value>,
    platform_metadata: Option<platforms_parser::media::PlatformMetadata>,
    /// Mirrors the recording path so a parse preview uses the same extractor a session would.
    extractor: ExtractorSelection,
}

fn fresh_streamer_platform_metadata(
    url: &str,
    raw_metadata: Option<&str>,
) -> Option<platforms_parser::media::PlatformMetadata> {
    let platform = platforms_parser::extractor::factory::platform_name_for_url(url)?;
    crate::streamer::platform_metadata::StoredPlatformMetadata::fresh(
        raw_metadata,
        platform,
        crate::database::time::now_ms(),
    )
}

const MAX_PARSE_BATCH_SIZE: usize = 100;

fn validate_parse_batch_size(count: usize) -> ApiResult<()> {
    if count > MAX_PARSE_BATCH_SIZE {
        return Err(ApiError::validation(format!(
            "A batch may contain at most {MAX_PARSE_BATCH_SIZE} URLs"
        )));
    }
    Ok(())
}

#[utoipa::path(
    post,
    path = "/api/parse",
    tag = "parse",
    request_body = ParseUrlRequest,
    responses(
        (status = 200, description = "URL parsed", body = ParseUrlResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn parse_url(
    State(state): State<ParseRouteState>,
    identity: Option<Extension<AuthPrincipal>>,
    ApiJson(request): ApiJson<ParseUrlRequest>,
) -> ApiResult<(HeaderMap, Json<ParseUrlResponse>)> {
    let principal = super::request_principal(state.auth_enabled, identity)?;
    parse_one(&state, request, &principal)
        .await
        .map(|response| (super::private_response_headers(), Json(response)))
}

#[utoipa::path(
    post,
    path = "/api/parse/metadata",
    tag = "parse",
    request_body = ParseUrlRequest,
    responses(
        (status = 200, description = "Room metadata parsed", body = ParseMetadataResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn parse_metadata(
    State(state): State<ParseRouteState>,
    ApiJson(request): ApiJson<ParseUrlRequest>,
) -> ApiResult<(HeaderMap, Json<ParseMetadataResponse>)> {
    parse_metadata_one(&state, request)
        .await
        .map(|response| (super::private_response_headers(), Json(response)))
}

fn validate_parse_request(request: &ParseUrlRequest) -> ApiResult<()> {
    let has_headers = request.headers.as_ref().is_some_and(|h| !h.is_empty());
    if request.credential_id.is_some() && request.cookies.is_some() {
        return Err(ApiError::validation(
            "credential_id and cookies are mutually exclusive",
        ));
    }
    if request.credential_id.is_some() && has_headers {
        return Err(ApiError::validation(
            "credential_id and headers are mutually exclusive",
        ));
    }
    if has_headers || request.cookies.is_some() {
        let _ = srec_core::domain::direct_download::merge_cookies_into_headers(
            request.headers.as_ref(),
            request.cookies.as_deref(),
        )?;
    }
    Ok(())
}

async fn resolve_managed_config(
    state: &ParseRouteState,
    request: &ParseUrlRequest,
) -> ApiResult<Option<ManagedConfig>> {
    let has_headers = request.headers.as_ref().is_some_and(|h| !h.is_empty());
    let forced_direct = request
        .format
        .is_some_and(|f| f != srec_core::domain::direct_download::DirectStreamFormat::Auto);
    if request.cookies.is_some() || has_headers || forced_direct {
        return Ok(None);
    }
    managed_config(state, &request.url, request.credential_id.as_deref()).await
}

async fn parse_one(
    state: &ParseRouteState,
    mut request: ParseUrlRequest,
    principal: &str,
) -> ApiResult<ParseUrlResponse> {
    request.url = crate::domain::StreamerUrl::normalize_user_input(&request.url);
    validate_parse_request(&request)?;
    let deadline = OperationDeadline::default();
    tokio::time::timeout_at(deadline.instant(), async {
        if let Some(config) = resolve_managed_config(state, &request).await? {
            return extract_managed(state, principal, config, None, deadline).await;
        }
        let format = request.format.unwrap_or_default();
        match extract_unmanaged(
            state,
            &request.url,
            request.cookies,
            request.headers,
            format,
            deadline,
        )
        .await?
        {
            Ok(extracted) => Ok(build_unmanaged_parse_response(
                state,
                principal,
                &request.url,
                extracted,
            )),
            Err(message) => Ok(ParseUrlResponse::failure(message)),
        }
    })
    .await
    .map_err(|_| parse_deadline_error())?
}

async fn parse_metadata_one(
    state: &ParseRouteState,
    mut request: ParseUrlRequest,
) -> ApiResult<ParseMetadataResponse> {
    request.url = crate::domain::StreamerUrl::normalize_user_input(&request.url);
    validate_parse_request(&request)?;
    let deadline = OperationDeadline::default();
    tokio::time::timeout_at(deadline.instant(), async {
        if let Some(config) = resolve_managed_config(state, &request).await? {
            let extraction =
                execute_managed_extract(state, &config, None, deadline, StreamResolution::Skip)
                    .await?;
            return Ok(ParseMetadataResponse::from_media_info(extraction.value));
        }
        let format = request.format.unwrap_or_default();
        match extract_unmanaged(
            state,
            &request.url,
            request.cookies,
            request.headers,
            format,
            deadline,
        )
        .await?
        {
            Ok(extracted) => Ok(ParseMetadataResponse::from_media_info(extracted.media)),
            Err(message) => Ok(ParseMetadataResponse::failure(message)),
        }
    })
    .await
    .map_err(|_| parse_deadline_error())?
}

fn parse_deadline_error() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "CREDENTIAL_DEADLINE_EXCEEDED",
        "Platform admission or extraction deadline exceeded; retry later",
    )
}

struct ManagedConfig {
    platform_name: String,
    source: crate::api::playback_context::PlaybackSource,
    policy: crate::credentials::ResolvedCredentialPolicy,
    extras: Option<serde_json::Value>,
    platform_metadata: Option<platforms_parser::media::PlatformMetadata>,
    extractor: ExtractorSelection,
    /// The source's route; an account with its own route replaces it.
    route: crate::proxies::ResolvedRoute,
}

async fn managed_config(
    state: &ParseRouteState,
    url: &str,
    requested_profile: Option<&str>,
) -> ApiResult<Option<ManagedConfig>> {
    use crate::credentials::{CredentialOwner, CredentialSelection, ResolvedCredentialPolicy};
    let (owner, platform_id, platform_name, configured, extras, platform_metadata, extractor) =
        if let Some(streamer) = state
            .streamer_manager
            .get_streamer_by_url(url)
            .filter(|row| !row.is_deleted())
        {
            let config = state
                .config_service
                .get_config_for_streamer(&streamer.id)
                .await?;
            let platform = state
                .config_service
                .get_platform_config(&streamer.platform_config_id)
                .await?;
            let platform_metadata = fresh_streamer_platform_metadata(
                &streamer.url,
                streamer.platform_metadata.as_deref(),
            );
            (
                CredentialOwner::Streamer {
                    streamer_id: streamer.id.clone(),
                },
                streamer.platform_config_id.clone(),
                platform.platform_name,
                config.credential_policy.clone(),
                config.platform_extras.clone(),
                platform_metadata,
                config.extractor,
            )
        } else {
            // Without an explicit profile, anything short of a managed platform policy
            // belongs to the unmanaged path, which keeps its own URL and config handling.
            let page = match crate::domain::StreamerUrl::new(url) {
                Ok(page) => page,
                Err(_) if requested_profile.is_none() => return Ok(None),
                Err(_) => return Err(ApiError::validation("Invalid source URL")),
            };
            let Some(name) = crate::streamer::detect_platform_name(&page) else {
                if requested_profile.is_some() {
                    return Err(ApiError::validation(
                        "A profile requires an identified platform",
                    ));
                }
                return Ok(None);
            };
            let matches = state
                .config_service
                .list_platform_configs()
                .await?
                .into_iter()
                .filter(|row| row.platform_name.eq_ignore_ascii_case(name))
                .collect::<Vec<_>>();
            let selections: std::collections::HashMap<String, CredentialSelection> = state
                .config_service
                .list_credential_selections()
                .await?
                .into_iter()
                .filter(|stored| matches!(stored.owner, CredentialOwner::Platform { .. }))
                .map(|stored| (stored.platform_id, stored.selection))
                .collect();
            let platform = match matches.as_slice() {
                [platform] => platform,
                [] if requested_profile.is_none() => return Ok(None),
                [] => return Err(ApiError::validation("No matching platform configuration")),
                _ if requested_profile.is_none()
                    && matches
                        .iter()
                        .all(|platform| !selections.contains_key(&platform.id)) =>
                {
                    return Ok(None);
                }
                _ => {
                    return Err(ApiError::conflict(
                        "Platform name is ambiguous; register this URL with an explicit platform",
                    ));
                }
            };
            let owner = CredentialOwner::Platform {
                platform_id: platform.id.clone(),
            };
            let configured = selections
                .get(&platform.id)
                .filter(|selection| !matches!(selection, CredentialSelection::Inherit { .. }))
                .map(|selection| {
                    ResolvedCredentialPolicy::new(
                        platform.id.clone(),
                        owner.clone(),
                        selection.clone(),
                    )
                })
                .transpose()?;
            if requested_profile.is_none() && configured.is_none() {
                return Ok(None);
            }
            let extras = platform
                .platform_specific_config
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?;
            let extractor = unregistered_extractor(state, Some(platform)).await?;
            (
                owner,
                platform.id.clone(),
                platform.platform_name.clone(),
                configured,
                extras,
                None,
                extractor,
            )
        };
    let configured_generation = configured.as_ref().map(|policy| policy.generation.clone());
    let policy = if let Some(id) = requested_profile {
        if id.trim().is_empty() {
            return Err(ApiError::validation("credential_id must be nonblank"));
        }
        if !state
            .execution
            .repository()
            .accessible(&owner, &platform_id)
            .await?
            .iter()
            .any(|profile| profile.id == id)
        {
            return Err(ApiError::validation(
                "Credential profile is not accessible for this source",
            ));
        }
        let usage = match &configured {
            Some(policy) if !matches!(policy.selection, CredentialSelection::None) => {
                policy.selection.usage()
            }
            _ => {
                let layers = state
                    .execution
                    .repository()
                    .selection_layers(&owner, &platform_id)
                    .await?;
                srec_core::domain::credential::resolve_credential_usage(&platform_id, &layers)
            }
        };
        ResolvedCredentialPolicy::new(
            platform_id,
            owner.clone(),
            CredentialSelection::Fixed {
                usage,
                credential_id: id.to_owned(),
            },
        )?
    } else if let Some(policy) = configured {
        policy
    } else {
        return Ok(None);
    };
    Ok(Some(ManagedConfig {
        platform_name,
        source: crate::api::playback_context::PlaybackSource {
            url: url.to_owned(),
            owner,
            explicit_profile: requested_profile.map(str::to_owned),
            configured_generation,
        },
        policy,
        extras,
        platform_metadata,
        extractor,
        route: resolve_route_for_url(state, url).await?,
    }))
}

/// Whether a managed extraction should resolve every candidate stream URL.
#[derive(Copy, Clone)]
enum StreamResolution {
    /// Resolve all candidates so the playback proxy can serve any variant.
    ResolveAll,
    /// Keep only room metadata; skip per-stream resolution and playback limits.
    Skip,
}

async fn resolve_managed_streams(
    extractor: &dyn platforms_parser::extractor::platform_extractor::PlatformExtractor,
    media: &mut MediaInfo,
) -> Result<(), srec_recorder::RecorderError> {
    if media.streams.len() > crate::api::playback_context::MAX_PLAYBACK_STREAMS {
        return Err(srec_recorder::RecorderError::validation(
            "Too many playback stream candidates",
        ));
    }
    let mut resolved = Vec::new();
    let mut last_error = None;
    for mut stream in std::mem::take(&mut media.streams) {
        match extractor.get_url(&mut stream).await {
            Ok(()) => resolved.push(stream),
            Err(
                error
                @ (ExtractorError::Authentication { .. } | ExtractorError::RateLimited { .. }),
            ) => return Err(error.into()),
            Err(ExtractorError::NoStreamsFound) => {
                media.is_live = false;
                resolved.clear();
                break;
            }
            Err(error) => last_error = Some(error),
        }
    }
    if media.is_live
        && resolved.is_empty()
        && let Some(error) = last_error
    {
        return Err(error.into());
    }
    media.streams = resolved;
    Ok(())
}

async fn execute_managed_extract(
    state: &ParseRouteState,
    config: &ManagedConfig,
    binding: Option<&crate::credentials::CredentialBinding>,
    deadline: OperationDeadline,
    streams: StreamResolution,
) -> ApiResult<crate::credentials::CredentialExecution<MediaInfo>> {
    let extraction = state
        .execution
        .execute(
            &config.policy,
            binding,
            binding.is_none(),
            deadline,
            &config.route,
            |snapshot| {
                let url = config.source.url.clone();
                let (cookies, extras) = snapshot
                    .extraction_authentication(&config.platform_name, config.extras.clone());
                let platform_metadata = config.platform_metadata.clone();
                let factory = state
                    .extractor_runner
                    .extractor_factory_for_proxy(&snapshot.route.target)
                    .map(|factory| factory.with_platform_metadata(platform_metadata));
                let selection = config.extractor;
                async move {
                    let extractor = factory?
                        .create_extractor(&url, cookies, extras, selection)
                        .map_err(srec_recorder::RecorderError::from)?;
                    let mut media = extractor
                        .extract()
                        .await
                        .map_err(srec_recorder::RecorderError::from)?;
                    if matches!(streams, StreamResolution::ResolveAll) {
                        resolve_managed_streams(extractor.as_ref(), &mut media).await?;
                    }
                    // Only the provider's explicit login result replaces the
                    // account bundle. CDN cookies belong to their media variant.
                    let session_cookies = media
                        .extras
                        .as_mut()
                        .and_then(|extras| extras.remove("session_cookies"))
                        .filter(|cookies| !cookies.is_empty());
                    Ok(crate::credentials::Extracted {
                        preserve_health: !media.is_live || media.unrecordable.is_some(),
                        value: media,
                        session_cookies,
                    })
                }
            },
        )
        .await?;
    Ok(extraction)
}

async fn extract_managed(
    state: &ParseRouteState,
    principal: &str,
    config: ManagedConfig,
    binding: Option<&crate::credentials::CredentialBinding>,
    deadline: OperationDeadline,
) -> ApiResult<ParseUrlResponse> {
    let extraction = execute_managed_extract(
        state,
        &config,
        binding,
        deadline,
        StreamResolution::ResolveAll,
    )
    .await?;
    let is_live = extraction.value.is_live;
    let danmu = LiveDanmuTarget::resolve(
        &config.source.url,
        &extraction.value,
        extraction.snapshot.playback_danmu_cookies(),
        extraction.snapshot.route.clone(),
    );
    let playback = state.playback.insert(
        principal,
        config.source,
        extraction.snapshot,
        extraction.value,
    )?;
    let danmu_handle = danmu.map(|mut target| {
        target.playback_handle = Some(playback.handle.clone());
        state.playback.insert_danmu(principal, target)
    });
    Ok(ParseUrlResponse {
        playback: Some(playback),
        success: true,
        is_live,
        media_info: None,
        error: None,
        danmu_handle,
    })
}

pub(crate) async fn validate_playback(
    state: &ParseRouteState,
    handle: &str,
    principal: &str,
) -> ApiResult<std::sync::Arc<crate::api::playback_context::PlaybackData>> {
    use crate::api::playback_context::PlaybackError;
    let data = state.playback.get(handle, principal)?;
    let current = current_managed_config(state, &data.source).await?;
    if current.policy.generation != data.snapshot.binding.policy.generation
        || current.source.configured_generation != data.source.configured_generation
        || current.source.owner != data.source.owner
    {
        return Err(PlaybackError::RenewalRequired.into());
    }
    state
        .execution
        .repository()
        .validate_selection(&current.policy)
        .await
        .map_err(playback_profile_error)?;
    if let crate::credentials::CredentialIdentity::Profile { profile_id } =
        &data.snapshot.binding.identity
    {
        let profile = state
            .execution
            .repository()
            .get(profile_id)
            .await
            .map_err(playback_profile_error)?;
        if !profile.enabled || profile.revision as u64 != data.snapshot.binding.revision {
            return Err(PlaybackError::RenewalRequired.into());
        }
        if state
            .execution
            .repository()
            .health(profile_id)
            .await?
            .is_some_and(|health| {
                health.validity == crate::credentials::CredentialValidity::Invalid
            })
        {
            return Err(PlaybackError::RenewalRequired.into());
        }
    }
    Ok(data)
}

/// The managed configuration a playback context's source resolves to now. A
/// source that is no longer managed needs a fresh parse.
async fn current_managed_config(
    state: &ParseRouteState,
    source: &crate::api::playback_context::PlaybackSource,
) -> ApiResult<ManagedConfig> {
    Ok(
        managed_config(state, &source.url, source.explicit_profile.as_deref())
            .await
            .map_err(playback_resolution_error)?
            .ok_or(crate::api::playback_context::PlaybackError::RenewalRequired)?,
    )
}

fn playback_resolution_error(error: ApiError) -> ApiError {
    if matches!(
        error.status,
        axum::http::StatusCode::NOT_FOUND
            | axum::http::StatusCode::CONFLICT
            | axum::http::StatusCode::UNPROCESSABLE_ENTITY
    ) {
        crate::api::playback_context::PlaybackError::RenewalRequired.into()
    } else {
        error
    }
}

fn playback_profile_error(error: impl Into<crate::Error>) -> ApiError {
    match error.into() {
        crate::Error::Core(
            CoreError::NotFound { .. }
            | CoreError::CredentialProfile(
                crate::credentials::ProfileError::InvalidOwner
                | crate::credentials::ProfileError::SourceChanged
                | crate::credentials::ProfileError::StaleVersion,
            ),
        ) => crate::api::playback_context::PlaybackError::RenewalRequired.into(),
        error => ApiError::from(error),
    }
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RenewPlaybackRequest {
    pub playback_handle: String,
}

#[utoipa::path(post, path = "/api/parse/playback/renew", tag = "parse", request_body = RenewPlaybackRequest, responses((status = 200, body = ParseUrlResponse)), security(("bearer_auth" = [])))]
pub async fn renew_playback(
    State(state): State<ParseRouteState>,
    identity: Option<Extension<AuthPrincipal>>,
    ApiJson(request): ApiJson<RenewPlaybackRequest>,
) -> ApiResult<(HeaderMap, Json<ParseUrlResponse>)> {
    let principal = super::request_principal(state.auth_enabled, identity)?;
    let deadline = OperationDeadline::default();
    let response = tokio::time::timeout_at(deadline.instant(), async {
        let data = state.playback.get(&request.playback_handle, &principal)?;
        let config = current_managed_config(&state, &data.source).await?;
        extract_managed(
            &state,
            &principal,
            config,
            Some(&data.snapshot.binding),
            deadline,
        )
        .await
    })
    .await
    .map_err(|_| parse_deadline_error())??;
    Ok((super::private_response_headers(), Json(response)))
}

async fn admit_parse(
    state: &ParseRouteState,
    config: &ResolvedExtractorConfig,
    route: &crate::proxies::ResolvedRoute,
    deadline: OperationDeadline,
) -> ApiResult<()> {
    state
        .admission
        .admit(
            config.platform_id.as_deref().unwrap_or("unconfigured"),
            &route.key,
            deadline,
        )
        .await
        .map_err(|_| parse_deadline_error())
}

/// Unconfigured URLs share one admission bucket across unrelated hosts, so
/// only a stored platform's throttle delays its other callers on the route.
fn observe_parse_error(
    state: &ParseRouteState,
    platform_id: Option<&str>,
    route: &crate::proxies::ResolvedRoute,
    error: &ExtractorError,
) {
    if let Some(platform_id) = platform_id {
        state.admission.observe(platform_id, route, error);
    }
}

#[utoipa::path(
    post,
    path = "/api/parse/batch",
    tag = "parse",
    request_body = Vec<ParseUrlRequest>,
    responses(
        (status = 200, description = "URLs parsed", body = Vec<ParseUrlResponse>),
        (status = 422, description = "Batch exceeds 100 URLs", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn parse_url_batch(
    State(state): State<ParseRouteState>,
    identity: Option<Extension<AuthPrincipal>>,
    ApiJson(requests): ApiJson<Vec<ParseUrlRequest>>,
) -> ApiResult<(HeaderMap, Json<Vec<ParseUrlResponse>>)> {
    validate_parse_batch_size(requests.len())?;
    let principal = super::request_principal(state.auth_enabled, identity)?;
    let mut responses = Vec::new();
    for request in requests {
        responses.push(
            parse_one(&state, request, &principal)
                .await
                .unwrap_or_else(|error| ParseUrlResponse::failure(error.message)),
        );
    }
    Ok((super::private_response_headers(), Json(responses)))
}

#[utoipa::path(
    post,
    path = "/api/parse/resolve",
    tag = "parse",
    request_body = crate::api::models::ResolveUrlRequest,
    responses(
        (status = 200, description = "URL resolved", body = crate::api::models::ResolveUrlResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn resolve_url(
    State(state): State<ParseRouteState>,
    ApiJson(mut request): ApiJson<crate::api::models::ResolveUrlRequest>,
) -> ApiResult<(HeaderMap, Json<crate::api::models::ResolveUrlResponse>)> {
    request.url = crate::domain::StreamerUrl::normalize_user_input(&request.url);
    let deadline = OperationDeadline::default();
    let response = tokio::time::timeout_at(deadline.instant(), async {
        // Managed sources resolve every stream during parse; resolving one here
        // would extract without the account's credentials.
        if request.cookies.is_none() && managed_config(&state, &request.url, None).await?.is_some()
        {
            return Err(ApiError::conflict(
                "Managed playback streams are resolved during parse; parse the source again",
            ));
        }
        resolve_one(&state, request, deadline).await
    })
    .await
    .map_err(|_| parse_deadline_error())??;
    Ok((super::private_response_headers(), response))
}

async fn resolve_one(
    state: &ParseRouteState,
    request: crate::api::models::ResolveUrlRequest,
    deadline: OperationDeadline,
) -> ApiResult<Json<crate::api::models::ResolveUrlResponse>> {
    if request.url.is_empty() {
        return Ok(Json(crate::api::models::ResolveUrlResponse::failure(
            "URL cannot be empty",
        )));
    }

    // Deserialize stream_info from Value to StreamInfo
    let mut stream_info: platforms_parser::media::StreamInfo =
        match serde_json::from_value(request.stream_info) {
            Ok(info) => info,
            Err(e) => {
                return Ok(Json(crate::api::models::ResolveUrlResponse::failure(
                    format!("Invalid stream_info: {}", e),
                )));
            }
        };

    // Direct FLV/HLS streams already carry their resolved playback URL.
    if stream_info
        .extras
        .as_ref()
        .and_then(|v| v.get("direct"))
        .and_then(|v| v.as_str())
        == Some("true")
        && !stream_info.url.is_empty()
    {
        return match serde_json::to_value(&stream_info) {
            Ok(val) => Ok(Json(crate::api::models::ResolveUrlResponse {
                success: true,
                stream_info: Some(val),
                error: None,
            })),
            Err(e) => Ok(Json(crate::api::models::ResolveUrlResponse::failure(
                format!("Failed to serialize direct stream info: {}", e),
            ))),
        };
    }

    let (extractor_config, route) =
        resolve_url_config(state, &request.url, request.cookies.clone()).await?;
    let extractor_factory = state
        .extractor_runner
        .extractor_factory_for_proxy(&route.target)?
        .with_platform_metadata(extractor_config.platform_metadata.clone());
    admit_parse(state, &extractor_config, &route, deadline).await?;

    let platform_id = extractor_config.platform_id.clone();
    let extractor = match extractor_factory.create_extractor(
        &request.url,
        extractor_config.cookies,
        extractor_config.platform_extras,
        extractor_config.extractor,
    ) {
        Ok(ext) => ext,
        Err(e) => {
            return Ok(Json(crate::api::models::ResolveUrlResponse::failure(
                format!("Failed to create extractor: {}", e),
            )));
        }
    };

    // Call get_url
    match extractor.get_url(&mut stream_info).await {
        Ok(_) => match serde_json::to_value(&stream_info) {
            Ok(val) => Ok(Json(crate::api::models::ResolveUrlResponse {
                success: true,
                stream_info: Some(val),
                error: None,
            })),
            Err(e) => Ok(Json(crate::api::models::ResolveUrlResponse::failure(
                format!("Failed to serialize updated stream info: {}", e),
            ))),
        },
        Err(e) => {
            observe_parse_error(state, platform_id.as_deref(), &route, &e);
            Ok(Json(crate::api::models::ResolveUrlResponse::failure(
                format!("Failed to resolve URL: {}", e),
            )))
        }
    }
}

struct UnmanagedExtraction {
    media: MediaInfo,
    cookies: Option<String>,
    route: crate::proxies::ResolvedRoute,
}

fn unmanaged_extract_error_message(error: &ExtractorError) -> String {
    match error {
        ExtractorError::StreamerNotFound => "Streamer not found".to_string(),
        ExtractorError::StreamerBanned => "Streamer is banned".to_string(),
        ExtractorError::AgeRestrictedContent => "Content is age-restricted".to_string(),
        ExtractorError::RegionLockedContent => "Content is region-locked".to_string(),
        ExtractorError::PrivateContent => "Content is private".to_string(),
        ExtractorError::NoStreamsFound => "Streamer is offline (no streams found)".to_string(),
        _ => format!("Extraction failed: {error}"),
    }
}

/// Probe a direct FLV or HLS (M3U8) stream URL through the same SSRF and
/// redirect guard used by `/api/stream-proxy`, returning a `MediaInfo` ready
/// for the built-in player.
async fn probe_direct_media(
    state: &ParseRouteState,
    raw_url: &str,
    headers: &std::collections::BTreeMap<String, String>,
    requested_format: srec_core::domain::direct_download::DirectStreamFormat,
    route: &crate::proxies::ResolvedRoute,
) -> Result<MediaInfo, String> {
    use platforms_parser::media::{MediaFormat, StreamFormat, StreamInfo};
    use srec_core::domain::direct_download::{ResolvedStreamFormat, validate_direct_url};

    let target = validate_direct_url(raw_url).map_err(|e| e.to_string())?;
    let allow_private_targets = state
        .config_service
        .get_cached_global_config()
        .await
        .map(|cfg| cfg.stream_proxy_allow_private_targets)
        .unwrap_or(false);

    let client = super::stream_proxy::stream_proxy_client(allow_private_targets, &route.target)
        .map_err(|e| e.message)?;
    let header_map =
        crate::direct_download::build_probe_headers(headers).map_err(|e| e.to_string())?;
    let response = super::stream_proxy::fetch_upstream(
        &client,
        target.clone(),
        &header_map,
        allow_private_targets,
    )
    .await
    .map_err(|e| e.message)?;

    let mut probe =
        crate::direct_download::inspect_direct_response(&target, response, requested_format)
            .await
            .map_err(|e| e.to_string())?;

    // Master playlists do not carry `#EXT-X-ENDLIST` themselves; probe the
    // highest-bandwidth variant through the same SSRF guard so the player
    // knows whether the source is live or VOD. Strip origin-scoped credentials
    // if the variant points to a different origin.
    if probe.format == ResolvedStreamFormat::Hls
        && probe.is_live.is_none()
        && let Some(best_variant) = probe.variants.first()
        && let Ok(variant_url) = validate_direct_url(&best_variant.url)
    {
        let variant_headers = if srec_core::utils::ssrf::same_origin(&target, &variant_url) {
            header_map.clone()
        } else {
            srec_core::utils::ssrf::cross_origin_safe_headers(&header_map)
        };
        if let Ok(variant_resp) = super::stream_proxy::fetch_upstream(
            &client,
            variant_url.clone(),
            &variant_headers,
            allow_private_targets,
        )
        .await
            && let Ok(variant_probe) = crate::direct_download::inspect_direct_response(
                &variant_url,
                variant_resp,
                srec_core::domain::direct_download::DirectStreamFormat::Hls,
            )
            .await
        {
            probe.is_live = variant_probe.is_live;
        }
    }

    let needs_headers = !headers.is_empty();
    let direct_extras = serde_json::json!({ "direct": "true" });

    let streams = match probe.format {
        ResolvedStreamFormat::Flv => vec![
            StreamInfo::builder(probe.final_url.clone(), StreamFormat::Flv, MediaFormat::Flv)
                .quality("Source")
                .priority(1)
                .is_headers_needed(needs_headers)
                .extras(direct_extras)
                .build(),
        ],
        ResolvedStreamFormat::Hls => {
            let mut list = Vec::new();
            if probe.variants.is_empty() {
                list.push(
                    StreamInfo::builder(
                        probe.final_url.clone(),
                        StreamFormat::Hls,
                        MediaFormat::Ts,
                    )
                    .quality("Source")
                    .priority(1)
                    .is_headers_needed(needs_headers)
                    .extras(direct_extras)
                    .build(),
                );
            } else {
                list.push(
                    StreamInfo::builder(
                        probe.final_url.clone(),
                        StreamFormat::Hls,
                        MediaFormat::Ts,
                    )
                    .quality("Auto")
                    .priority(1)
                    .is_headers_needed(needs_headers)
                    .extras(direct_extras.clone())
                    .build(),
                );
                for (idx, variant) in probe.variants.iter().enumerate() {
                    let quality = variant.resolution.clone().unwrap_or_else(|| {
                        if variant.bandwidth > 0 {
                            format!("{} kbps", variant.bandwidth / 1000)
                        } else {
                            format!("Variant {}", idx + 1)
                        }
                    });
                    let mut builder = StreamInfo::builder(
                        variant.url.clone(),
                        StreamFormat::Hls,
                        MediaFormat::Ts,
                    )
                    .quality(quality)
                    .bitrate(variant.bandwidth)
                    .priority((idx + 2) as u32)
                    .is_headers_needed(needs_headers)
                    .extras(direct_extras.clone());
                    if let Some(codec) = variant.codecs.as_deref() {
                        builder = builder.codec(codec);
                    }
                    if let Some(fps) = variant.frame_rate {
                        builder = builder.fps(fps);
                    }
                    list.push(builder.build());
                }
            }
            list
        }
    };

    let mut media_builder = MediaInfo::builder(
        raw_url.to_owned(),
        probe.suggested_name,
        target.host_str().unwrap_or("Direct Stream"),
    )
    .is_live(probe.is_live.unwrap_or(true))
    .streams(streams);

    if !headers.is_empty() {
        media_builder = media_builder.headers(
            headers
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        );
    }

    Ok(media_builder.build())
}

/// Resolve and extract media info for an unmanaged parse request.
async fn extract_unmanaged(
    state: &ParseRouteState,
    url: &str,
    explicit_cookies: Option<String>,
    explicit_headers: Option<std::collections::BTreeMap<String, String>>,
    requested_format: srec_core::domain::direct_download::DirectStreamFormat,
    deadline: OperationDeadline,
) -> ApiResult<Result<UnmanagedExtraction, String>> {
    use srec_core::domain::direct_download::{
        DirectStreamFormat, merge_cookies_into_headers, validate_direct_url,
    };

    if url.is_empty() {
        return Ok(Err("URL cannot be empty".to_string()));
    }

    let merged_headers =
        merge_cookies_into_headers(explicit_headers.as_ref(), explicit_cookies.as_deref())?;
    let has_custom_headers = explicit_headers.as_ref().is_some_and(|h| !h.is_empty());

    let (extractor_config, route) = resolve_url_config(state, url, explicit_cookies).await?;

    let parsed_direct_url = validate_direct_url(url).ok();
    let is_known_platform = extractor_config.platform_id.is_some();
    let url_looks_direct = parsed_direct_url
        .as_ref()
        .is_some_and(|u| crate::direct_download::detect_format_from_url(u).is_some());
    let force_direct = requested_format != DirectStreamFormat::Auto
        || (!is_known_platform && (url_looks_direct || has_custom_headers));

    if force_direct {
        return match probe_direct_media(state, url, &merged_headers, requested_format, &route).await
        {
            Ok(media) => Ok(Ok(UnmanagedExtraction {
                media,
                cookies: extractor_config.cookies,
                route,
            })),
            Err(message) => Ok(Err(message)),
        };
    }

    let extractor_factory = state
        .extractor_runner
        .extractor_factory_for_proxy(&route.target)?
        .with_platform_metadata(extractor_config.platform_metadata.clone());
    admit_parse(state, &extractor_config, &route, deadline).await?;

    debug!("Parsing URL: {}", url);

    let extractor = match extractor_factory.create_extractor(
        url,
        extractor_config.cookies.clone(),
        extractor_config.platform_extras,
        extractor_config.extractor,
    ) {
        Ok(ext) => ext,
        Err(ExtractorError::UnsupportedExtractor) => {
            // Fall back to direct FLV/HLS probing for extensionless stream URLs.
            if let Ok(media) = probe_direct_media(
                state,
                url,
                &merged_headers,
                DirectStreamFormat::Auto,
                &route,
            )
            .await
            {
                return Ok(Ok(UnmanagedExtraction {
                    media,
                    cookies: extractor_config.cookies,
                    route,
                }));
            }
            warn!("Unsupported platform for URL: {}", url);
            return Ok(Err("Unsupported platform".to_string()));
        }
        Err(e) => {
            warn!("Failed to create extractor for URL {}: {}", url, e);
            return Ok(Err(format!("Failed to create extractor: {e}")));
        }
    };

    match extractor.extract().await {
        Ok(media) => {
            debug!(
                "Successfully extracted media info for {}: is_live={}, streams={}",
                url,
                media.is_live,
                media.streams.len()
            );
            Ok(Ok(UnmanagedExtraction {
                media,
                cookies: extractor_config.cookies,
                route,
            }))
        }
        Err(e) => {
            // If no built-in platform claimed the URL (e.g. Streamlink fallback
            // failed on an extensionless direct FLV/HLS stream), try probing
            // directly before surfacing the extraction error.
            if !is_known_platform
                && let Ok(media) = probe_direct_media(
                    state,
                    url,
                    &merged_headers,
                    DirectStreamFormat::Auto,
                    &route,
                )
                .await
            {
                return Ok(Ok(UnmanagedExtraction {
                    media,
                    cookies: extractor_config.cookies,
                    route,
                }));
            }
            debug!("Failed to extract media info for {}: {}", url, e);
            observe_parse_error(state, extractor_config.platform_id.as_deref(), &route, &e);
            Ok(Err(unmanaged_extract_error_message(&e)))
        }
    }
}

fn build_unmanaged_parse_response(
    state: &ParseRouteState,
    principal: &str,
    url: &str,
    extracted: UnmanagedExtraction,
) -> ParseUrlResponse {
    let media_info_value = match extracted.media.to_value() {
        Ok(v) => v,
        Err(e) => {
            warn!("Failed to serialize media info: {}", e);
            return ParseUrlResponse::failure(format!("Failed to serialize media info: {e}"));
        }
    };

    let danmu_handle =
        LiveDanmuTarget::resolve(url, &extracted.media, extracted.cookies, extracted.route)
            .map(|target| state.playback.insert_danmu(principal, target));

    ParseUrlResponse {
        playback: None,
        success: true,
        is_live: extracted.media.is_live,
        media_info: Some(media_info_value),
        error: None,
        danmu_handle,
    }
}

/// What configures a URL.
enum UrlOwner {
    /// A registered streamer and its merged configuration.
    Streamer {
        platform_id: String,
        config: std::sync::Arc<crate::config::MergedConfig>,
        platform_metadata: Option<platforms_parser::media::PlatformMetadata>,
    },
    /// The stored platform the URL belongs to, if any.
    Platform(Option<Box<crate::database::models::PlatformConfigDbModel>>),
}

/// The owner of `url` and the route requests for it take: a registered
/// streamer's, else the route of the platform the URL belongs to, else the
/// global route. A route that cannot be resolved fails the request rather
/// than connecting directly.
async fn resolve_url_owner(
    state: &ParseRouteState,
    url: &str,
) -> ApiResult<(UrlOwner, crate::proxies::ResolvedRoute)> {
    let config_service = &state.config_service;

    // A streamer marked deleted still owns its url until the reaper removes the
    // row, but its configuration is no longer the user's; resolve as if the url
    // belonged to no streamer.
    if let Some(streamer) = state
        .streamer_manager
        .get_streamer_by_url(url)
        .filter(|streamer| !streamer.is_deleted())
    {
        let config = config_service.get_config_for_streamer(&streamer.id).await?;
        let route = config.proxy_route.clone();
        let owner = UrlOwner::Streamer {
            platform_id: streamer.platform_config_id.clone(),
            config,
            platform_metadata: fresh_streamer_platform_metadata(
                &streamer.url,
                streamer.platform_metadata.as_deref(),
            ),
        };
        return Ok((owner, route));
    }

    use crate::domain::value_objects::StreamerUrl;
    let platform = match StreamerUrl::new(url)
        .ok()
        .and_then(|url| crate::streamer::detect_platform_name(&url).map(str::to_owned))
    {
        Some(platform_name) => config_service
            .list_platform_configs()
            .await?
            .into_iter()
            .find(|config| config.platform_name.eq_ignore_ascii_case(&platform_name)),
        None => None,
    };
    let route = config_service
        .resolve_scope_route(platform.as_ref().map(|platform| platform.id.as_str()))
        .await?;
    Ok((UrlOwner::Platform(platform.map(Box::new)), route))
}

/// Resolve the extractor configuration and route for an unmanaged request.
///
/// Explicit request cookies, if any, are the only authentication. A registered
/// streamer supplies the extractor settings; otherwise the matching platform
/// configuration.
async fn resolve_url_config(
    state: &ParseRouteState,
    url: &str,
    explicit_cookies: Option<String>,
) -> ApiResult<(ResolvedExtractorConfig, crate::proxies::ResolvedRoute)> {
    let (owner, route) = resolve_url_owner(state, url).await?;
    let extractor_config = match owner {
        UrlOwner::Streamer {
            platform_id,
            config,
            platform_metadata,
        } => ResolvedExtractorConfig {
            platform_id: Some(platform_id),
            cookies: explicit_cookies,
            // The resolver already removed account fields from these extras.
            platform_extras: config.platform_extras.clone(),
            platform_metadata,
            extractor: config.extractor,
        },
        UrlOwner::Platform(platform) => {
            let extractor = unregistered_extractor(state, platform.as_deref()).await?;
            let platform_extras = platform.as_ref().and_then(|platform| {
                let raw = platform.platform_specific_config.as_deref()?;
                match serde_json::from_str(raw) {
                    Ok(extras) => Some(crate::credentials::isolate_platform_authentication_extras(
                        &platform.platform_name,
                        extras,
                    )),
                    Err(error) => {
                        warn!(
                            %error,
                            platform_id = %platform.id,
                            "Ignoring invalid platform extras while parsing URL"
                        );
                        None
                    }
                }
            });
            ResolvedExtractorConfig {
                platform_id: platform.map(|platform| platform.id),
                cookies: explicit_cookies,
                platform_extras,
                platform_metadata: None,
                extractor,
            }
        }
    };
    Ok((extractor_config, route))
}

/// The extractor a streamer registered on `platform` would start with: the
/// platform's setting, else the global default. As in the config resolver, a
/// blank or unrecognized name defers to the next layer.
async fn unregistered_extractor(
    state: &ParseRouteState,
    platform: Option<&crate::database::models::PlatformConfigDbModel>,
) -> ApiResult<ExtractorSelection> {
    use crate::config::parse_extractor;
    if let Some(selection) = parse_extractor(
        platform.and_then(|platform| platform.extractor.as_deref()),
        "platform",
    ) {
        return Ok(selection);
    }
    let global = state.config_service.get_cached_global_config().await?;
    Ok(parse_extractor(global.default_extractor.as_deref(), "global").unwrap_or_default())
}

/// The route requests for `url` take; see [`resolve_url_owner`].
pub(super) async fn resolve_route_for_url(
    state: &ParseRouteState,
    url: &str,
) -> ApiResult<crate::proxies::ResolvedRoute> {
    Ok(resolve_url_owner(state, url).await?.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ConfigEventBroadcaster, ConfigService};
    use crate::credentials::CredentialProviderRegistry;
    use crate::database::repositories::credential_selections::test_support::set_platform_selection;
    use crate::database::repositories::{SqlxConfigRepository, SqlxStreamerRepository};
    use crate::database::{init_pool_with_size, run_migrations};
    use crate::streamer::StreamerManager;
    use std::sync::Arc;

    #[test]
    fn playback_invalidation_requests_renewal_but_preserves_infrastructure_errors() {
        use axum::http::StatusCode;
        for status in [
            StatusCode::NOT_FOUND,
            StatusCode::CONFLICT,
            StatusCode::UNPROCESSABLE_ENTITY,
        ] {
            let error =
                playback_resolution_error(ApiError::new(status, "INVALID_SCOPE", "scope retired"));
            assert_eq!(error.status, StatusCode::CONFLICT);
            assert_eq!(error.code, "PLAYBACK_RENEWAL_REQUIRED");
        }
        for status in [
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            let error = playback_resolution_error(ApiError::new(
                status,
                "INFRASTRUCTURE_FAILURE",
                "retry later",
            ));
            assert_eq!(error.status, status);
            assert_eq!(error.code, "INFRASTRUCTURE_FAILURE");
        }
        let retired = playback_profile_error(crate::credentials::ProfileError::InvalidOwner);
        assert_eq!(retired.code, "PLAYBACK_RENEWAL_REQUIRED");
        let database = playback_profile_error(crate::Error::database("database unavailable"));
        assert_eq!(database.status, StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn only_playback_invalidation_refuses_a_danmu_handle() {
        use crate::api::playback_context::PlaybackError;
        for error in [
            PlaybackError::Expired,
            PlaybackError::Forbidden,
            PlaybackError::RenewalRequired,
        ] {
            assert_eq!(danmu_refusal(&error.into()), live::Refusal::UnknownHandle);
        }
        let database = ApiError::from(crate::Error::database("database unavailable"));
        assert_eq!(danmu_refusal(&database), live::Refusal::ServerError);
    }

    #[tokio::test]
    async fn playback_revalidates_principal_profile_revision_and_current_policy() {
        use crate::credentials::{
            CredentialBinding, CredentialIdentity, CredentialMaterial, CredentialSelection,
            CredentialSnapshot,
        };
        let pool = init_pool_with_size("sqlite::memory:", 1).await.unwrap();
        run_migrations(&pool).await.unwrap();
        let execution = test_execution(&pool);
        let profile = execution
            .repository()
            .create(
                "platform-bilibili",
                "Account",
                true,
                &CredentialMaterial {
                    cookies: "session=private".into(),
                    refresh_token: None,
                    access_token: None,
                    reauth_config: None,
                },
                &crate::proxies::ProxyRoute::Inherit,
            )
            .await
            .unwrap();
        let selection = CredentialSelection::Fixed {
            usage: None,
            credential_id: profile.id.clone(),
        };
        set_platform_selection(&pool, "platform-bilibili", &selection).await;
        let state = route_state(&pool, execution);
        let config = managed_config(&state, STREAMER_URL, None)
            .await
            .unwrap()
            .unwrap();
        let snapshot = CredentialSnapshot {
            binding: CredentialBinding {
                identity: CredentialIdentity::Profile {
                    profile_id: profile.id.clone(),
                },
                revision: profile.revision as u64,
                epoch: 0,
                policy: config.policy,
            },
            material: profile.material().unwrap(),
            route: crate::proxies::ResolvedRoute::default(),
            forward_cookies_to_media: true,
        };
        let (_, _, media) =
            crate::api::playback_context::test_bundle("https://cdn.test/master?signature=private");
        let context = state
            .playback
            .insert("alice", config.source, snapshot, media)
            .unwrap();
        assert_eq!(
            validate_playback(&state, &context.handle, "bob")
                .await
                .err()
                .unwrap()
                .status,
            axum::http::StatusCode::FORBIDDEN
        );
        assert!(
            validate_playback(&state, &context.handle, "alice")
                .await
                .is_ok()
        );
        let renamed = state
            .execution
            .repository()
            .update(
                &profile.id,
                profile.version,
                Some("Renamed"),
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert!(
            validate_playback(&state, &context.handle, "alice")
                .await
                .is_ok(),
            "label-only edits keep a bound bundle current"
        );
        let replacement = CredentialMaterial {
            cookies: "session=replacement".into(),
            refresh_token: None,
            access_token: None,
            reauth_config: None,
        };
        state
            .execution
            .repository()
            .update(
                &profile.id,
                renamed.version,
                None,
                None,
                Some(&replacement),
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            validate_playback(&state, &context.handle, "alice")
                .await
                .err()
                .unwrap()
                .code,
            "PLAYBACK_RENEWAL_REQUIRED"
        );
        // Policy invalidation is independent of material revision checks.
        set_platform_selection(&pool, "platform-bilibili", &CredentialSelection::None).await;
        assert_eq!(
            validate_playback(&state, &context.handle, "alice")
                .await
                .err()
                .unwrap()
                .code,
            "PLAYBACK_RENEWAL_REQUIRED"
        );
    }
    fn test_execution(
        pool: &sqlx::SqlitePool,
    ) -> Arc<crate::credentials::CredentialExecutionService> {
        Arc::new(crate::credentials::CredentialExecutionService::new(
            Arc::new(
                crate::database::repositories::CredentialProfileRepository::new(
                    pool.clone(),
                    pool.clone(),
                ),
            ),
            Arc::new(CredentialProviderRegistry::new()),
        ))
    }
    fn route_state(
        pool: &sqlx::SqlitePool,
        execution: Arc<crate::credentials::CredentialExecutionService>,
    ) -> ParseRouteState {
        let streamers = Arc::new(SqlxStreamerRepository::new(pool.clone(), pool.clone()));
        ParseRouteState {
            auth_enabled: false,
            playback: Arc::new(crate::api::playback_context::PlaybackContextService::default()),
            execution,
            admission: Arc::new(crate::credentials::PlatformAdmission::from_config(
                &crate::monitor::MonitorConfig::default(),
            )),
            config_service: Arc::new(ConfigService::new(
                Arc::new(SqlxConfigRepository::new(pool.clone(), pool.clone())),
                streamers.clone(),
            )),
            streamer_manager: Arc::new(StreamerManager::new(
                streamers,
                ConfigEventBroadcaster::new(),
            )),
            extractor_runner: Arc::new(crate::recorder::PlatformExtractorRunner::default()),
        }
    }
    const STREAMER_URL: &str = "https://live.bilibili.com/1";

    #[tokio::test]
    async fn unmanaged_sources_fall_through_to_the_unmanaged_parse_path() {
        let pool = init_pool_with_size("sqlite::memory:", 1).await.unwrap();
        run_migrations(&pool).await.unwrap();
        let state = route_state(&pool, test_execution(&pool));
        let unregistered = "https://live.bilibili.com/2";
        // The unmanaged path ignores malformed extras and invalid URLs, and picks the
        // first case-insensitive platform match. None of these may fail here.
        sqlx::query("UPDATE platform_config SET platform_specific_config = 'not json' WHERE id = 'platform-bilibili'")
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO platform_config (id, platform_name) VALUES ('platform-bilibili-upper', 'BILIBILI')")
            .execute(&pool).await.unwrap();
        assert!(
            managed_config(&state, unregistered, None)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            managed_config(&state, "not a url", None)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            managed_config(&state, "not a url", Some("profile"))
                .await
                .err()
                .unwrap()
                .status,
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );
        // A managed policy on either case variant makes the platform ambiguous.
        set_platform_selection(
            &pool,
            "platform-bilibili-upper",
            &crate::credentials::CredentialSelection::None,
        )
        .await;
        assert_eq!(
            managed_config(&state, unregistered, None)
                .await
                .err()
                .unwrap()
                .status,
            axum::http::StatusCode::CONFLICT
        );
    }

    #[tokio::test]
    async fn oversized_parse_batch_is_rejected_before_async_extraction_or_credentials() {
        assert!(validate_parse_batch_size(0).is_ok());
        assert!(validate_parse_batch_size(MAX_PARSE_BATCH_SIZE).is_ok());
        let pool = init_pool_with_size("sqlite::memory:", 1).await.unwrap();
        let state = route_state(&pool, test_execution(&pool));
        let request = ParseUrlRequest {
            credential_id: None,
            url: STREAMER_URL.to_string(),
            cookies: None,
            headers: None,
            format: None,
        };
        // Occupying the only connection would suspend a premature configuration/credential
        // lookup. The invalid batch must finish in its first poll instead.
        let connection = pool.acquire().await.unwrap();
        let mut response = Box::pin(parse_url_batch(
            State(state),
            None,
            ApiJson(vec![request; MAX_PARSE_BATCH_SIZE + 1]),
        ));
        match futures::poll!(response.as_mut()) {
            std::task::Poll::Ready(Err(error)) => {
                assert_eq!(error.status, axum::http::StatusCode::UNPROCESSABLE_ENTITY)
            }
            _ => panic!("invalid batch must be rejected before processing any URL"),
        }
        drop(response);
        drop(connection);
        pool.close().await;
    }

    /// An unregistered URL is previewed with the extractor its platform's
    /// streamers would start with.
    #[tokio::test]
    async fn an_unregistered_url_is_previewed_with_its_platforms_extractor() {
        let pool = init_pool_with_size("sqlite::memory:", 1).await.unwrap();
        run_migrations(&pool).await.unwrap();
        let state = route_state(&pool, test_execution(&pool));
        let mut platform = state
            .config_service
            .get_platform_config("platform-bilibili")
            .await
            .unwrap();
        platform.extractor = Some("streamlink".to_string());
        state
            .config_service
            .update_platform_config(&platform)
            .await
            .unwrap();
        let (preview, _) = resolve_url_config(&state, STREAMER_URL, None)
            .await
            .unwrap();
        assert_eq!(preview.extractor, ExtractorSelection::Streamlink);
    }
}
