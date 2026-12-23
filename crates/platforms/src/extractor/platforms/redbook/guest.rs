//! Per-route anonymous Web guest session for Xiaohongshu `web/v1` endpoints.
//!
//! `POST /api/sns/web/v1/login/activate` requires a conventional desktop browser
//! `User-Agent`, a 52-hex `a1` cookie matching the `X-s` signature, and
//! `webId = MD5(a1)` in `Cookie`; omitting `webId` allocates a shared fallback
//! guest ID that `web/v1/room/current_room_info` rejects with `code: -100`.

use std::fmt::Write as _;
use std::sync::{Arc, LazyLock};

use md5::{Digest, Md5};
use parking_lot::Mutex;
use reqwest::Client;
use reqwest::header::{
    ACCEPT, CONTENT_TYPE, COOKIE, HeaderMap, HeaderValue, ORIGIN, REFERER, USER_AGENT,
};
use rustc_hash::FxHashMap;
use serde::Deserialize;
use tokio::sync::Mutex as AsyncMutex;

use super::rate_limit::{RedBookEndpoint, RedBookRateLimiter};
use super::signing;
use crate::extractor::default::DEFAULT_UA;
use crate::extractor::error::ExtractorError;
use crate::proxy::ProxyTarget;

pub(super) const WEB_ACTIVATE_URL: &str =
    "https://edith.xiaohongshu.com/api/sns/web/v1/login/activate";
pub(super) const WEB_ORIGIN: &str = "https://www.xiaohongshu.com";
pub(super) const WEB_REFERER: &str = "https://www.xiaohongshu.com/";
const MAX_ROUTE_GUEST_SLOTS: usize = 64;
const RISK_CONTROL_CODE: i64 = 300_012;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WebGuestCredentials {
    pub(super) a1: String,
    pub(super) web_session: String,
    pub(super) user_id: Option<String>,
}

#[derive(Default)]
struct RouteGuestSlot {
    cached: Mutex<Option<WebGuestCredentials>>,
    fetch_lock: AsyncMutex<()>,
}

/// Process-wide cache of Xiaohongshu Web guest sessions, isolated per
/// [`ProxyTarget`] with single-flight activation per route.
#[derive(Default)]
pub(super) struct WebGuestPool {
    routes: Mutex<FxHashMap<ProxyTarget, Arc<RouteGuestSlot>>>,
}

static GLOBAL_WEB_GUEST_POOL: LazyLock<Arc<WebGuestPool>> =
    LazyLock::new(|| Arc::new(WebGuestPool::default()));

pub(super) fn global_web_guest_pool() -> Arc<WebGuestPool> {
    Arc::clone(&GLOBAL_WEB_GUEST_POOL)
}

#[derive(Deserialize)]
struct ActivateResponse {
    #[serde(default)]
    success: bool,
    code: Option<i64>,
    data: Option<ActivateData>,
}

#[derive(Deserialize)]
struct ActivateData {
    session: Option<String>,
    user_id: Option<String>,
}

impl WebGuestPool {
    fn slot(&self, proxy: &ProxyTarget) -> Arc<RouteGuestSlot> {
        let mut routes = self.routes.lock();
        if let Some(slot) = routes.get(proxy) {
            return Arc::clone(slot);
        }
        if routes.len() >= MAX_ROUTE_GUEST_SLOTS
            && let Some(evict) = routes.keys().next().cloned()
        {
            routes.remove(&evict);
        }
        let slot = Arc::new(RouteGuestSlot::default());
        routes.insert(proxy.clone(), Arc::clone(&slot));
        slot
    }

    pub(super) async fn credentials(
        &self,
        client: &Client,
        proxy: &ProxyTarget,
        rate_limiter: &RedBookRateLimiter,
        activate_url: &str,
    ) -> Result<WebGuestCredentials, ExtractorError> {
        let slot = self.slot(proxy);
        if let Some(creds) = slot.cached.lock().clone() {
            return Ok(creds);
        }

        let _guard = slot.fetch_lock.lock().await;
        if let Some(creds) = slot.cached.lock().clone() {
            return Ok(creds);
        }

        let creds = activate_web_guest(client, proxy, rate_limiter, activate_url).await?;
        *slot.cached.lock() = Some(creds.clone());
        Ok(creds)
    }

    /// Forgets `rejected_session` if it is still the cached session on `proxy`,
    /// so concurrent callers that observed the same rejection refresh only once.
    pub(super) fn invalidate(&self, proxy: &ProxyTarget, rejected_session: &str) {
        let slot = {
            let routes = self.routes.lock();
            routes.get(proxy).cloned()
        };
        if let Some(slot) = slot {
            let mut cached = slot.cached.lock();
            if cached
                .as_ref()
                .is_some_and(|creds| creds.web_session == rejected_session)
            {
                *cached = None;
            }
        }
    }
}

pub(super) fn generate_a1() -> String {
    let ts_ms = jiff::Timestamp::now().as_millisecond().max(0) as u64;
    let mut a1 = String::with_capacity(52);
    let _ = write!(&mut a1, "{ts_ms:011x}");
    a1.truncate(11);
    while a1.len() < 52 {
        let byte: u8 = rand::random();
        let _ = write!(&mut a1, "{byte:02x}");
    }
    a1.truncate(52);
    a1
}

pub(super) fn generate_web_id(a1: &str) -> String {
    let digest = Md5::digest(a1.as_bytes());
    let mut hex = String::with_capacity(32);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn build_activate_request(
    client: &Client,
    activate_url: &str,
) -> Result<(String, reqwest::RequestBuilder), ExtractorError> {
    let url =
        reqwest::Url::parse(activate_url).map_err(|e| ExtractorError::InvalidUrl(e.to_string()))?;
    let a1 = generate_a1();
    let web_id = generate_web_id(&a1);
    let body = "{}";
    let content = format!("{}{body}", &url[url::Position::BeforePath..]);
    let signature = signing::sign(&content, &a1);

    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_UA));
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json;charset=UTF-8"),
    );
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/json, text/plain, */*"),
    );
    headers.insert(ORIGIN, HeaderValue::from_static(WEB_ORIGIN));
    headers.insert(REFERER, HeaderValue::from_static(WEB_REFERER));
    let mut cookie = HeaderValue::from_str(&format!("a1={a1}; webId={web_id}"))
        .map_err(|e| ExtractorError::ValidationError(format!("Invalid guest cookie: {e}")))?;
    cookie.set_sensitive(true);
    headers.insert(COOKIE, cookie);
    let sig_header = HeaderValue::from_str(&signature)
        .map_err(|e| ExtractorError::ValidationError(format!("Invalid X-s header: {e}")))?;
    headers.insert("X-s", sig_header);

    Ok((a1, client.post(url).headers(headers).body(body)))
}

fn parse_activate_response(
    parsed: ActivateResponse,
    a1: String,
) -> Result<WebGuestCredentials, ExtractorError> {
    let (session, user_id) = match parsed.data {
        Some(data) => (
            data.session.filter(|s| !s.is_empty()),
            data.user_id.filter(|u| !u.is_empty()),
        ),
        None => (None, None),
    };
    if !parsed.success || parsed.code != Some(0) {
        return Err(ExtractorError::ValidationError(format!(
            "RedBook Web guest activation failed (code: {:?})",
            parsed.code
        )));
    }
    let Some(web_session) = session else {
        return Err(ExtractorError::ValidationError(
            "RedBook Web guest activation returned no session".to_owned(),
        ));
    };
    Ok(WebGuestCredentials {
        a1,
        web_session,
        user_id,
    })
}

pub(super) async fn activate_web_guest_direct(
    client: &Client,
    activate_url: &str,
    timeout: std::time::Duration,
) -> Result<WebGuestCredentials, ExtractorError> {
    let (a1, request) = build_activate_request(client, activate_url)?;
    let response = request.timeout(timeout).send().await?;
    let response = ExtractorError::check_response(response)?;
    let parsed: ActivateResponse = response.json().await?;
    if parsed.code == Some(RISK_CONTROL_CODE) {
        return Err(ExtractorError::RateLimited {
            code: Some(RISK_CONTROL_CODE.to_string()),
            retry_after: None,
        });
    }
    parse_activate_response(parsed, a1)
}

async fn activate_web_guest(
    client: &Client,
    proxy: &ProxyTarget,
    rate_limiter: &RedBookRateLimiter,
    activate_url: &str,
) -> Result<WebGuestCredentials, ExtractorError> {
    rate_limiter
        .acquire(proxy, RedBookEndpoint::WebGuestActivate)
        .await?;

    let (a1, request) = build_activate_request(client, activate_url)?;
    let response = request.send().await?;
    rate_limiter.check_http_throttle(proxy, RedBookEndpoint::WebGuestActivate, &response)?;
    let response = ExtractorError::check_response(response)?;
    let parsed: ActivateResponse = response.json().await?;
    if parsed.code == Some(RISK_CONTROL_CODE) {
        return Err(rate_limiter.record_throttle(
            proxy,
            RedBookEndpoint::WebGuestActivate,
            RISK_CONTROL_CODE.to_string(),
            None,
        ));
    }
    let creds = parse_activate_response(parsed, a1)?;

    rate_limiter.record_success(proxy, RedBookEndpoint::WebGuestActivate);
    Ok(creds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extractor::default::default_client;
    use crate::extractor::test_support::{Reply, serve_in_order};

    #[tokio::test]
    async fn activates_with_browser_ua_matching_a1_and_web_id_and_caches_per_route() {
        let (base, received) = serve_in_order(vec![
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"session":"030037guest1"}}"#,
            ),
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"session":"030037guest2"}}"#,
            ),
        ])
        .await;
        let activate_url = format!("{base}api/sns/web/v1/login/activate");
        let pool = WebGuestPool::default();
        let limiter = RedBookRateLimiter::new_deterministic();
        let client = default_client();

        let first = pool
            .credentials(&client, &ProxyTarget::Direct, &limiter, &activate_url)
            .await
            .unwrap();
        assert_eq!(first.web_session, "030037guest1");
        assert_eq!(first.a1.len(), 52);

        // Second call on same route reuses cached session.
        let cached = pool
            .credentials(&client, &ProxyTarget::Direct, &limiter, &activate_url)
            .await
            .unwrap();
        assert_eq!(cached, first);
        assert_eq!(received.lock().unwrap().len(), 1);

        // Verify browser UA, a1 + webId=MD5(a1) cookie, and matching X-s.
        let raw_req = received.lock().unwrap()[0].clone();
        assert!(
            raw_req.contains(&format!("user-agent: {DEFAULT_UA}\r\n")),
            "{raw_req}"
        );
        let expected_web_id = generate_web_id(&first.a1);
        assert!(
            raw_req.contains(&format!(
                "cookie: a1={}; webId={expected_web_id}\r\n",
                first.a1
            )),
            "{raw_req}"
        );
        let xs_line = raw_req
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("x-s:"))
            .expect("x-s header");
        let xs = xs_line.split_once(':').unwrap().1.trim();
        let (len, _, signed_a1) = signing::tests::decode_request_fields(xs);
        assert_eq!(len as usize, "/api/sns/web/v1/login/activate{}".len());
        assert_eq!(signed_a1, first.a1);

        // Another ProxyTarget gets its own isolated activation.
        let second = pool
            .credentials(&client, &ProxyTarget::System, &limiter, &activate_url)
            .await
            .unwrap();
        assert_eq!(second.web_session, "030037guest2");
        assert_eq!(received.lock().unwrap().len(), 2);

        // Invalidating stale session only clears matching route/value.
        pool.invalidate(&ProxyTarget::Direct, "wrong-session");
        assert_eq!(
            pool.credentials(&client, &ProxyTarget::Direct, &limiter, &activate_url)
                .await
                .unwrap()
                .web_session,
            "030037guest1"
        );
        pool.invalidate(&ProxyTarget::Direct, "030037guest1");
        // System route stays intact.
        assert_eq!(
            pool.credentials(&client, &ProxyTarget::System, &limiter, &activate_url)
                .await
                .unwrap()
                .web_session,
            "030037guest2"
        );
    }

    #[tokio::test]
    async fn activation_code_300012_records_cooldown_and_fails_fast() {
        let (base, received) = serve_in_order(vec![Reply::json(
            "200 OK",
            r#"{"code":300012,"success":false,"msg":"risk"}"#,
        )])
        .await;
        let activate_url = format!("{base}api/sns/web/v1/login/activate");
        let pool = WebGuestPool::default();
        let limiter = RedBookRateLimiter::new_unpaced();
        let client = default_client();

        let err = pool
            .credentials(&client, &ProxyTarget::Direct, &limiter, &activate_url)
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            ExtractorError::RateLimited {
                code: Some(ref code),
                retry_after: Some(_),
            } if code == "300012"
        ));

        // Follow-up call fails fast from the recorded cooldown without another HTTP request.
        let cached_err = pool
            .credentials(&client, &ProxyTarget::Direct, &limiter, &activate_url)
            .await
            .unwrap_err();
        assert!(matches!(
            cached_err,
            ExtractorError::RateLimited {
                code: Some(ref code),
                retry_after: Some(_),
            } if code == "cooldown"
        ));
        assert_eq!(received.lock().unwrap().len(), 1);
    }
}
