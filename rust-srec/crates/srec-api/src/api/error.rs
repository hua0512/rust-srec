//! API error handling.
//!
//! Provides consistent error responses for the API.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use srec_core::CoreError;
use srec_notify::NotifyError;
use srec_pipeline::PipelineError;
use srec_processors::hevc_playback::ConversionError;
use srec_recorder::RecorderError;
use srec_sqlite::DbError;

use crate::api::auth_service::AuthError;
use crate::error::Error;

/// Code returned when a cancel or retry targets a DAG that already reached a
/// terminal status. Clients match on this to treat the race as a no-op rather
/// than an error; keep it in sync with the frontend's
/// `DAG_ALREADY_TERMINAL_CODE` in `lib/api-error.ts`.
pub const DAG_ALREADY_TERMINAL_CODE: &str = "DAG_ALREADY_TERMINAL";

/// Code returned when a template cannot be deleted because streamers still
/// use it. `details.streamer_count` holds how many; zero means only streamers
/// that are still being removed hold it. Keep in sync with the frontend's
/// `TEMPLATE_IN_USE_CODE` in `lib/api-error.ts`.
pub const TEMPLATE_IN_USE_CODE: &str = "TEMPLATE_IN_USE";

/// API error response body.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ApiErrorResponse {
    /// Error code for programmatic handling
    pub code: String,
    /// Human-readable error message
    pub message: String,
    /// Additional error details (optional)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

/// API error type that can be converted to HTTP responses.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
    pub details: Option<serde_json::Value>,
    /// Seconds emitted as the `Retry-After` response header. Only set by
    /// [`ApiError::too_many_requests`]; every other constructor leaves it
    /// `None` so the header is omitted.
    pub retry_after_secs: Option<u64>,
}

impl ApiError {
    /// Create a new API error.
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.to_owned(),
            message: message.into(),
            details: None,
            retry_after_secs: None,
        }
    }

    /// Attach structured details to the error body.
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    /// Create a 400 Bad Request error.
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "BAD_REQUEST", message)
    }

    /// Create a 401 Unauthorized error.
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", message)
    }

    /// Create a 404 Not Found error.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "NOT_FOUND", message)
    }

    /// Create a 409 Conflict error.
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "CONFLICT", message)
    }

    /// Create a 422 Unprocessable Entity error.
    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            message,
        )
    }

    /// Create a 429 Too Many Requests error carrying a `Retry-After` header.
    pub fn too_many_requests(message: impl Into<String>, retry_after_secs: u64) -> Self {
        Self {
            retry_after_secs: Some(retry_after_secs),
            ..Self::new(StatusCode::TOO_MANY_REQUESTS, "TOO_MANY_REQUESTS", message)
        }
    }

    /// Create a 500 Internal Server Error.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR", message)
    }

    /// Create a 503 Service Unavailable error.
    pub fn service_unavailable(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "SERVICE_UNAVAILABLE",
            message,
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let retry_after = self
            .retry_after_secs
            .and_then(|secs| axum::http::HeaderValue::from_str(&secs.to_string()).ok());
        let body = ApiErrorResponse {
            code: self.code,
            message: self.message,
            details: self.details,
        };
        let mut response = (self.status, Json(body)).into_response();
        if let Some(retry_after) = retry_after {
            response
                .headers_mut()
                .insert(axum::http::header::RETRY_AFTER, retry_after);
        }
        response
    }
}

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        match err {
            Error::Core(error) => Self::from(error),
            Error::Db(error) => Self::from(error),
            Error::Pipeline(error) => Self::from(error),
            Error::Recorder(error) => Self::from(error),
            Error::Notify(error) => Self::from(error),
            Error::ApiError(msg) => ApiError::bad_request(msg),
        }
    }
}

impl From<ConversionError> for ApiError {
    fn from(error: ConversionError) -> Self {
        let message = error.to_string();
        match error {
            ConversionError::Unavailable(reason) => {
                let details = crate::api::routes::ffmpeg::ConversionUnavailable::from(reason);
                ApiError::new(
                    StatusCode::NOT_IMPLEMENTED,
                    "HEVC_CONVERSION_UNAVAILABLE",
                    message,
                )
                .with_details(serde_json::json!(details))
            }
            ConversionError::Busy => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "HEVC_CONVERSION_BUSY",
                message,
            ),
            ConversionError::NotHevc => {
                ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "MEDIA_NOT_HEVC", message)
            }
            ConversionError::SegmentOutOfRange(_) => ApiError::not_found(message),
            ConversionError::LiveInput(_) => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "PLAYBACK_UPSTREAM_UNAVAILABLE",
                "Upstream did not send a readable FLV stream",
            ),
            ConversionError::ShuttingDown => ApiError::service_unavailable(message),
            ConversionError::UnknownDuration
            | ConversionError::Process(_)
            | ConversionError::Probe(_)
            | ConversionError::Output(_)
            | ConversionError::NoOutput
            | ConversionError::Empty
            | ConversionError::TimedOut => {
                tracing::error!(%error, "HEVC conversion for playback failed");
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "HEVC_CONVERSION_FAILED",
                    "The video could not be converted for playback",
                )
            }
        }
    }
}

impl From<CoreError> for ApiError {
    fn from(err: CoreError) -> Self {
        match err {
            CoreError::Serialization(error) => ApiError::from(error),
            CoreError::NotFound { entity_type, id } => {
                ApiError::not_found(format!("{} with id '{}' not found", entity_type, id))
            }
            CoreError::Validation(msg) => ApiError::validation(msg),
            CoreError::Conflict(msg) => ApiError::conflict(msg),
            CoreError::CredentialProfile(error) => {
                use crate::credentials::ProfileError;
                match error {
                    ProfileError::Referenced(references) => ApiError::new(
                        StatusCode::CONFLICT,
                        "CREDENTIAL_PROFILE_REFERENCED",
                        "Credential profile is still referenced",
                    )
                    .with_details(serde_json::json!({"references": references})),
                    ProfileError::InaccessibleReferences(references) => ApiError::new(
                        StatusCode::CONFLICT,
                        "CREDENTIAL_REFERENCE_INACCESSIBLE",
                        "Update the listed configurations that select these credential profiles first",
                    )
                    .with_details(serde_json::json!({"references": references})),
                    ProfileError::StaleVersion => ApiError::new(
                        StatusCode::CONFLICT,
                        "CREDENTIAL_STALE_VERSION",
                        "The credential profile changed; reload before saving",
                    ),
                    ProfileError::SourceChanged => ApiError::new(
                        StatusCode::CONFLICT,
                        "CREDENTIAL_SOURCE_CHANGED",
                        "Credentials changed; reload before retrying",
                    ),
                    ProfileError::ProviderUnavailable(reason) => ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "CREDENTIAL_PROVIDER_UNAVAILABLE",
                        "The credential provider is unavailable; retry later",
                    )
                    .with_details(serde_json::json!({"reason": reason})),
                    ProfileError::Disabled => ApiError::new(
                        StatusCode::CONFLICT,
                        "CREDENTIAL_PROFILE_DISABLED",
                        "Enable the credential profile before using it",
                    ),
                    ProfileError::InvalidOwner => ApiError::validation(
                        "Credential owner is missing, retired, or inaccessible",
                    ),
                    ProfileError::InvalidMaterial(message) => ApiError::validation(message),
                    ProfileError::InvalidSite(message) => ApiError::validation(message),
                    ProfileError::SiteTaken {
                        site,
                        profile_id,
                        label,
                    } => ApiError::new(
                        StatusCode::CONFLICT,
                        "CREDENTIAL_SITE_TAKEN",
                        "Another account already uses this site",
                    )
                    .with_details(serde_json::json!({
                        "site": site,
                        "profile_id": profile_id,
                        "label": label,
                    })),
                    ProfileError::PerStreamerOnly(message) => ApiError::new(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "CREDENTIAL_SELECTION_PER_STREAMER",
                        message,
                    ),
                    ProfileError::PlatformInUse {
                        streamer_ids,
                        template_ids,
                    } => ApiError::new(
                        StatusCode::CONFLICT,
                        "PLATFORM_IN_USE",
                        "Move the platform's streamers and remove template account selections on it first",
                    )
                    .with_details(serde_json::json!({
                        "streamer_ids": streamer_ids,
                        "template_ids": template_ids,
                    })),
                }
            }
            CoreError::Proxy(error) => ApiError::from(error),
            CoreError::CredentialUnavailable(unavailable) => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "CREDENTIAL_UNAVAILABLE",
                "No eligible credentials are currently available",
            )
            .with_details(serde_json::json!({"reason": unavailable.reason})),
            CoreError::Configuration(msg) => ApiError::bad_request(msg),
            CoreError::Database(msg) => {
                tracing::error!("Database error: {}", msg);
                ApiError::internal("Database error occurred")
            }
            CoreError::InvalidStateTransition { from, to } => {
                ApiError::conflict(format!("Cannot transition from {} to {}", from, to))
            }
            CoreError::DuplicateUrl(url) => {
                ApiError::conflict(format!("A streamer with URL '{}' already exists", url))
            }
            CoreError::PresetInUse { ref users, .. } => {
                let details = serde_json::json!({ "references": users });
                ApiError::new(StatusCode::CONFLICT, "PRESET_IN_USE", err.to_string())
                    .with_details(details)
            }
            CoreError::EngineInUse { ref users, .. } => {
                let details = serde_json::json!({ "references": users });
                ApiError::new(StatusCode::CONFLICT, "ENGINE_IN_USE", err.to_string())
                    .with_details(details)
            }
            CoreError::Io(e) => {
                tracing::error!("IO error: {}", e);
                ApiError::internal("IO error occurred")
            }
            CoreError::IoPath { op, path, source } => {
                tracing::error!("IO error while {} '{}': {}", op, path, source);
                ApiError::internal("IO error occurred")
            }
            CoreError::PipelineError(_)
            | CoreError::NonRetryablePipeline(_)
            | CoreError::Other(_) => unexpected(&err),
        }
    }
}

impl From<DbError> for ApiError {
    fn from(err: DbError) -> Self {
        match err {
            DbError::Core(error) => Self::from(error),
            DbError::DatabaseSqlx(e) => {
                tracing::error!("Database error: {}", e);
                ApiError::internal("Database error occurred")
            }
            DbError::FilterSnapshot(_) => unexpected(&err),
        }
    }
}

impl From<PipelineError> for ApiError {
    fn from(err: PipelineError) -> Self {
        match err {
            PipelineError::Core(error) => Self::from(error),
            PipelineError::Db(error) => Self::from(error),
            PipelineError::DagAlreadyTerminal { dag_id } => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                DAG_ALREADY_TERMINAL_CODE,
                format!("DAG {} is already in a terminal state", dag_id),
            ),
        }
    }
}

impl From<RecorderError> for ApiError {
    fn from(err: RecorderError) -> Self {
        match err {
            RecorderError::Core(error) => Self::from(error),
            RecorderError::Db(error) => Self::from(error),
            RecorderError::ManualSplit(error) => {
                let code = match error {
                    pipeline_common::ManualSplitError::Unavailable => "SPLIT_UNAVAILABLE",
                    pipeline_common::ManualSplitError::Closed => "DOWNLOAD_STOPPING",
                };
                ApiError::new(StatusCode::CONFLICT, code, error.to_string())
            }
            RecorderError::RecorderFeedbackBusy { .. } => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                // Wire error code retained for compatibility with API clients.
                "SCHEDULER_FEEDBACK_BUSY",
                "Recorder feedback capacity is busy; retry recording admission",
            ),
            RecorderError::Extractor(error) => {
                use platforms_parser::extractor::error::ExtractorError;
                match error {
                    ExtractorError::Authentication { .. } => ApiError::new(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "PLATFORM_AUTHENTICATION_REQUIRED",
                        "Platform authentication is required",
                    ),
                    ExtractorError::RateLimited { retry_after, .. } => ApiError::too_many_requests(
                        "Platform requests are temporarily limited",
                        retry_after.map_or(60, |delay| delay.as_secs().max(1)),
                    ),
                    ExtractorError::StreamerNotFound => {
                        ApiError::not_found("Streamer not found on the platform")
                    }
                    ExtractorError::StreamerBanned
                    | ExtractorError::PrivateContent
                    | ExtractorError::AgeRestrictedContent
                    | ExtractorError::RegionLockedContent
                    | ExtractorError::NoStreamsFound => ApiError::new(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "PLATFORM_CONTENT_UNAVAILABLE",
                        "Platform content is unavailable",
                    ),
                    _ => ApiError::new(
                        StatusCode::BAD_GATEWAY,
                        "PLATFORM_EXTRACTION_FAILED",
                        "Platform extraction failed; retry later",
                    ),
                }
            }
            RecorderError::Monitor(_) | RecorderError::DanmakuError(_) => unexpected(&err),
        }
    }
}

impl From<NotifyError> for ApiError {
    fn from(err: NotifyError) -> Self {
        match err {
            NotifyError::Core(error) => Self::from(error),
            NotifyError::Db(error) => Self::from(error),
            NotifyError::NotificationDelivery { .. } => unexpected(&err),
        }
    }
}

/// Logs a failure that has no client-facing mapping and answers with a
/// generic 500, so internal details stay out of the response.
fn unexpected(err: &dyn std::fmt::Display) -> ApiError {
    tracing::error!("Unexpected error: {}", err);
    ApiError::internal("An unexpected error occurred")
}

impl From<crate::proxies::ProxyError> for ApiError {
    fn from(error: crate::proxies::ProxyError) -> Self {
        use crate::proxies::ProxyError;
        match error {
            ProxyError::Invalid(message) => {
                ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "PROXY_INVALID", message)
            }
            ProxyError::NameTaken(name) => ApiError::new(
                StatusCode::CONFLICT,
                "PROXY_NAME_TAKEN",
                "Another proxy already has this name",
            )
            .with_details(serde_json::json!({"name": name})),
            ProxyError::DuplicateEndpoint { name } => ApiError::new(
                StatusCode::CONFLICT,
                "PROXY_DUPLICATE",
                "Another proxy already uses this address and username",
            )
            .with_details(serde_json::json!({"name": name})),
            ProxyError::StaleVersion => ApiError::new(
                StatusCode::CONFLICT,
                "PROXY_STALE_VERSION",
                "The proxy changed; reload before saving",
            ),
            ProxyError::Referenced(references) => ApiError::new(
                StatusCode::CONFLICT,
                "PROXY_REFERENCED",
                "The proxy is still in use",
            )
            .with_details(serde_json::json!({"references": references})),
            ProxyError::Missing(id) => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "PROXY_NOT_FOUND",
                "The route names a proxy that does not exist",
            )
            .with_details(serde_json::json!({"proxy_id": id})),
            ProxyError::GlobalInherit => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "PROXY_ROUTE_INVALID",
                "The global proxy route must be direct, system or a saved proxy",
            ),
            ProxyError::ConfigReplaced => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "PROXY_CONFIG_REPLACED",
                "proxy_config is no longer accepted; set proxy_route to direct, system or a saved proxy instead",
            ),
            ProxyError::ClientUnavailable => ApiError::internal("HTTP client is unavailable"),
        }
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(error: serde_json::Error) -> Self {
        // Data errors can include the stored value itself, including credentials.
        tracing::error!(category = ?error.classify(), line = error.line(), column = error.column(),
            "Internal JSON operation failed");
        Self::internal("Internal JSON operation failed")
    }
}

impl From<std::io::Error> for ApiError {
    fn from(error: std::io::Error) -> Self {
        Self::from(CoreError::Io(error))
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        Self::from(DbError::DatabaseSqlx(error))
    }
}

impl From<tokio::task::JoinError> for ApiError {
    fn from(error: tokio::task::JoinError) -> Self {
        tracing::error!(
            cancelled = error.is_cancelled(),
            panicked = error.is_panic(),
            "API background operation failed"
        );
        Self::internal("Background operation failed")
    }
}

impl From<axum::http::header::InvalidHeaderValue> for ApiError {
    fn from(_: axum::http::header::InvalidHeaderValue) -> Self {
        Self::internal("Response header could not be encoded")
    }
}

impl From<AuthError> for ApiError {
    fn from(err: AuthError) -> Self {
        match err {
            AuthError::InvalidCredentials => ApiError::unauthorized("Invalid username or password"),
            AuthError::AccountDisabled => ApiError::new(
                StatusCode::FORBIDDEN,
                "ACCOUNT_DISABLED",
                "Account is disabled",
            ),
            AuthError::PasswordChangeRequired => ApiError::new(
                StatusCode::FORBIDDEN,
                "PASSWORD_CHANGE_REQUIRED",
                "Password change is required",
            ),
            AuthError::TokenExpired => ApiError::unauthorized("Token has expired"),
            AuthError::TokenRevoked => ApiError::unauthorized("Token has been revoked"),
            AuthError::InvalidToken => ApiError::unauthorized("Invalid token"),
            AuthError::WeakPassword(message) => {
                ApiError::bad_request(format!("Weak password: {message}"))
            }
            AuthError::IncorrectCurrentPassword => {
                ApiError::bad_request("Current password is incorrect")
            }
            AuthError::PasswordAlreadySet => ApiError::conflict(
                "A password has already been set; change it with the current password",
            ),
            AuthError::UserNotFound => ApiError::unauthorized("Invalid credentials"),
            AuthError::UsernameTooLong { max } => {
                ApiError::bad_request(format!("Username must be at most {max} characters"))
            }
            // Deliberately identical whether or not the username exists, so a
            // throttled caller cannot use the 429 to enumerate accounts.
            AuthError::TooManyAttempts { retry_after_secs } => ApiError::too_many_requests(
                "Too many failed login attempts; try again later",
                retry_after_secs,
            ),
            AuthError::Database(error) => {
                tracing::error!(error = %error, "Authentication database error");
                ApiError::service_unavailable("Authentication service unavailable")
            }
            AuthError::Internal(error) => {
                tracing::error!(error = %error, "Authentication internal error");
                ApiError::internal("Authentication failed due to an internal error")
            }
        }
    }
}

/// Result type for API handlers.
pub type ApiResult<T> = Result<T, ApiError>;

impl From<crate::api::playback_context::PlaybackError> for ApiError {
    fn from(error: crate::api::playback_context::PlaybackError) -> Self {
        use crate::api::playback_context::PlaybackError;
        let (status, code) = match error {
            PlaybackError::Expired => (StatusCode::GONE, "PLAYBACK_CONTEXT_EXPIRED"),
            PlaybackError::Forbidden => (StatusCode::FORBIDDEN, "PLAYBACK_CONTEXT_FORBIDDEN"),
            PlaybackError::HostNotAllowed => (StatusCode::FORBIDDEN, "PLAYBACK_HOST_NOT_ALLOWED"),
            PlaybackError::RenewalRequired | PlaybackError::ResourceLimit => {
                (StatusCode::CONFLICT, "PLAYBACK_RENEWAL_REQUIRED")
            }
            PlaybackError::InvalidResource => {
                (StatusCode::BAD_REQUEST, "PLAYBACK_INVALID_RESOURCE")
            }
        };
        ApiError::new(status, code, error.to_string())
    }
}

impl From<crate::api::routes::clouddrive2::ConnectRefusal> for ApiError {
    fn from(refusal: crate::api::routes::clouddrive2::ConnectRefusal) -> Self {
        use crate::api::routes::clouddrive2::ConnectRefusal;
        // Not 401: clients read that as their own session having expired.
        let (status, code) = match refusal {
            ConnectRefusal::Unreachable { .. } => {
                (StatusCode::BAD_GATEWAY, "CLOUDDRIVE2_UNREACHABLE")
            }
            ConnectRefusal::TokenRejected { .. } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "CLOUDDRIVE2_TOKEN_REJECTED",
            ),
        };
        let error = ApiError::new(status, code, refusal.to_string());
        match refusal.reason() {
            Some(reason) => error.with_details(serde_json::json!({ "reason": reason })),
            None => error,
        }
    }
}

impl From<crate::openlist::CheckError> for ApiError {
    fn from(error: crate::openlist::CheckError) -> Self {
        use crate::openlist::CheckError;
        let message = error.to_string();
        match error {
            CheckError::Unreachable { reason } => {
                ApiError::new(StatusCode::BAD_GATEWAY, "OPENLIST_UNREACHABLE", message)
                    .with_details(serde_json::json!({ "reason": reason }))
            }
            // Not 401: clients read that as their own session having expired.
            CheckError::TokenRejected => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "OPENLIST_TOKEN_REJECTED",
                message,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_sources_do_not_reach_error_responses_but_validation_stays_actionable() {
        let stored_json = serde_json::from_str::<u64>("\"stored-secret-value\"").unwrap_err();
        assert!(stored_json.to_string().contains("stored-secret-value"));
        let errors = [
            ApiError::from(stored_json),
            ApiError::from(std::io::Error::other("private-filesystem-detail")),
            ApiError::from(Error::database("private-database-detail")),
            ApiError::from(Error::other("private-service-detail")),
        ];
        for error in errors {
            assert_eq!(error.status, StatusCode::INTERNAL_SERVER_ERROR);
            assert!(!error.message.contains("secret"));
            assert!(!error.message.contains("private"));
        }
        let auth_database = ApiError::from(AuthError::Database("private-auth-detail".to_string()));
        assert_eq!(auth_database.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(auth_database.code, "SERVICE_UNAVAILABLE");
        assert!(!auth_database.message.contains("private"));
        let validation = ApiError::from(Error::validation("At most 100 IDs are allowed"));
        assert_eq!(validation.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(validation.message, "At most 100 IDs are allowed");
        let per_streamer = ApiError::from(srec_sqlite::DbError::from(
            crate::credentials::ProfileError::PerStreamerOnly("per streamer"),
        ));
        assert_eq!(per_streamer.status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    /// The player chooses its message by these.
    #[test]
    fn an_unavailable_conversion_says_what_ffmpeg_lacks() {
        use srec_processors::hevc_playback::UnavailableReason;

        for (reason, details) in [
            (
                UnavailableReason::FfmpegTooOld { required: (8, 0) },
                serde_json::json!({ "reason": "ffmpeg_too_old", "required_version": "8.0" }),
            ),
            (
                UnavailableReason::FfmpegMissing,
                serde_json::json!({ "reason": "ffmpeg_missing", "required_version": null }),
            ),
        ] {
            let error = ApiError::from(ConversionError::Unavailable(reason));
            assert_eq!(error.status, StatusCode::NOT_IMPLEMENTED);
            assert_eq!(error.code, "HEVC_CONVERSION_UNAVAILABLE");
            assert_eq!(error.details, Some(details));
        }
    }

    #[test]
    fn route_internal_errors_use_literal_messages_or_typed_mapping() {
        // Keep stored/backend values out of ad-hoc 500 responses. Request validation remains
        // free to explain the caller's own invalid fields.
        let routes = [
            include_str!("routes/config.rs"),
            include_str!("routes/engines.rs"),
            include_str!("routes/templates.rs"),
            include_str!("routes/credential_profiles.rs"),
            include_str!("routes/notifications.rs"),
            include_str!("routes/export_import.rs"),
            include_str!("routes/filters.rs"),
            include_str!("routes/media.rs"),
            include_str!("routes/logging.rs"),
            include_str!("routes/logging/archive.rs"),
            include_str!("routes/pipeline/interrupted.rs"),
            include_str!("routes/sessions.rs"),
            include_str!("routes/stream_proxy.rs"),
            include_str!("routes/stream_proxy/ssrf.rs"),
            include_str!("routes/stream_proxy/upstream.rs"),
            include_str!("routes/stream_proxy/hls.rs"),
            include_str!("routes/stream_proxy/managed.rs"),
            include_str!("routes/baidupcs.rs"),
            include_str!("routes/aliyunpan.rs"),
            include_str!("routes/clouddrive2.rs"),
            include_str!("routes/ffmpeg.rs"),
        ];
        for source in routes {
            for call in source.split("ApiError::internal(").skip(1) {
                assert!(
                    call.trim_start().starts_with('"'),
                    "internal responses must not interpolate backend details"
                );
            }
        }
    }
}
