//! Cross-origin policy shared by the router's `CorsLayer` and by handlers
//! that write their own CORS headers (`routes::stream_proxy`).

use std::net::IpAddr;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tracing::{info, warn};

use crate::api::error::ApiError;

/// Comma-separated list of exact origins (`scheme://host[:port]`) allowed to
/// call the API from a browser while authentication is disabled.
pub const CORS_ORIGINS_ENV: &str = "API_CORS_ORIGINS";

/// Origins allowed when `API_CORS_ORIGINS` is unset and the API runs without
/// an `AuthService`: the Vite dev server (`frontend/package.json` runs it on
/// 15275), the origin of the desktop app's page, and the ones that desktop apps
/// up to 0.9 use when they connect to this server.
pub const DEFAULT_UNAUTHENTICATED_ORIGINS: [&str; 6] = [
    "http://localhost:15275",
    "http://127.0.0.1:15275",
    "http://[::1]:15275",
    "app://rust-srec",
    "tauri://localhost",
    "http://tauri.localhost",
];

/// Which origins may make cross-origin browser requests.
#[derive(Clone, Debug)]
pub enum CorsPolicy {
    /// Every origin, answered with `Access-Control-Allow-Origin: *`.
    ///
    /// Used while `AppState::auth_service` is set, where `AuthLayer` — not
    /// the origin — is what stands between a caller and a protected route.
    AnyOrigin,
    /// Only these exact origins, compared byte-for-byte against the request's
    /// `Origin` header.
    ///
    /// Used while `AppState::auth_service` is `None`, where no route has any
    /// other check. On its own this variant only controls response headers,
    /// which browsers enforce for reads; [`OriginGuard`] is what turns it
    /// into a request-side rule.
    Exact(Arc<[HeaderValue]>),
}

impl CorsPolicy {
    /// Build the router-wide layer. Callers add the method/header/expose
    /// rules; only the origin rule differs between variants.
    pub fn layer(&self) -> CorsLayer {
        let layer = CorsLayer::new();
        match self {
            Self::AnyOrigin => layer.allow_origin(Any),
            Self::Exact(origins) => layer.allow_origin(AllowOrigin::list(origins.iter().cloned())),
        }
    }

    /// Value for `Access-Control-Allow-Origin`, or `None` when `origin` is
    /// not allowed and the header must be omitted entirely.
    pub fn allow_origin_value(&self, origin: Option<&HeaderValue>) -> Option<HeaderValue> {
        match self {
            Self::AnyOrigin => Some(HeaderValue::from_static("*")),
            Self::Exact(origins) => {
                let origin = origin?;
                origins.iter().find(|allowed| *allowed == origin).cloned()
            }
        }
    }

    /// Write `Access-Control-Allow-Origin` for a request that arrived with
    /// `origin`, leaving `headers` untouched when the origin is not allowed.
    ///
    /// `Vary: Origin` is left to the `CorsLayer`, which emits it for every
    /// response it touches.
    pub fn apply_allow_origin(&self, origin: Option<&HeaderValue>, headers: &mut HeaderMap) {
        if let Some(value) = self.allow_origin_value(origin) {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        }
    }
}

/// Pick the policy for an API instance.
///
/// `auth_enabled` mirrors `AppState::auth_service.is_some()`: it is the only
/// thing standing between a foreign origin and every mutating route, so it is
/// also the only input that unlocks [`CorsPolicy::AnyOrigin`].
pub fn policy_for(auth_enabled: bool, allowed_origins: &Arc<[HeaderValue]>) -> CorsPolicy {
    if auth_enabled {
        CorsPolicy::AnyOrigin
    } else {
        CorsPolicy::Exact(allowed_origins.clone())
    }
}

/// Read the allowlist used by [`CorsPolicy::Exact`] from `API_CORS_ORIGINS`,
/// falling back to [`DEFAULT_UNAUTHENTICATED_ORIGINS`] when the variable is
/// unset or blank.
///
/// Entries that are not a bare `scheme://host[:port]` are dropped with a
/// warning rather than failing startup; an explicitly configured list that
/// leaves no usable entry denies all cross-origin access.
pub fn allowed_origins_from_env() -> Arc<[HeaderValue]> {
    let configured = std::env::var(CORS_ORIGINS_ENV).ok();
    let configured = configured
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty());

    let Some(raw) = configured else {
        return parse_origins(DEFAULT_UNAUTHENTICATED_ORIGINS.iter().copied());
    };

    let origins = parse_origins(raw.split(','));
    if origins.is_empty() {
        warn!(
            env = CORS_ORIGINS_ENV,
            "No usable origin in {CORS_ORIGINS_ENV}; cross-origin browser access is denied while authentication is disabled"
        );
    }
    origins
}

/// Normalise and validate each entry, discarding the rejected ones.
fn parse_origins<'a>(entries: impl Iterator<Item = &'a str>) -> Arc<[HeaderValue]> {
    let mut origins: Vec<HeaderValue> = Vec::new();
    for entry in entries {
        if entry.trim().is_empty() {
            continue;
        }
        match normalize_origin(entry) {
            Ok(origin) => {
                if !origins.contains(&origin) {
                    origins.push(origin);
                }
            }
            Err(reason) => warn!(
                env = CORS_ORIGINS_ENV,
                entry = %entry.trim(),
                reason,
                "Ignoring malformed CORS origin"
            ),
        }
    }
    origins.into()
}

/// Turn one configured entry into the exact bytes a browser sends in
/// `Origin`: lowercase, no trailing slash, no path.
fn normalize_origin(entry: &str) -> Result<HeaderValue, &'static str> {
    let value = entry.trim().trim_end_matches('/').to_ascii_lowercase();
    if value == "*" {
        return Err("a wildcard cannot be combined with an explicit allowlist");
    }
    let Some((scheme, authority)) = value.split_once("://") else {
        return Err("expected scheme://host[:port]");
    };
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return Err("invalid scheme");
    }
    if authority.is_empty() || authority.contains(['/', '?', '#']) {
        return Err("expected scheme://host[:port] without a path");
    }
    if value.chars().any(char::is_whitespace) {
        return Err("origins cannot contain whitespace");
    }
    HeaderValue::from_str(&value).map_err(|_| "not a valid header value")
}

/// Request-side origin and host check installed while
/// [`CorsPolicy::Exact`] is in force.
///
/// `CorsLayer` alone is not a request-side boundary: it only decides which
/// `Access-Control-Allow-Origin` goes on the response, by which point the
/// inner service has already run. Requests that need no preflight — body-less
/// `POST`s such as `routes::job::cancel_job`, and the WebSocket upgrades in
/// `routes::logging` and `routes::downloads` — therefore reach their handler
/// whatever the origin. This guard rejects them before routing.
///
/// Two rules, both aimed at a browser that a foreign page is driving:
/// - an `Origin` that is neither in the allowlist nor equal to the request's
///   own `Host` (a same-site request) is refused;
/// - a `Host` that is neither loopback nor the configured bind address is
///   refused, which is what makes DNS rebinding fail — a name the attacker
///   controls that resolves to `127.0.0.1` carries no cross-site `Origin`,
///   but it does carry its own `Host`.
///
/// Requests with no `Origin` header (curl, the frontend's own server-side
/// calls) are not browser-driven and pass the first rule.
#[derive(Clone, Debug)]
pub struct OriginGuard {
    policy: CorsPolicy,
    /// `ApiServerConfig::bind_address`, accepted in `Host` alongside the
    /// loopback names.
    bind_address: Arc<str>,
}

impl OriginGuard {
    pub fn new(policy: CorsPolicy, bind_address: &str) -> Self {
        Self {
            policy,
            bind_address: Arc::from(bind_address.trim()),
        }
    }

    /// `None` when the request may proceed, otherwise why it was refused.
    pub fn reject_reason(&self, headers: &HeaderMap, uri: &Uri) -> Option<&'static str> {
        // HTTP/2 carries the authority in the request target and hyper leaves
        // it there rather than synthesising a `Host` header, so both places
        // have to be consulted. Neither is set by an HTTP/1.0 client.
        let host = headers
            .get(header::HOST)
            .and_then(|host| host.to_str().ok())
            .or_else(|| uri.authority().map(|authority| authority.as_str()));
        if let Some(host) = host
            && !self.host_is_local(host)
        {
            return Some("host is not local");
        }

        let origin = headers.get(header::ORIGIN)?;
        if self.policy.allow_origin_value(Some(origin)).is_some() {
            return None;
        }
        // Same-site requests carry an Origin too; comparing it with the
        // request's own authority keeps the Swagger UI at `/api/docs`
        // working.
        if let Some(host) = host
            && origin
                .to_str()
                .ok()
                .and_then(|origin| origin.split_once("://"))
                .is_some_and(|(_, authority)| authority.eq_ignore_ascii_case(host))
        {
            return None;
        }
        Some("origin is not allowed")
    }

    /// True for `localhost`, any loopback literal, or the configured bind
    /// address, with an optional port.
    fn host_is_local(&self, host: &str) -> bool {
        let host = strip_port(host);
        if host.eq_ignore_ascii_case("localhost") {
            return true;
        }
        if let Ok(address) = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            && address.is_loopback()
        {
            return true;
        }
        !self.bind_address.is_empty() && self.bind_address.eq_ignore_ascii_case(host)
    }
}

/// Split the host part off an authority, keeping a bracketed IPv6 literal
/// intact.
fn strip_port(authority: &str) -> &str {
    if let Some(end) = authority.rfind(']') {
        return &authority[..=end];
    }
    match authority.split_once(':') {
        Some((host, _)) => host,
        None => authority,
    }
}

/// Axum middleware wrapping [`OriginGuard::reject_reason`].
///
/// Installed inside the `CorsLayer` so preflights, which the layer answers
/// without calling the inner service, never reach it.
pub async fn origin_guard(
    State(guard): State<OriginGuard>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(reason) = guard.reject_reason(request.headers(), request.uri()) {
        warn!(
            reason,
            origin = ?request.headers().get(header::ORIGIN),
            host = ?request.headers().get(header::HOST),
            path = %request.uri().path(),
            "Rejected request while authentication is disabled"
        );
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "FORBIDDEN_ORIGIN",
            "Cross-origin requests are restricted while authentication is disabled",
        )
        .into_response();
    }
    next.run(request).await
}

/// Log the resolved policy once, at router construction.
pub fn log_policy(policy: &CorsPolicy) {
    match policy {
        CorsPolicy::AnyOrigin => {
            info!("CORS: any origin (bearer authentication is enforced on protected routes)")
        }
        CorsPolicy::Exact(origins) => {
            let origins = origins
                .iter()
                .filter_map(|origin| origin.to_str().ok())
                .collect::<Vec<_>>()
                .join(", ");
            info!(
                allowed_origins = %origins,
                "CORS: restricted to an explicit allowlist because authentication is disabled; override with {CORS_ORIGINS_ENV}"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(value: &str) -> HeaderValue {
        HeaderValue::from_str(value).expect("test origin should be a valid header value")
    }

    #[test]
    fn entries_are_normalized_and_malformed_ones_rejected() {
        let origins = parse_origins(
            [
                " HTTP://LocalHost:15275/ ",
                "http://localhost:15275",
                "",
                "tauri://localhost",
            ]
            .into_iter(),
        );
        assert_eq!(
            origins.as_ref(),
            [
                origin("http://localhost:15275"),
                origin("tauri://localhost")
            ]
        );
        for entry in [
            "*",
            "localhost:15275",
            "http://localhost:15275/app",
            "http://local host",
            "://localhost",
        ] {
            assert!(
                normalize_origin(entry).is_err(),
                "{entry} should be rejected"
            );
        }
    }
}
