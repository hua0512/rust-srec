//! The saved AList/OpenList connection and the link signatures it creates.
//!
//! AList and OpenList refuse a `/d/` download link without a signature while
//! their **Sign all** setting is on, which is the default. The signature is an
//! HMAC of the file's path under the server's own API token, so whoever holds
//! the token can sign any path without asking the server. rust-srec keeps one
//! connection, the server URL and that token, and the STRM step signs its
//! links to that server with it.
//!
//! The same token gives full administrator access to the server's API, so
//! neither errors nor logs ever contain it. The service container installs the
//! [`ConnectionStore`] that persists it ([`set_connection_store`]); the API
//! routes and the STRM step read it from there.

use std::error::Error as _;
use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE;
use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tracing::warn;
use url::Url;

use srec_core::domain::proxy::ProxyTarget;
use srec_core::utils::http_client::{install_rustls_provider, service_client};
use srec_core::{CoreError, CoreResult};

/// `tool_credentials.tool` value of the saved connection, stored under the
/// empty `account_key`: there is one connection.
pub const CREDENTIAL_TOOL: &str = "openlist";

/// The saved connection, as the [`ConnectionStore`] persists it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    /// The address links to the server start with, such as
    /// `http://192.168.1.10:5244`, without a trailing slash.
    pub server_url: String,
    /// The server's API token. Never returned by the API or logged.
    pub api_token: String,
}

impl Connection {
    /// A connection to `server_url` with the server's `api_token`.
    ///
    /// The URL must be `http` or `https` with a host and no user name,
    /// password, query or fragment; a path prefix is kept, for a server that
    /// is served from a subdirectory. Surrounding whitespace is trimmed from
    /// both values, and the token must then be visible ASCII without spaces.
    /// An unusable value is a [`CoreError::Validation`] that names the problem
    /// without quoting either input.
    pub fn new(server_url: &str, api_token: &str) -> CoreResult<Self> {
        let invalid_url =
            |reason: &str| CoreError::Validation(format!("The server URL is not valid: {reason}"));
        let url = Url::parse(server_url.trim())
            .map_err(|_| invalid_url("enter a full URL such as http://host:5244"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(invalid_url("it must start with http:// or https://"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(invalid_url("it must not contain a user name or password"));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(invalid_url("it must not contain a query or fragment"));
        }
        let api_token = api_token.trim();
        if api_token.is_empty() {
            return Err(CoreError::Validation("Enter the API token".to_owned()));
        }
        // The token is sent as an HTTP header value. Anything else, such as a
        // zero-width character picked up when pasting, is a copying mistake.
        if !api_token.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(CoreError::Validation(
                "The API token may contain only visible ASCII characters, without spaces; copy it again from the server's settings"
                    .to_owned(),
            ));
        }
        Ok(Self {
            server_url: url.as_str().trim_end_matches('/').to_owned(),
            api_token: api_token.to_owned(),
        })
    }

    /// `link` with a signature that never expires, when it is a `/d/` link of
    /// this server without one. `None` for every other link, so a signature
    /// never reaches another site.
    pub fn sign(&self, link: &str) -> Option<String> {
        let server = Url::parse(&self.server_url).ok()?;
        let target = Url::parse(link).ok()?;
        if target.origin() != server.origin()
            || target.query_pairs().any(|(name, _)| name == "sign")
        {
            return None;
        }
        let path = target
            .path()
            .strip_prefix(server.path().trim_end_matches('/'))?
            .strip_prefix("/d/")?;

        // The server checks the signature against the decoded path, with `\`
        // read as `/` and empty segments dropped.
        let path: Vec<u8> = percent_decode_str(path).collect();
        let mut mac = Hmac::<Sha256>::new_from_slice(self.api_token.as_bytes()).ok()?;
        for segment in path
            .split(|byte| matches!(byte, b'/' | b'\\'))
            .filter(|segment| !segment.is_empty())
        {
            mac.update(b"/");
            mac.update(segment);
        }
        // The signature covers its expiry time; 0 stands for none.
        mac.update(b":0");
        let signature = URL_SAFE.encode(mac.finalize().into_bytes());

        let (address, fragment) = link.split_at(link.find('#').unwrap_or(link.len()));
        let separator = if address.contains('?') { '&' } else { '?' };
        Some(format!("{address}{separator}sign={signature}:0{fragment}"))
    }
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("server_url", &self.server_url)
            .field("api_token", &"<redacted>")
            .finish()
    }
}

/// Persistence of the one saved [`Connection`].
#[async_trait]
pub trait ConnectionStore: Send + Sync {
    /// The saved connection, or `None` when no server is connected.
    ///
    /// A saved connection that cannot be read is a
    /// [`CoreError::Configuration`]: reading it again gives the same result
    /// until the server is connected again. Any other error is a storage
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
        warn!("An AList/OpenList connection store is already installed; keeping the first one");
    }
}

/// The installed store, if any. Without one (as in unit tests) no server
/// reads as connected.
pub fn connection_store() -> Option<Arc<dyn ConnectionStore>> {
    CONNECTION_STORE.get().cloned()
}

/// Why a connection cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckError {
    /// `reason` is a short sentence for the user.
    #[error("AList or OpenList did not answer at this server URL")]
    Unreachable { reason: String },
    #[error("This is not the server's API token")]
    TokenRejected,
}

/// The envelope of every AList/OpenList API answer. Failures come with HTTP
/// status 200 too, so only `code` tells them apart. Deliberately not `Debug`:
/// `data` holds the token.
#[derive(Deserialize)]
struct SettingAnswer {
    code: i64,
    data: Option<Setting>,
}

#[derive(Deserialize)]
struct Setting {
    value: String,
}

/// Checks that the server answers and that `connection` holds the token it
/// verifies signatures with, bounded by `timeout`.
///
/// A login token passes the server's own check but creates signatures it
/// refuses, so the token is compared with the one in the server's settings.
pub async fn check(connection: &Connection, timeout: Duration) -> Result<(), CheckError> {
    let unreachable = |reason: String| CheckError::Unreachable { reason };
    install_rustls_provider();
    let client =
        service_client(&ProxyTarget::Direct).map_err(|error| unreachable(error.to_string()))?;
    let url = format!("{}/api/admin/setting/get?key=token", connection.server_url);
    let response = client
        .get(&url)
        .header("Authorization", &connection.api_token)
        .timeout(timeout)
        .send()
        .await
        .map_err(|error| unreachable(root_cause(&error)))?;

    // The token is not sent on to another address, and links that start with
    // the old one would not match the server's.
    let answered_by = response.url().origin();
    if Url::parse(&url).map(|url| url.origin()) != Ok(answered_by.clone()) {
        return Err(unreachable(format!(
            "The server redirects to {}; enter that address",
            answered_by.ascii_serialization()
        )));
    }

    let status = response.status();
    let answer: SettingAnswer = response.json().await.map_err(|_| {
        unreachable(format!(
            "The answer (HTTP {}) is not one from AList or OpenList",
            status.as_u16()
        ))
    })?;
    match (answer.code, answer.data) {
        (200, Some(token)) if token.value == connection.api_token => Ok(()),
        (200 | 401 | 403, _) => Err(CheckError::TokenRejected),
        (code, _) => Err(unreachable(format!("The server answered with code {code}"))),
    }
}

/// The innermost cause of `error`, such as "Connection refused"; the outer
/// messages say only that a request failed.
fn root_cause(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "The server did not answer in time".to_owned();
    }
    let mut cause = error.source();
    while let Some(inner) = cause.and_then(|cause| cause.source()) {
        cause = Some(inner);
    }
    cause.map_or_else(|| "The request failed".to_owned(), ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The expected values were computed outside this crate; AList 3.70.0 and
    /// OpenList 4.2.10 accept signatures of this form.
    #[test]
    fn only_unsigned_download_links_of_the_server_are_signed() {
        const NON_ASCII: &str = "LAsyxbs5rUIZ9XUw1GPa4W9PZjHpIVbR4XSAOSFZjcc=:0";
        const PLAIN: &str = "8iCLYL2aBIuuwlDVk9wC1UlYMM5ZpvwVY3lEY0vsgmo=:0";
        let encoded = "recordings/%E4%B8%BB%E6%92%AD%20A/%E7%AC%AC1%E6%AE%B5%20%231%20100%25.mp4";

        for (server, link, signed) in [
            // The path is signed as the server decodes it.
            (
                "http://nas:5244/",
                format!("http://nas:5244/d/{encoded}"),
                Some(format!("http://nas:5244/d/{encoded}?sign={NON_ASCII}")),
            ),
            // A path prefix is not part of the signed path. Case, a default
            // port, doubled slashes and the template's own query do not matter.
            (
                "https://nas.example/files",
                "HTTPS://NAS.example:443/files/d//a/b.mp4?x=1#t".to_owned(),
                Some(format!(
                    "HTTPS://NAS.example:443/files/d//a/b.mp4?x=1&sign={PLAIN}#t"
                )),
            ),
            // Never sign for another host, port, scheme, prefix or route.
            (
                "http://nas:5244",
                "http://other:5244/d/a/b.mp4".to_owned(),
                None,
            ),
            (
                "http://nas:5244",
                "http://nas:5245/d/a/b.mp4".to_owned(),
                None,
            ),
            (
                "http://nas:5244",
                "https://nas:5244/d/a/b.mp4".to_owned(),
                None,
            ),
            (
                "http://nas:5244",
                "http://nas:5244@other/d/a/b.mp4".to_owned(),
                None,
            ),
            (
                "http://nas:5244/x",
                "http://nas:5244/xy/d/a/b.mp4".to_owned(),
                None,
            ),
            (
                "http://nas:5244",
                "http://nas:5244/dav/d/a/b.mp4".to_owned(),
                None,
            ),
            ("http://nas:5244", "/d/a/b.mp4".to_owned(), None),
            (
                "http://nas:5244",
                "http://nas:5244/d/a/b.mp4?sign=own".to_owned(),
                None,
            ),
        ] {
            let connection =
                Connection::new(server, " openlist-test-token ").expect("a valid connection");
            assert_eq!(connection.sign(&link), signed, "{server} {link}");
        }
    }
}
