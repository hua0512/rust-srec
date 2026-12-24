//! AList/OpenList connection routes.
//!
//! rust-srec keeps one AList/OpenList connection (server URL and API token),
//! which the STRM step signs its links to that server with. These routes check
//! it, replace it and forget it. A connection is saved only after the server
//! confirmed the token. No response carries the token, and the request that
//! holds it is never logged.

use std::sync::Arc;
use std::time::Duration;

use axum::{Json, Router, routing::post};

use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::ApiJson;
use crate::api::server::AppState;
use crate::openlist::{self, CheckError, Connection, ConnectionStore};

/// Bound on a connection check.
const CHECK_TIMEOUT: Duration = Duration::from_secs(8);

/// Create the AList/OpenList tools router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/status", post(openlist_status))
        .route("/connect", post(openlist_connect))
        .route("/disconnect", post(openlist_disconnect))
}

/// An AList or OpenList server and its API token. Deliberately not `Debug`,
/// so the token cannot reach a log through it.
#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct OpenListConnectRequest {
    /// The address links to the server start with, such as
    /// `http://192.168.1.10:5244`; a path prefix is allowed.
    pub server_url: String,
    /// The token in the server's settings, not a login token.
    pub api_token: String,
}

/// What a check of the saved connection found.
#[derive(Debug, Clone, Copy, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpenListState {
    /// The server confirmed the token.
    Connected,
    /// Neither AList nor OpenList answered at the server URL.
    Unreachable,
    /// The token is not the server's, for example after it was reset there.
    /// Links signed with it do not open.
    TokenRejected,
}

/// The saved AList/OpenList connection and what checking it found.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct OpenListStatusResponse {
    /// A connection is saved.
    pub configured: bool,
    /// The saved server URL in normalised form; `null` when none is saved.
    pub server_url: Option<String>,
    /// The check of the saved connection; `null` when none is saved.
    pub state: Option<OpenListState>,
    /// Why the server is unreachable, as a short sentence for the user.
    pub error: Option<String>,
}

impl OpenListStatusResponse {
    fn not_configured() -> Self {
        Self {
            configured: false,
            server_url: None,
            state: None,
            error: None,
        }
    }

    fn configured(connection: Connection, checked: Result<(), CheckError>) -> Self {
        let (state, error) = match checked {
            Ok(()) => (OpenListState::Connected, None),
            Err(CheckError::Unreachable { reason }) => (OpenListState::Unreachable, Some(reason)),
            Err(CheckError::TokenRejected) => (OpenListState::TokenRejected, None),
        };
        Self {
            configured: true,
            server_url: Some(connection.server_url),
            state: Some(state),
            error,
        }
    }
}

fn store() -> ApiResult<Arc<dyn ConnectionStore>> {
    openlist::connection_store()
        .ok_or_else(|| ApiError::internal("AList/OpenList connection storage is not available"))
}

#[utoipa::path(
    post,
    path = "/api/tools/openlist/status",
    tag = "tools",
    responses(
        (status = 200, description = "The saved connection, checked against the server", body = OpenListStatusResponse),
        (status = 400, description = "The saved connection is unreadable and must be connected again (BAD_REQUEST)", body = crate::api::error::ApiErrorResponse),
        (status = 500, description = "The saved connection could not be loaded from storage", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn openlist_status() -> ApiResult<Json<OpenListStatusResponse>> {
    let Some(connection) = store()?.load().await? else {
        return Ok(Json(OpenListStatusResponse::not_configured()));
    };
    let checked = openlist::check(&connection, CHECK_TIMEOUT).await;
    Ok(Json(OpenListStatusResponse::configured(
        connection, checked,
    )))
}

#[utoipa::path(
    post,
    path = "/api/tools/openlist/connect",
    tag = "tools",
    request_body = OpenListConnectRequest,
    responses(
        (status = 200, description = "Connection checked and saved", body = OpenListStatusResponse),
        (status = 422, description = "Invalid server URL, or an API token that is empty or holds anything but visible ASCII (VALIDATION_ERROR), or a token that is not the server's (OPENLIST_TOKEN_REJECTED); nothing was saved", body = crate::api::error::ApiErrorResponse),
        (status = 502, description = "Neither AList nor OpenList answered at the server URL (OPENLIST_UNREACHABLE); nothing was saved", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
#[tracing::instrument(skip_all)]
pub async fn openlist_connect(
    ApiJson(request): ApiJson<OpenListConnectRequest>,
) -> ApiResult<Json<OpenListStatusResponse>> {
    let connection = Connection::new(&request.server_url, &request.api_token)?;
    let store = store()?;
    openlist::check(&connection, CHECK_TIMEOUT).await?;
    // The saved connection is never read here, so saving replaces one that
    // cannot be read as well.
    store.save(&connection).await?;
    tracing::info!(server_url = %connection.server_url, "Saved the AList/OpenList connection");
    Ok(Json(OpenListStatusResponse::configured(connection, Ok(()))))
}

#[utoipa::path(
    post,
    path = "/api/tools/openlist/disconnect",
    tag = "tools",
    responses(
        (status = 200, description = "No connection is saved any more, whether or not one was", body = OpenListStatusResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn openlist_disconnect() -> ApiResult<Json<OpenListStatusResponse>> {
    store()?.clear().await?;
    tracing::info!("Removed the saved AList/OpenList connection");
    Ok(Json(OpenListStatusResponse::not_configured()))
}
