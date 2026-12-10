//! The saved CloudDrive2 connection and its health check.
//!
//! rust-srec keeps one CloudDrive2 connection: the server URL, an API token
//! created in CloudDrive2's settings, and this installation's device id for
//! the remote upload channel. The service container installs the
//! [`ConnectionStore`] that persists it ([`set_connection_store`]); the API
//! routes and the upload processor read it from there.
//!
//! CloudDrive2 normally runs on the LAN or on the same host, so its requests
//! always go out directly, without a proxy. Neither errors nor logs ever
//! contain the API token.

use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ::clouddrive2::{Client, ServerUrl, Timeouts, TokenPermissions};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::warn;

use srec_core::domain::proxy::ProxyTarget;
use srec_core::utils::http_client::{install_rustls_provider, service_client};
use srec_core::{CoreError, CoreResult};

/// `tool_credentials.tool` value of the saved connection, stored under the
/// empty `account_key`: there is one connection.
pub const CREDENTIAL_TOOL: &str = "clouddrive2";

/// The saved connection, as the [`ConnectionStore`] persists it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    /// The server URL in [`ServerUrl`] form, such as `http://192.168.1.10:19798`.
    pub server_url: String,
    /// A CloudDrive2 API token. Never returned by the API or logged.
    pub api_token: String,
    /// This installation's identity on the remote upload channel. CloudDrive2
    /// keeps one channel per device id and hands unanswered requests to the
    /// channel that replaces it, so the id is saved with the connection and
    /// stays the same across restarts. Every connect creates a new one.
    pub device_id: String,
}

impl Connection {
    /// A connection to `server_url` that authenticates with `api_token`, with
    /// a new device id.
    ///
    /// The URL must be `http` or `https` with a host and no user name,
    /// password, query or fragment. It is kept in normalised form, so two
    /// spellings of the same server compare equal. Surrounding whitespace is
    /// trimmed from both values, and the token must then be visible ASCII
    /// without spaces. An unusable value is a
    /// [`CoreError::Validation`] that names the problem without quoting
    /// either input.
    pub fn new(server_url: &str, api_token: &str) -> CoreResult<Self> {
        let server = ServerUrl::parse(server_url).map_err(|error| {
            CoreError::Validation(match error {
                ::clouddrive2::Error::InvalidServerUrl(reason) => {
                    format!("The CloudDrive2 server URL is not valid: {reason}")
                }
                other => format!("The CloudDrive2 server URL is not valid: {other}"),
            })
        })?;
        let api_token = api_token.trim();
        if api_token.is_empty() {
            return Err(CoreError::Validation(
                "Enter a CloudDrive2 API token".to_owned(),
            ));
        }
        // The token is sent as an HTTP bearer token, which is visible ASCII
        // without spaces. Anything else, such as a zero-width character
        // picked up when pasting, is a copying mistake; refusing it here
        // reports it as one, where the HTTP client would fail later and the
        // connection check would read as an unreachable server.
        if !api_token.bytes().all(|byte| matches!(byte, 0x21..=0x7E)) {
            return Err(CoreError::Validation(
                "The CloudDrive2 API token may contain only visible ASCII characters, without spaces; copy it again from CloudDrive2's settings"
                    .to_owned(),
            ));
        }
        Ok(Self {
            server_url: server.as_str().to_owned(),
            api_token: api_token.to_owned(),
            device_id: uuid::Uuid::new_v4().to_string(),
        })
    }
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("server_url", &self.server_url)
            .field("api_token", &"<redacted>")
            .field("device_id", &self.device_id)
            .finish()
    }
}

/// Persistence of the one saved [`Connection`].
#[async_trait]
pub trait ConnectionStore: Send + Sync {
    /// The saved connection, or `None` when CloudDrive2 is not connected.
    ///
    /// A saved connection that cannot be read is a
    /// [`CoreError::Configuration`]: reading it again gives the same result
    /// until CloudDrive2 is connected again. Any other error is a storage
    /// failure and may be transient. An error never quotes the saved token,
    /// so callers may log it.
    async fn load(&self) -> CoreResult<Option<Connection>>;

    /// Saves `connection`, replacing any earlier one.
    async fn save(&self, connection: &Connection) -> CoreResult<()>;

    /// Forgets the saved connection; succeeds when none is saved.
    async fn clear(&self) -> CoreResult<()>;
}

static CONNECTION_STORE: OnceLock<Arc<dyn ConnectionStore>> = OnceLock::new();

/// Installs the process-wide store, once at startup by the service container
/// after the database pools exist. Later calls keep the first store.
pub fn set_connection_store(store: Arc<dyn ConnectionStore>) {
    if CONNECTION_STORE.set(store).is_err() {
        warn!("A CloudDrive2 connection store is already installed; keeping the first one");
    }
}

/// The installed store, if any. Without one (as in unit tests) CloudDrive2
/// reads as not connected.
pub fn connection_store() -> Option<Arc<dyn ConnectionStore>> {
    CONNECTION_STORE.get().cloned()
}

/// What a connection check found. `error` is a short sentence for the user
/// when something is wrong.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionStatus {
    /// CloudDrive2 answered at the server URL.
    pub reachable: bool,
    pub error: Option<String>,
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
    /// CloudDrive2 reported the token's permissions; without them
    /// `missing_permissions` is empty.
    pub permissions_known: bool,
    /// Permissions that the upload step probably needs and the token lacks,
    /// by their CloudDrive2 names, such as `allow_write`. Advisory: which
    /// permission gates which call is inferred, not documented.
    pub missing_permissions: Vec<String>,
}

/// Checks `connection` with every call bounded by `timeout`.
pub async fn probe(connection: &Connection, timeout: Duration) -> ConnectionStatus {
    match client_for(connection) {
        Ok(client) => probe_client(&client.with_timeouts(Timeouts::uniform(timeout))).await,
        Err(error) => ConnectionStatus {
            error: Some(error.to_string()),
            ..ConnectionStatus::default()
        },
    }
}

/// A CloudDrive2 client for `connection` on a direct connection.
pub(crate) fn client_for(connection: &Connection) -> CoreResult<Client> {
    let invalid = |error: ::clouddrive2::Error| {
        CoreError::Configuration(format!(
            "The saved CloudDrive2 connection is invalid: {error}"
        ))
    };
    let server = ServerUrl::parse(&connection.server_url).map_err(invalid)?;
    install_rustls_provider();
    // The upload channel is one response that lasts a whole upload, so the
    // HTTP client must not set an overall request timeout. `service_client`
    // sets none; the CloudDrive2 client bounds each call itself.
    let http = service_client(&ProxyTarget::Direct)?;
    Client::new(http, server, &connection.api_token).map_err(invalid)
}

/// [`probe`] with an existing client and its time limits.
pub(crate) async fn probe_client(client: &Client) -> ConnectionStatus {
    let mut status = ConnectionStatus::default();
    let info = match client.system_info().await {
        Ok(info) => info,
        Err(error) => {
            status.error = Some(format!("CloudDrive2 is not reachable: {error}"));
            return status;
        }
    };
    status.reachable = true;
    status.server_ready = info.system_ready;
    status.cd2_logged_in = info.is_login;
    status.cd2_user = Some(info.user_name).filter(|name| !name.is_empty());
    if !info.system_ready {
        status.error = Some(match info.system_message.filter(|m| !m.is_empty()) {
            Some(message) => format!("CloudDrive2 is not ready: {message}"),
            None => "CloudDrive2 is not ready yet".to_owned(),
        });
    } else if !info.is_login {
        status.error = Some("CloudDrive2 is not signed in to its account".to_owned());
    }

    match client.api_token_info().await {
        Ok(token) => {
            status.token_accepted = true;
            status.token_name = Some(token.friendly_name).filter(|name| !name.is_empty());
            status.token_root_dir = Some(if token.root_dir.is_empty() {
                "/".to_owned()
            } else {
                token.root_dir
            });
            status.token_expires_in_secs = token.expires_in;
            if let Some(permissions) = token.permissions {
                status.permissions_known = true;
                status.missing_permissions = missing_permissions(&permissions)
                    .into_iter()
                    .map(str::to_owned)
                    .collect();
            }
        }
        Err(_) => {
            // CloudDrive2 describes only the API tokens created in its
            // settings. Whether it accepts any other value only shows on a
            // call that needs a token.
            match client.list_folder("/", false).await {
                Ok(_) => status.token_accepted = true,
                Err(error) => {
                    let message = if error.is_unauthenticated() {
                        "CloudDrive2 rejected the API token".to_owned()
                    } else {
                        format!("Could not check the API token: {error}")
                    };
                    status.error.get_or_insert(message);
                }
            }
        }
    }
    status
}

/// The permissions an upload step probably needs that `permissions` lacks.
pub(crate) fn missing_permissions(permissions: &TokenPermissions) -> Vec<&'static str> {
    [
        ("allow_write", permissions.allow_write),
        ("allow_list", permissions.allow_list),
        ("allow_create_folder", permissions.allow_create_folder),
        (
            "allow_get_transfer_tasks",
            permissions.allow_get_transfer_tasks,
        ),
        (
            "allow_modify_transfer_tasks",
            permissions.allow_modify_transfer_tasks,
        ),
        ("allow_push_message", permissions.allow_push_message),
    ]
    .into_iter()
    .filter_map(|(name, allowed)| (!allowed).then_some(name))
    .collect()
}
