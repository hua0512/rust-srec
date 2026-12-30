//! Profile management exposes metadata; material is accepted only as input.

use std::collections::HashMap;

use axum::{
    Extension, Json, Router,
    extract::{FromRef, State},
    http::HeaderMap,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::api::extract::{ApiJson, ApiPath, ApiQuery};
use crate::api::{
    auth_service::AuthPrincipal,
    error::{ApiError, ApiResult},
    server::AppState,
};
use crate::credentials::login_sessions::{
    CredentialLoginGenerated, CredentialLoginReceipt, CredentialLoginTarget,
};
use crate::credentials::{
    CredentialAttention, CredentialMaterial, CredentialOwner, CredentialProfile,
    CredentialProfileHealth, CredentialProfileSummary, OperationDeadline, ProfileReferences,
    ProviderCapabilities,
};
use crate::credentials::{CredentialSelection, ResolvedCredentialPolicy};
use crate::database::repositories::credential_profiles::ProfileEdit;

#[derive(Clone)]
pub struct CredentialProfileRouteState {
    config_service: std::sync::Arc<
        crate::config::ConfigService<
            crate::database::repositories::SqlxConfigRepository,
            crate::database::repositories::SqlxStreamerRepository,
        >,
    >,
    credential_profiles: std::sync::Arc<crate::database::repositories::CredentialProfileRepository>,
    credential_service: std::sync::Arc<crate::credentials::CredentialProviderRegistry>,
    credential_execution: std::sync::Arc<crate::credentials::CredentialExecutionService>,
    credential_login_sessions:
        std::sync::Arc<crate::credentials::login_sessions::CredentialLoginSessions>,
    auth_service: Option<std::sync::Arc<crate::api::auth_service::AuthService>>,
}

impl FromRef<AppState> for CredentialProfileRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            config_service: state.config_service.clone(),
            credential_profiles: state.credential_profiles.clone(),
            credential_service: state.credential_service.clone(),
            credential_execution: state.credential_execution.clone(),
            credential_login_sessions: state.credential_login_sessions.clone(),
            auth_service: state.auth_service.clone(),
        }
    }
}

/// A scope's selection on one platform. A template selects per platform, so
/// the platform is named even where the scope implies it.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct ProfileScopeQuery {
    pub scope_type: String,
    pub scope_id: String,
    pub platform_id: String,
}

/// Accounts belong to a platform, so every scope that selects them reads the
/// same list.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct PlatformProfilesQuery {
    pub platform_id: String,
}

impl ProfileScopeQuery {
    fn owner(&self) -> ApiResult<CredentialOwner> {
        if self.scope_id.trim().is_empty() || self.platform_id.trim().is_empty() {
            return Err(ApiError::validation("scope and platform IDs are required"));
        }
        match self.scope_type.as_str() {
            "platform" => Ok(CredentialOwner::Platform {
                platform_id: self.scope_id.clone(),
            }),
            "template" => Ok(CredentialOwner::Template {
                template_id: self.scope_id.clone(),
            }),
            "streamer" => Ok(CredentialOwner::Streamer {
                streamer_id: self.scope_id.clone(),
            }),
            _ => Err(ApiError::validation("unknown credential owner type")),
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateProfileRequest {
    pub platform_id: String,
    pub label: String,
    pub enabled: bool,
    #[schema(value_type = crate::api::schemas::CredentialMaterial)]
    pub material: CredentialMaterial,
    /// The account's own route, used by every request made with it;
    /// `inherit`, the default, follows the recording using the account.
    #[serde(default)]
    #[schema(value_type = crate::api::schemas::ProxyRoute)]
    pub proxy_route: crate::proxies::ProxyRoute,
    /// For a Streamlink account, the sites it is for, as host names or URLs.
    /// Streamlink streamers on them that choose no account use it.
    #[serde(default)]
    pub sites: Vec<String>,
}
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateProfileRequest {
    pub expected_version: i64,
    pub label: Option<String>,
    pub enabled: Option<bool>,
    #[schema(value_type = Option<crate::api::schemas::CredentialMaterial>)]
    pub replacement: Option<CredentialMaterial>,
    /// Replaces the account's own route; omitting it keeps it.
    #[serde(default)]
    #[schema(value_type = Option<crate::api::schemas::ProxyRoute>)]
    pub proxy_route: Option<crate::proxies::ProxyRoute>,
    /// Replaces a Streamlink account's sites; omitting them keeps them.
    #[serde(default)]
    pub sites: Option<Vec<String>>,
}
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteProfileRequest {
    pub expected_version: i64,
}
#[derive(Debug, Serialize, ToSchema)]
pub struct ProfileCapabilities {
    pub validate: bool,
    pub refresh: bool,
    pub qr_login: bool,
}
#[derive(Debug, Serialize, ToSchema)]
pub struct ProfileDetail {
    #[schema(value_type = crate::api::schemas::CredentialProfileSummary)]
    pub profile: CredentialProfileSummary,
    /// The sites a Streamlink account is for, sorted.
    pub sites: Vec<String>,
    #[schema(value_type = Option<crate::api::schemas::CredentialProfileHealth>)]
    pub health: Option<CredentialProfileHealth>,
    /// The selections that list the profile and the live recordings bound to it.
    #[schema(value_type = crate::api::schemas::ProfileReferences)]
    pub references: ProfileReferences,
    pub capabilities: ProfileCapabilities,
    /// When the account is next renewed before use, in epoch milliseconds,
    /// for platforms that renew accounts by age. A time in the past means the
    /// next operation using it renews it. Absent when it is never renewed.
    pub next_renewal_at: Option<i64>,
    /// When a resting account may be tried again, in epoch milliseconds, after
    /// the platform temporarily turned it away. Absent when not resting.
    pub resting_until: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EffectiveCredentialSelection {
    #[schema(value_type = Option<crate::api::schemas::CredentialSelection>)]
    pub configured: Option<CredentialSelection>,
    #[schema(value_type = Option<crate::api::schemas::ResolvedCredentialPolicy>)]
    pub resolved: Option<ResolvedCredentialPolicy>,
    pub candidates: Vec<ProfileDetail>,
    #[schema(value_type = Option<crate::api::schemas::UnavailableReason>)]
    pub unavailable_reason: Option<crate::credentials::UnavailableReason>,
    #[schema(value_type = Option<crate::api::schemas::CredentialBinding>)]
    pub active_binding: Option<crate::credentials::CredentialBinding>,
    /// For a Streamlink streamer, its site and the accounts that name it.
    /// `resolved` comes from that site when the streamer chooses no account
    /// and `site.site` is present.
    #[schema(value_type = Option<crate::api::schemas::StreamerSite>)]
    pub site: Option<crate::credentials::StreamerSite>,
}

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    CredentialProfileRouteState: FromRef<S>,
{
    Router::new()
        .route("/selection", get(get_selection))
        .route("/capabilities", get(get_capabilities))
        .route("/attention", get(list_attention))
        .route("/profiles", get(list_profiles).post(create_profile))
        .route(
            "/profiles/{id}",
            get(get_profile)
                .patch(update_profile)
                .delete(delete_profile),
        )
        .route("/profiles/{id}/validate", post(validate_profile))
        .route("/profiles/{id}/refresh", post(refresh_profile))
        .route("/login-sessions", post(generate_login))
        .route("/login-sessions/{id}/poll", post(poll_login))
}

async fn detail(state: &CredentialProfileRouteState, id: &str) -> ApiResult<ProfileDetail> {
    let record = state.credential_profiles.get(id).await?;
    let mut details = details(state, vec![record]).await?;
    details
        .pop()
        .ok_or_else(|| ApiError::internal("Credential profile detail missing"))
}

/// Details of several profiles, with health and references read once for
/// all of them rather than per profile.
async fn details(
    state: &CredentialProfileRouteState,
    records: Vec<CredentialProfile>,
) -> ApiResult<Vec<ProfileDetail>> {
    let ids: Vec<String> = records.iter().map(|record| record.id.clone()).collect();
    let mut health = state.credential_profiles.health_of(&ids).await?;
    let mut references = state.credential_profiles.references_of(&ids).await?;
    let mut sites = state.credential_profiles.sites_of(&ids).await?;
    let mut platforms: HashMap<String, String> = HashMap::new();
    let mut result = Vec::with_capacity(records.len());
    for record in records {
        let platform = match platforms.get(&record.platform_config_id) {
            Some(name) => name.clone(),
            None => {
                let name = state
                    .config_service
                    .get_platform_config(&record.platform_config_id)
                    .await?
                    .platform_name;
                platforms.insert(record.platform_config_id.clone(), name.clone());
                name
            }
        };
        let provider = state.credential_service.provider(&platform);
        let capabilities = provider.capabilities();
        let health = health.remove(&record.id);
        let resting_until = (record.enabled
            && health
                .as_ref()
                .is_none_or(|h| h.validity != crate::credentials::CredentialValidity::Invalid))
        .then(|| state.credential_execution.resting_until(&record))
        .flatten();
        result.push(ProfileDetail {
            next_renewal_at: crate::credentials::next_renewal_at(
                provider,
                &record,
                health.as_ref(),
            )?,
            resting_until,
            references: references.remove(&record.id).unwrap_or_default(),
            sites: sites.remove(&record.id).unwrap_or_default(),
            capabilities: ProfileCapabilities {
                validate: capabilities.check,
                refresh: capabilities.refresh && provider.refreshable(&record.material()?),
                qr_login: capabilities.qr_login,
            },
            profile: record.summary(),
            health,
        });
    }
    Ok(result)
}

/// What accounts on a platform accept and support, before any profile exists.
#[derive(Debug, Serialize, ToSchema)]
pub struct PlatformCredentialCapabilities {
    #[serde(flatten)]
    #[schema(value_type = crate::api::schemas::ProviderCapabilities)]
    pub provider: ProviderCapabilities,
    /// The platform serves many unrelated sites: its accounts name the sites
    /// they are for, and only a streamer chooses, as none or one fixed
    /// account. Without a choice, a streamer uses the account for its site.
    pub per_streamer_selection: bool,
    /// What an account is used for while no usage is set. Turning on an
    /// operation that is off here has no effect on this platform.
    #[schema(value_type = crate::api::schemas::CredentialUsage)]
    pub default_usage: crate::credentials::CredentialUsage,
}

#[utoipa::path(get, path = "/api/credentials/capabilities", tag = "credentials", params(PlatformProfilesQuery), responses((status = 200, body = PlatformCredentialCapabilities)), security(("bearer_auth" = [])))]
pub async fn get_capabilities(
    State(state): State<CredentialProfileRouteState>,
    ApiQuery(query): ApiQuery<PlatformProfilesQuery>,
) -> ApiResult<Json<PlatformCredentialCapabilities>> {
    if query.platform_id.trim().is_empty() {
        return Err(ApiError::validation("platform ID is required"));
    }
    let platform = state
        .config_service
        .get_platform_config(&query.platform_id)
        .await?;
    let provider = crate::credentials::provider(&platform.platform_name);
    Ok(Json(PlatformCredentialCapabilities {
        provider: provider.capabilities(),
        default_usage: crate::credentials::default_usage(&platform.platform_name),
        per_streamer_selection: crate::domain::is_streamlink_platform(&platform.platform_name),
    }))
}

/// Enabled accounts on every platform that need a new login, or whose
/// automatic refresh keeps failing after the platform rejected them. Disabled
/// accounts are a user choice and are not listed.
#[utoipa::path(get, path = "/api/credentials/attention", tag = "credentials", responses((status = 200, body = Vec<crate::api::schemas::CredentialAttention>)), security(("bearer_auth" = [])))]
pub async fn list_attention(
    State(state): State<CredentialProfileRouteState>,
) -> ApiResult<Json<Vec<CredentialAttention>>> {
    Ok(Json(state.credential_profiles.needing_attention().await?))
}

#[utoipa::path(get, path = "/api/credentials/selection", tag = "credentials", params(ProfileScopeQuery), responses((status = 200, body = EffectiveCredentialSelection)), security(("bearer_auth" = [])))]
pub async fn get_selection(
    State(state): State<CredentialProfileRouteState>,
    ApiQuery(query): ApiQuery<ProfileScopeQuery>,
) -> ApiResult<Json<EffectiveCredentialSelection>> {
    let owner = query.owner()?;
    // Ownership validation also rejects retired targets, without selecting a candidate.
    state
        .credential_profiles
        .accessible(&owner, &query.platform_id)
        .await?;
    let layers = state
        .credential_profiles
        .selection_layers(&owner, &query.platform_id)
        .await?;
    let configured = layers
        .iter()
        .find(|stored| stored.owner == owner && stored.platform_id == query.platform_id)
        .map(|stored| stored.selection.clone());
    let resolved = crate::credentials::resolve_authentication(&query.platform_id, &layers)?;
    let mut records = Vec::new();
    if let Some(policy) = &resolved {
        for id in policy.selection.profile_ids() {
            records.push(state.credential_profiles.get(id).await?);
        }
    }
    let updated_at: HashMap<String, i64> = records
        .iter()
        .map(|record| (record.id.clone(), record.updated_at))
        .collect();
    let candidates = details(&state, records).await?;
    let mut exclusions = crate::credentials::Exclusions::default();
    let selectable = candidates
        .iter()
        .filter(|candidate| {
            exclusions.admits(candidate.profile.enabled, candidate.health.as_ref())
                && !exclusions.record_resting(candidate.resting_until.is_some())
        })
        .count();
    let (active_binding, site) = match &owner {
        CredentialOwner::Streamer { streamer_id } => (
            state
                .credential_profiles
                .active_binding(streamer_id)
                .await?,
            state.credential_profiles.streamer_site(streamer_id).await?,
        ),
        _ => (None, None),
    };
    let last_unavailable = resolved
        .as_ref()
        .and_then(|policy| state.credential_execution.unavailable_status_at(policy));
    // Live candidate state outranks the last operation's outcome: once at
    // least one candidate is selectable again, stale candidate-wide reasons
    // (login required, disabled, resting) clear immediately, and a stale
    // `AttemptsExhausted` clears once a selectable candidate has been edited,
    // refreshed, or checked since the exhaustion was recorded.
    let unavailable_reason = if selectable == 0 {
        exclusions
            .reason()
            .or_else(|| last_unavailable.map(|(status, _)| status.reason))
    } else {
        last_unavailable.and_then(|(status, recorded_at_ms)| match status.reason {
            crate::credentials::UnavailableReason::LoginRequired
            | crate::credentials::UnavailableReason::ProfilesDisabled
            | crate::credentials::UnavailableReason::Resting => None,
            crate::credentials::UnavailableReason::BoundProfileUnavailable
            | crate::credentials::UnavailableReason::BindingPolicyChanged => {
                active_binding.is_some().then_some(status.reason)
            }
            crate::credentials::UnavailableReason::AttemptsExhausted => {
                let updated_since = candidates.iter().any(|candidate| {
                    candidate.profile.enabled
                        && candidate.resting_until.is_none()
                        && candidate.health.as_ref().is_none_or(|h| {
                            h.validity != crate::credentials::CredentialValidity::Invalid
                        })
                        && (updated_at
                            .get(&candidate.profile.id)
                            .is_some_and(|at| *at > recorded_at_ms)
                            || candidate.health.as_ref().is_some_and(|h| {
                                h.last_refresh_at.is_some_and(|at| at > recorded_at_ms)
                                    || h.last_check_at.is_some_and(|at| at > recorded_at_ms)
                            }))
                });
                (!updated_since).then_some(status.reason)
            }
        })
    };
    Ok(Json(EffectiveCredentialSelection {
        configured,
        resolved,
        candidates,
        unavailable_reason,
        active_binding,
        site,
    }))
}

#[utoipa::path(get, path = "/api/credentials/profiles", tag = "credentials", params(PlatformProfilesQuery), responses((status = 200, body = Vec<ProfileDetail>)), security(("bearer_auth" = [])))]
pub async fn list_profiles(
    State(state): State<CredentialProfileRouteState>,
    ApiQuery(query): ApiQuery<PlatformProfilesQuery>,
) -> ApiResult<Json<Vec<ProfileDetail>>> {
    if query.platform_id.trim().is_empty() {
        return Err(ApiError::validation("platform ID is required"));
    }
    let owner = CredentialOwner::Platform {
        platform_id: query.platform_id.clone(),
    };
    let profiles = state
        .credential_profiles
        .accessible(&owner, &query.platform_id)
        .await?;
    Ok(Json(details(&state, profiles).await?))
}

#[utoipa::path(get, path = "/api/credentials/profiles/{id}", tag = "credentials", params(("id" = String, Path)), responses((status = 200, body = ProfileDetail)), security(("bearer_auth" = [])))]
pub async fn get_profile(
    State(state): State<CredentialProfileRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<ProfileDetail>> {
    Ok(Json(detail(&state, &id).await?))
}

// Detached mutation tasks own the commit/publication boundary when HTTP callers disconnect.
async fn mutation<T: Send + 'static>(
    future: impl std::future::Future<Output = ApiResult<T>> + Send + 'static,
) -> ApiResult<T> {
    tokio::spawn(future)
        .await
        .map_err(|_| ApiError::internal("Credential mutation task failed"))?
}

#[utoipa::path(post, path = "/api/credentials/profiles", tag = "credentials", request_body = CreateProfileRequest, responses((status = 200, body = crate::api::schemas::CredentialProfileSummary)), security(("bearer_auth" = [])))]
pub async fn create_profile(
    State(state): State<CredentialProfileRouteState>,
    ApiJson(body): ApiJson<CreateProfileRequest>,
) -> ApiResult<Json<CredentialProfileSummary>> {
    mutation(async move {
        let record = state
            .credential_profiles
            .create_with_sites(
                &body.platform_id,
                &body.label,
                body.enabled,
                &body.material,
                &body.proxy_route,
                &body.sites,
            )
            .await?;
        Ok(Json(record.summary()))
    })
    .await
}

#[utoipa::path(patch, path = "/api/credentials/profiles/{id}", tag = "credentials", params(("id" = String, Path)), request_body = UpdateProfileRequest, responses((status = 200, body = crate::api::schemas::CredentialProfileSummary)), security(("bearer_auth" = [])))]
pub async fn update_profile(
    State(state): State<CredentialProfileRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<UpdateProfileRequest>,
) -> ApiResult<Json<CredentialProfileSummary>> {
    mutation(async move {
        let record = state
            .credential_profiles
            .edit(
                &id,
                body.expected_version,
                ProfileEdit {
                    label: body.label.as_deref(),
                    enabled: body.enabled,
                    replacement: body.replacement.as_ref(),
                    route: body.proxy_route.as_ref(),
                    sites: body.sites.as_deref(),
                },
            )
            .await?;
        Ok(Json(record.summary()))
    })
    .await
}

#[utoipa::path(delete, path = "/api/credentials/profiles/{id}", tag = "credentials", params(("id" = String, Path)), request_body = DeleteProfileRequest, responses((status = 200)), security(("bearer_auth" = [])))]
pub async fn delete_profile(
    State(state): State<CredentialProfileRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<DeleteProfileRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    mutation(async move {
        state
            .credential_profiles
            .delete(&id, body.expected_version)
            .await?;
        Ok(Json(serde_json::json!({"deleted": true})))
    })
    .await
}

#[utoipa::path(post, path = "/api/credentials/profiles/{id}/validate", tag = "credentials", params(("id" = String, Path)), responses((status = 200, body = ProfileDetail)), security(("bearer_auth" = [])))]
pub async fn validate_profile(
    State(state): State<CredentialProfileRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<ProfileDetail>> {
    mutation(async move {
        state
            .credential_execution
            .validate_profile(&id, OperationDeadline::default())
            .await?;
        Ok(Json(detail(&state, &id).await?))
    })
    .await
}

#[utoipa::path(post, path = "/api/credentials/profiles/{id}/refresh", tag = "credentials", params(("id" = String, Path)), responses((status = 200, body = ProfileDetail)), security(("bearer_auth" = [])))]
pub async fn refresh_profile(
    State(state): State<CredentialProfileRouteState>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<ProfileDetail>> {
    mutation(async move {
        state
            .credential_execution
            .refresh_profile_manual(&id, OperationDeadline::default())
            .await?;
        Ok(Json(detail(&state, &id).await?))
    })
    .await
}

#[utoipa::path(post, path = "/api/credentials/login-sessions", tag = "credentials", request_body = crate::api::schemas::CredentialLoginTarget, responses((status = 200, body = crate::api::schemas::CredentialLoginGenerated)), security(("bearer_auth" = [])))]
pub async fn generate_login(
    State(state): State<CredentialProfileRouteState>,
    identity: Option<Extension<AuthPrincipal>>,
    ApiJson(target): ApiJson<CredentialLoginTarget>,
) -> ApiResult<(HeaderMap, Json<CredentialLoginGenerated>)> {
    let principal = super::request_principal(state.auth_service.is_some(), identity)?;
    let generated = state
        .credential_login_sessions
        .generate(&principal, target)
        .await?;
    Ok((super::private_response_headers(), Json(generated)))
}

#[utoipa::path(post, path = "/api/credentials/login-sessions/{id}/poll", tag = "credentials", params(("id" = String, Path)), responses((status = 200, body = crate::api::schemas::CredentialLoginReceipt)), security(("bearer_auth" = [])))]
pub async fn poll_login(
    State(state): State<CredentialProfileRouteState>,
    identity: Option<Extension<AuthPrincipal>>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<(HeaderMap, Json<CredentialLoginReceipt>)> {
    let principal = super::request_principal(state.auth_service.is_some(), identity)?;
    mutation(async move {
        let receipt = state
            .credential_login_sessions
            .poll(&principal, &id)
            .await?;
        Ok((super::private_response_headers(), Json(receipt)))
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    use crate::api::auth_service::{AuthConfig, AuthService};
    use crate::api::auth_store::{
        ApiKeyAccessLevel, SqlxApiKeyRepository, SqlxRefreshTokenRepository, SqlxUserRepository,
        UserDbModel, UserRepository,
    };
    use crate::database::repositories::{
        ConfigRepository, CredentialProfileRepository, SqlxConfigRepository, SqlxStreamerRepository,
    };

    use super::*;

    struct Fixture {
        pool: sqlx::SqlitePool,
        state: CredentialProfileRouteState,
        app: Router,
        full_key: String,
    }

    async fn fixture() -> Fixture {
        let pool = crate::database::init_pool_with_size("sqlite::memory:", 1)
            .await
            .unwrap();
        crate::database::run_migrations(&pool).await.unwrap();
        let profiles = Arc::new(CredentialProfileRepository::new(pool.clone(), pool.clone()));
        let mut refresh = crate::credentials::CredentialProviderRegistry::new();
        refresh.register_provider(
            "bilibili",
            Arc::new(
                crate::credentials::test_support::StubCredentialProvider::new(
                    "sid=refreshed-a",
                    "new-token",
                ),
            ),
        );
        let refresh = Arc::new(refresh);
        let execution = Arc::new(crate::credentials::CredentialExecutionService::new(
            profiles.clone(),
            refresh.clone(),
        ));
        let streamers = Arc::new(SqlxStreamerRepository::new(pool.clone(), pool.clone()));
        let config = Arc::new(crate::config::ConfigService::new(
            Arc::new(SqlxConfigRepository::new(pool.clone(), pool.clone())),
            streamers.clone(),
        ));
        let users = Arc::new(SqlxUserRepository::new(pool.clone(), pool.clone()));
        let mut user = UserDbModel::new("credential-test-user", "unused-hash", vec!["user".into()]);
        user.must_change_password = false;
        users.create(&user).await.unwrap();
        let auth = Arc::new(AuthService::new(
            users,
            Arc::new(SqlxRefreshTokenRepository::new(pool.clone(), pool.clone())),
            Arc::new(SqlxApiKeyRepository::new(pool.clone(), pool.clone())),
            Arc::new(
                crate::api::jwt::JwtService::new(
                    "test-credential-profile-key-32-chars",
                    "test",
                    "test",
                    Some(3600),
                )
                .unwrap(),
            ),
            AuthConfig::default(),
        ));
        let (_, full_key) = auth
            .create_api_key(&user.id, "full", ApiKeyAccessLevel::Full, None)
            .await
            .unwrap();
        let state = CredentialProfileRouteState {
            config_service: config,
            credential_profiles: profiles.clone(),
            credential_service: refresh.clone(),
            credential_execution: execution,
            credential_login_sessions: Arc::new(
                crate::credentials::login_sessions::CredentialLoginSessions::new(
                    profiles,
                    pool.clone(),
                    pool.clone(),
                    refresh.admission(),
                ),
            ),
            auth_service: Some(auth.clone()),
        };
        let app = Router::new()
            .nest("/api/credentials", router())
            .layer(crate::api::middleware::AuthLayer::new(auth))
            .with_state(state.clone());
        Fixture {
            pool,
            state,
            app,
            full_key,
        }
    }

    async fn request(
        app: &Router,
        method: &str,
        path: &str,
        key: Option<&str>,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if let Some(key) = key {
            request = request.header("authorization", format!("Bearer {key}"));
        }
        let response = app
            .clone()
            .oneshot(
                request
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    fn create_body(label: &str) -> serde_json::Value {
        serde_json::json!({"platform_id":"platform-bilibili","label":label,"enabled":true,"material":{"cookies":"sid=secret-sentinel","refresh_token":"token-sentinel"}})
    }

    #[tokio::test]
    async fn attention_lists_only_enabled_accounts_needing_the_user_without_secrets() {
        use crate::credentials::{CredentialValidity, HealthReason};

        let fixture = fixture().await;
        let profiles = fixture.state.credential_profiles.clone();
        let material = CredentialMaterial {
            cookies: "sid=secret-sentinel".into(),
            refresh_token: Some("token-sentinel".into()),
            access_token: None,
            reauth_config: None,
        };
        let create = |platform: &'static str, label: &'static str, enabled: bool| {
            let profiles = profiles.clone();
            let material = material.clone();
            async move {
                profiles
                    .create(
                        platform,
                        label,
                        enabled,
                        &material,
                        &crate::proxies::ProxyRoute::Inherit,
                    )
                    .await
                    .unwrap()
            }
        };
        let needs_refresh = |profile: CredentialProfile, failures: usize| {
            let profiles = profiles.clone();
            async move {
                profiles
                    .publish_health(
                        &profile,
                        CredentialValidity::NeedsRefresh,
                        Some(HealthReason::AuthenticationFailed),
                        true,
                    )
                    .await
                    .unwrap();
                for _ in 0..failures {
                    profiles.record_refresh_failure(&profile).await.unwrap();
                }
            }
        };

        let mut changes = profiles.attention_changes();
        let twitch_login = create("platform-twitch", "Twitch login", true).await;
        assert!(
            changes.has_changed().unwrap(),
            "creating an account wakes clients"
        );
        changes.mark_unchanged();
        profiles.mark_invalid(&twitch_login).await.unwrap();
        assert!(
            changes.has_changed().unwrap(),
            "a new invalid account wakes clients"
        );
        let login = create("platform-bilibili", "Needs login", true).await;
        profiles.mark_invalid(&login).await.unwrap();
        let disabled = create("platform-bilibili", "Disabled", true).await;
        profiles.mark_invalid(&disabled).await.unwrap();
        // Disabling through the repository also moves the revision past the
        // health; the listing leaves disabled accounts out even without that.
        sqlx::query("UPDATE credential_profiles SET enabled = 0 WHERE id = ?")
            .bind(&disabled.id)
            .execute(&fixture.pool)
            .await
            .unwrap();
        let failing = create("platform-bilibili", "Refresh failing", true).await;
        needs_refresh(failing.clone(), 3).await;
        let retrying = create("platform-bilibili", "Refresh retrying", true).await;
        needs_refresh(retrying, 2).await;
        let valid = create("platform-bilibili", "Valid", true).await;
        profiles
            .publish_health(&valid, CredentialValidity::Valid, None, true)
            .await
            .unwrap();
        create("platform-bilibili", "Unchecked", true).await;

        let (status, listed) = request(
            &fixture.app,
            "GET",
            "/api/credentials/attention",
            Some(&fixture.full_key),
            serde_json::Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let summary: Vec<_> = listed
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry["profile"]["id"].as_str().unwrap().to_owned(),
                    entry["platform_name"].as_str().unwrap().to_owned(),
                    entry["reason"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (login.id.clone(), "bilibili".into(), "login_required".into()),
                (
                    failing.id.clone(),
                    "bilibili".into(),
                    "refresh_failing".into()
                ),
                (
                    twitch_login.id.clone(),
                    "twitch".into(),
                    "login_required".into()
                ),
            ]
        );
        assert_eq!(listed[1]["health"]["refresh_failure_count"], 3);
        assert_eq!(listed[1]["health"]["validity"], "needs_refresh");
        assert!(!listed.to_string().contains("sentinel"));

        // A new login replaces the material, which discards the stale health.
        profiles
            .update(
                &login.id,
                login.version,
                None,
                None,
                Some(&CredentialMaterial {
                    cookies: "sid=fresh-sentinel".into(),
                    ..material.clone()
                }),
                None,
            )
            .await
            .unwrap();
        let (_, listed) = request(
            &fixture.app,
            "GET",
            "/api/credentials/attention",
            Some(&fixture.full_key),
            serde_json::Value::Null,
        )
        .await;
        assert_eq!(listed.as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn the_account_list_names_its_users_and_a_delete_conflict_lists_them() {
        let fixture = fixture().await;
        let (status, profile) = request(
            &fixture.app,
            "POST",
            "/api/credentials/profiles",
            Some(&fixture.full_key),
            create_body("A"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let id = profile["id"].as_str().unwrap().to_owned();
        assert_eq!(profile["last_used_at"], serde_json::Value::Null);
        let selection = CredentialSelection::Fixed {
            usage: None,
            credential_id: id.clone(),
        };
        let platforms = SqlxConfigRepository::new(fixture.pool.clone(), fixture.pool.clone());
        let platform = platforms
            .get_platform_config("platform-bilibili")
            .await
            .unwrap();
        platforms
            .update_platform_config_with_selection(&platform, Some(&selection))
            .await
            .unwrap();
        let owner = CredentialOwner::Platform {
            platform_id: "platform-bilibili".into(),
        };
        let binding = crate::credentials::CredentialBinding {
            identity: crate::credentials::CredentialIdentity::Profile {
                profile_id: id.clone(),
            },
            revision: 1,
            policy: ResolvedCredentialPolicy::new("platform-bilibili".into(), owner, selection)
                .unwrap(),
            epoch: 1,
        };
        sqlx::query("INSERT INTO live_sessions(id, streamer_name, start_time, credential_binding) VALUES ('live', 'Recorder', 1, ?)")
            .bind(serde_json::to_string(&binding).unwrap())
            .execute(&fixture.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE credential_profiles SET last_used_at = 1234 WHERE id = ?")
            .bind(&id)
            .execute(&fixture.pool)
            .await
            .unwrap();

        let expected = serde_json::json!({
            "selections": [{
                "owner": {"type": "platform", "platform_id": "platform-bilibili"},
                "name": "bilibili",
                "platform_id": "platform-bilibili",
                "platform_name": "bilibili",
            }],
            "recordings": [{
                "session_id": "live",
                "streamer_id": null,
                "streamer_name": "Recorder",
            }],
        });
        let (status, listed) = request(
            &fixture.app,
            "GET",
            "/api/credentials/profiles?platform_id=platform-bilibili",
            Some(&fixture.full_key),
            serde_json::Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed[0]["references"], expected);
        assert_eq!(listed[0]["profile"]["last_used_at"], 1234);
        // Bilibili accounts are not renewed by age.
        assert_eq!(listed[0]["next_renewal_at"], serde_json::Value::Null);

        let (status, error) = request(
            &fixture.app,
            "DELETE",
            &format!("/api/credentials/profiles/{id}"),
            Some(&fixture.full_key),
            serde_json::json!({"expected_version": profile["version"]}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(error["code"], "CREDENTIAL_PROFILE_REFERENCED");
        assert_eq!(error["details"]["references"], expected);
    }

    #[tokio::test]
    async fn selection_exposes_resting_until_and_manual_refresh_lifts_it() {
        struct RestingProvider;

        #[async_trait::async_trait]
        impl crate::credentials::CredentialProvider for RestingProvider {
            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities {
                    refresh: true,
                    ..ProviderCapabilities::default()
                }
            }

            fn rejection_rest(&self) -> Option<std::time::Duration> {
                Some(std::time::Duration::from_secs(30 * 60))
            }

            async fn refresh(
                &self,
                _client: &reqwest::Client,
                material: &CredentialMaterial,
            ) -> std::result::Result<
                crate::credentials::RefreshedCredentials,
                crate::credentials::CredentialError,
            > {
                Ok(crate::credentials::RefreshedCredentials {
                    cookies: material.cookies.clone(),
                    refresh_token: None,
                    access_token: None,
                    expires_at: None,
                })
            }
        }

        let pool = crate::database::init_pool_with_size("sqlite::memory:", 1)
            .await
            .unwrap();
        crate::database::run_migrations(&pool).await.unwrap();
        let profiles = Arc::new(CredentialProfileRepository::new(pool.clone(), pool.clone()));
        let mut registry = crate::credentials::CredentialProviderRegistry::new();
        registry.register_provider("huya", Arc::new(RestingProvider));
        let credential_service = Arc::new(registry);
        let credential_execution = Arc::new(crate::credentials::CredentialExecutionService::new(
            profiles.clone(),
            credential_service.clone(),
        ));
        let config_repo = Arc::new(SqlxConfigRepository::new(pool.clone(), pool.clone()));
        let streamer_repo = Arc::new(SqlxStreamerRepository::new(pool.clone(), pool.clone()));
        let config_service = Arc::new(crate::config::ConfigService::new(
            config_repo.clone(),
            streamer_repo,
        ));
        let state = CredentialProfileRouteState {
            config_service,
            credential_profiles: profiles.clone(),
            credential_service: credential_service.clone(),
            credential_execution: credential_execution.clone(),
            credential_login_sessions: Arc::new(
                crate::credentials::login_sessions::CredentialLoginSessions::new(
                    profiles.clone(),
                    pool.clone(),
                    pool.clone(),
                    credential_service.admission(),
                ),
            ),
            auth_service: None,
        };
        let app = router().with_state(state);

        let profile = profiles
            .create(
                "platform-huya",
                "Rested",
                true,
                &CredentialMaterial {
                    cookies: "sid=ok".into(),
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
        let platform = config_repo
            .get_platform_config("platform-huya")
            .await
            .unwrap();
        config_repo
            .update_platform_config_with_selection(&platform, Some(&selection))
            .await
            .unwrap();

        let owner = CredentialOwner::Platform {
            platform_id: "platform-huya".into(),
        };
        let policy =
            ResolvedCredentialPolicy::new("platform-huya".into(), owner, selection).unwrap();

        // Trigger rejection + rest.
        assert!(
            credential_execution
                .execute(
                    &policy,
                    None,
                    false,
                    OperationDeadline::new(std::time::Duration::from_secs(5)),
                    &crate::proxies::ResolvedRoute::default(),
                    |_| async {
                        Err::<crate::credentials::Extracted<()>, _>(
                            srec_recorder::RecorderError::Extractor(
                                platforms_parser::extractor::error::ExtractorError::Authentication {
                                    code: "account_restricted".into(),
                                },
                            ),
                        )
                    },
                )
                .await
                .is_err()
        );

        let (status, effective) = request(
            &app,
            "GET",
            "/selection?scope_type=platform&scope_id=platform-huya&platform_id=platform-huya",
            None,
            serde_json::Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(effective["unavailable_reason"], "resting");
        assert!(effective["candidates"][0]["resting_until"].is_i64());

        // Manual refresh lifts rest and clears unavailable_reason immediately.
        let (status, refreshed) = request(
            &app,
            "POST",
            &format!("/profiles/{}/refresh", profile.id),
            None,
            serde_json::Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(refreshed["resting_until"], serde_json::Value::Null);

        let (status, effective) = request(
            &app,
            "GET",
            "/selection?scope_type=platform&scope_id=platform-huya&platform_id=platform-huya",
            None,
            serde_json::Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(effective["unavailable_reason"], serde_json::Value::Null);
        assert_eq!(
            effective["candidates"][0]["resting_until"],
            serde_json::Value::Null
        );
    }
}
