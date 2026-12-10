//! CloudDrive2 connection routes.
//!
//! rust-srec keeps one CloudDrive2 connection (server URL and API token) for
//! the CloudDrive2 upload step. These routes check it, replace it and forget
//! it. A connection is saved only after CloudDrive2 answered at its URL and
//! accepted its token. No response carries the token, and the request that
//! holds it is never logged.

use std::sync::Arc;
use std::time::Duration;

use axum::{Json, Router, routing::post};

use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::ApiJson;
use crate::api::server::AppState;
use crate::clouddrive2::{self, Connection, ConnectionStatus, ConnectionStore};

/// Bound on each CloudDrive2 call of a connection check.
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/// Create the CloudDrive2 tools router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/status", post(clouddrive2_status))
        .route("/connect", post(clouddrive2_connect))
        .route("/disconnect", post(clouddrive2_disconnect))
}

/// A CloudDrive2 server and an API token to connect with. Deliberately not
/// `Debug`, so the token cannot reach a log through it.
#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct CloudDrive2ConnectRequest {
    /// CloudDrive2's address, such as `http://192.168.1.10:19798`; a path
    /// prefix is allowed for a reverse proxy.
    pub server_url: String,
    /// An API token created in CloudDrive2's settings.
    pub api_token: String,
}

/// The saved CloudDrive2 connection and what checking it found.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct CloudDrive2StatusResponse {
    /// A connection is saved.
    pub configured: bool,
    /// The saved server URL in normalised form; `null` when none is saved.
    pub server_url: Option<String>,
    /// The check of the saved connection; `null` when none is saved.
    pub status: Option<CloudDrive2ConnectionStatus>,
}

impl CloudDrive2StatusResponse {
    fn not_configured() -> Self {
        Self {
            configured: false,
            server_url: None,
            status: None,
        }
    }

    fn configured(connection: &Connection, status: ConnectionStatus) -> Self {
        Self {
            configured: true,
            server_url: Some(connection.server_url.clone()),
            status: Some(status.into()),
        }
    }
}

/// What a check of a CloudDrive2 connection found.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct CloudDrive2ConnectionStatus {
    /// CloudDrive2 answered at the server URL.
    pub reachable: bool,
    /// A short sentence for the user when something is wrong.
    pub error: Option<String>,
    /// CloudDrive2 has finished starting up.
    pub server_ready: bool,
    /// CloudDrive2 is signed in to its own account.
    pub cd2_logged_in: bool,
    /// That account, masked by CloudDrive2 (`abcd***.com`).
    pub cd2_user: Option<String>,
    /// CloudDrive2 recognised the API token or accepted it on a call that
    /// needs one.
    pub token_accepted: bool,
    pub token_name: Option<String>,
    /// The folder the token is confined to; `/` for none.
    pub token_root_dir: Option<String>,
    pub token_expires_in_secs: Option<u64>,
    /// CloudDrive2 reported the token's permissions. It does so only for the
    /// API tokens created in its settings; without them
    /// `missing_permissions` is empty.
    pub permissions_known: bool,
    /// Permissions the upload step probably needs that the token lacks, by
    /// their CloudDrive2 names, such as `allow_write`. Advisory: which
    /// permission gates which call is not documented.
    pub missing_permissions: Vec<String>,
}

impl From<ConnectionStatus> for CloudDrive2ConnectionStatus {
    fn from(status: ConnectionStatus) -> Self {
        let ConnectionStatus {
            reachable,
            error,
            server_ready,
            cd2_logged_in,
            cd2_user,
            token_accepted,
            token_name,
            token_root_dir,
            token_expires_in_secs,
            permissions_known,
            missing_permissions,
        } = status;
        Self {
            reachable,
            error,
            server_ready,
            cd2_logged_in,
            cd2_user,
            token_accepted,
            token_name,
            token_root_dir,
            token_expires_in_secs,
            permissions_known,
            missing_permissions,
        }
    }
}

/// Why `/connect` saved nothing. `reason` is the check's sentence for the
/// user.
#[derive(Debug, thiserror::Error)]
pub enum ConnectRefusal {
    #[error("CloudDrive2 did not answer at this server URL")]
    Unreachable { reason: Option<String> },
    #[error("CloudDrive2 did not accept the API token")]
    TokenRejected { reason: Option<String> },
}

impl ConnectRefusal {
    /// The refusal `status` calls for, if any.
    fn of(status: &ConnectionStatus) -> Option<Self> {
        let reason = status.error.clone();
        if !status.reachable {
            Some(Self::Unreachable { reason })
        } else if !status.token_accepted {
            Some(Self::TokenRejected { reason })
        } else {
            None
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Unreachable { reason } | Self::TokenRejected { reason } => reason.as_deref(),
        }
    }
}

fn store() -> ApiResult<Arc<dyn ConnectionStore>> {
    clouddrive2::connection_store()
        .ok_or_else(|| ApiError::internal("CloudDrive2 connection storage is not available"))
}

#[utoipa::path(
    post,
    path = "/api/tools/clouddrive2/status",
    tag = "tools",
    responses(
        (status = 200, description = "The saved connection, checked against CloudDrive2", body = CloudDrive2StatusResponse),
        (status = 500, description = "The saved connection could not be read", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn clouddrive2_status() -> ApiResult<Json<CloudDrive2StatusResponse>> {
    let Some(connection) = store()?.load().await? else {
        return Ok(Json(CloudDrive2StatusResponse::not_configured()));
    };
    let status = clouddrive2::probe(&connection, PROBE_TIMEOUT).await;
    Ok(Json(CloudDrive2StatusResponse::configured(
        &connection,
        status,
    )))
}

#[utoipa::path(
    post,
    path = "/api/tools/clouddrive2/connect",
    tag = "tools",
    request_body = CloudDrive2ConnectRequest,
    responses(
        (status = 200, description = "Connection checked and saved", body = CloudDrive2StatusResponse),
        (status = 422, description = "Invalid server URL or empty API token (VALIDATION_ERROR), or CloudDrive2 did not accept the API token (CLOUDDRIVE2_TOKEN_REJECTED); nothing was saved", body = crate::api::error::ApiErrorResponse),
        (status = 502, description = "CloudDrive2 did not answer at the server URL (CLOUDDRIVE2_UNREACHABLE); nothing was saved", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
#[tracing::instrument(skip_all)]
pub async fn clouddrive2_connect(
    ApiJson(request): ApiJson<CloudDrive2ConnectRequest>,
) -> ApiResult<Json<CloudDrive2StatusResponse>> {
    let connection = Connection::new(&request.server_url, &request.api_token)?;
    let store = store()?;
    let saved = match store.load().await {
        Ok(saved) => saved,
        // Connecting replaces the saved connection, so one that cannot be
        // read costs only its device id.
        Err(error) => {
            tracing::warn!(error = %error, "Replacing a saved CloudDrive2 connection that cannot be read");
            None
        }
    };
    let connection = connection.with_device_of(saved.as_ref());

    let status = clouddrive2::probe(&connection, PROBE_TIMEOUT).await;
    if let Some(refusal) = ConnectRefusal::of(&status) {
        return Err(refusal.into());
    }
    store.save(&connection).await?;
    tracing::info!(server_url = %connection.server_url, "Saved the CloudDrive2 connection");
    Ok(Json(CloudDrive2StatusResponse::configured(
        &connection,
        status,
    )))
}

#[utoipa::path(
    post,
    path = "/api/tools/clouddrive2/disconnect",
    tag = "tools",
    responses(
        (status = 200, description = "No connection is saved any more, whether or not one was", body = CloudDrive2StatusResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn clouddrive2_disconnect() -> ApiResult<Json<CloudDrive2StatusResponse>> {
    store()?.clear().await?;
    tracing::info!("Removed the saved CloudDrive2 connection");
    Ok(Json(CloudDrive2StatusResponse::not_configured()))
}
