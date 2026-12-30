//! RedBook (Xiaohongshu / 小红书) live danmu & gift provider.
//!
//! Connects to the PC Web RWP (Red WebSocket Protocol) gateway
//! (`wss://apppush-rws.xiaohongshu.com/rwp`) using an anonymous Web guest
//! session:
//!
//! 1. `POST /api/sns/web/v1/login/activate` -> guest `web_session` + `user_id`
//! 2. `GET /api/sns/web/v1/celestial/lt` (requires `c_device_id`, `X-s`, `X-t`) -> `a_lt`
//! 3. WSS upgrade (JSON text frames): `LOGIN` (`t=2, s=0`, inline `bizInfos`) ->
//!    `JOIN_ROOM` (`t=2, s=8`, `roomType="LIVE"`) -> `SYNC` (`t=4`) pushes
//! 4. Transport `PING` (`{"v":1,"t":0}`) every 25s; server echoes `PONG`, which
//!    also triggers the business `liveHeartBeat` (`t=3`) frame once joined.
//!
//! Gifts arrive on both `gift_dock_and_effect` (real-time per hit, may arrive
//! out of order, and is the only event for first-time fans badges) and
//! `gift_comment` (combo settlement). Both are fused through a monotonic
//! high-water mark per `comb_key` in [`DanmuHistory`] so combos are neither
//! double-counted nor lost on out-of-order frames, missed ticks or reconnects.
//! `gift_settle` is deprecated and ignored.

use std::collections::VecDeque;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use parking_lot::Mutex;
use reqwest::header::{ACCEPT, COOKIE, HeaderMap, HeaderValue, ORIGIN, REFERER, USER_AGENT};
use reqwest::{Client, StatusCode};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::http::HeaderMap as WsHeaderMap;
use tokio_tungstenite::tungstenite::protocol::Message;
use tracing::debug;
use uuid::Uuid;

use crate::danmaku::websocket::{
    ConnectionInputs, DanmuProtocol, DanmuProtocolFactory, DanmuProtocolOutput,
    ws_headers_origin_ua,
};
use crate::danmaku::{
    Coin, DanmakuError, DanmuControlEvent, DanmuHistory, DanmuItem, DanmuMessage, GiftValue, Result,
};
use crate::extractor::default::DEFAULT_UA;
use crate::proxy::ProxyTarget;

use super::URL_REGEX;
use super::guest::{self, WEB_ACTIVATE_URL, WEB_ORIGIN, WEB_REFERER};
use super::metadata::{
    canonical_short_link_key, parse_normalized_url, parse_room_from_url, valid_room_id,
};
use super::rate_limit::{
    RedBookEndpoint, RedBookRateLimiter, global_rate_limiter, global_short_link_cache,
};
use super::signing;

const RWP_WS_URL: &str = "wss://apppush-rws.xiaohongshu.com/rwp";
const EDITH_HOST: &str = "edith.xiaohongshu.com";
const CELESTIAL_LT_URL: &str = "https://edith.xiaohongshu.com/api/sns/web/v1/celestial/lt";
const HEARTBEAT_INTERVAL_SECS: u64 = 25;
const AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
// Must exceed `HEARTBEAT_INTERVAL_SECS` (25s) so a throttle ACK actually skips
// at least two business heartbeats before probing again.
const THROTTLE_COOLDOWN_BASE: Duration = Duration::from_secs(60);
const THROTTLE_COOLDOWN_MAX: Duration = Duration::from_secs(300);
const DEFAULT_LT_EXPIRED_SECS: u64 = 10_080;
const MIN_LT_REFRESH_SECS: u64 = 60;
const MAX_LT_REFRESH_SECS: u64 = 12 * 3600;
const MAX_POOL_ROUTES: usize = 64;
const MAX_IDLE_GUESTS_PER_ROUTE: usize = 32;
const SERVER_MID_CAPACITY: usize = 2048;

// RWP packet types (`t`).
const PKT_PING: i64 = 0;
const PKT_SIGNAL: i64 = 2;
const PKT_DATA: i64 = 3;
const PKT_SYNC: i64 = 4;

// RWP signal types (`b.d.s`).
const SIG_LOGIN: i64 = 0;
const SIG_KICK_OUT: i64 = 2;
const SIG_JOIN_ROOM: i64 = 8;
const SIG_KICK_OUT_ROOM: i64 = 10;
const SIG_DISMISS_ROOM: i64 = 11;

// RWP ack modes (`b.d.a`).
const ACK_NONE: i64 = 0;
const ACK_IMMEDIATELY: i64 = 1;

// Room push command types inside decoded `SYNC` envelopes.
const ROOM_PUSH_COMMAND: i64 = 1;
const ROOM_PUSH_MESSAGE: i64 = 2;
const ROOM_PUSH_C2C: i64 = 3;

// RWP server ACK error codes.
const ERR_ROOM_CLOSED: i64 = 9001;
const ERR_NOT_IN_ROOM: i64 = 9002;
const ERR_SOCKET_LIMIT: i64 = 2_000_007;
const ERR_CLOSE_KICK_OUT: i64 = 2_000_008;
const ERR_CLOSE_UN_AUTH: i64 = 2_000_009;
const ERR_THROTTLE_GLOBAL: i64 = 2_000_022;
const ERR_THROTTLE_BIZ: i64 = 2_000_023;
const ERR_LOGIN_EXPIRED: i64 = 3_100_000;
const ERR_NO_AUTH: i64 = 3_100_001;
const ERR_TICK_OUT: i64 = 3_100_002;

const PING_FRAME: &str = r#"{"v":1,"t":0}"#;

/// Guest RWP session credentials. Holds `a1`, `web_session`, and `a_lt`, so it
/// deliberately does not implement `Debug`.
struct RwpGuest {
    a1: String,
    web_session: String,
    user_id: String,
    device_id: String,
    a_lt: Option<String>,
    refresh_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuestDisposition {
    /// Return to the route's idle pool with its cached `a_lt` intact.
    Keep,
    /// Return to the route's idle pool with `a_lt` cleared so the next use
    /// refreshes via `celestial/lt` without re-activating a guest.
    RefreshToken,
    /// Drop the guest completely (socket limit, kick-out, or rejected session).
    Discard,
}

/// Per-route pool of idle RWP guest sessions.
///
/// Active connections check out a guest exclusively (never sharing one `uid`
/// concurrently across rooms, which avoids gateway socket-limit `2000007` and
/// kick-out errors) and return unpoisoned guests on disconnect so reconnects
/// reuse `web_session`/`a_lt` instead of burning `login/activate`.
#[derive(Default)]
struct RwpGuestPool {
    idle: Mutex<FxHashMap<ProxyTarget, VecDeque<RwpGuest>>>,
}

impl RwpGuestPool {
    fn checkout(&self, proxy: &ProxyTarget) -> Option<RwpGuest> {
        let mut idle = self.idle.lock();
        let guest = idle.get_mut(proxy)?.pop_back();
        if idle.get(proxy).is_some_and(VecDeque::is_empty) {
            idle.remove(proxy);
        }
        guest
    }

    fn checkin(&self, proxy: ProxyTarget, guest: RwpGuest) {
        let mut idle = self.idle.lock();
        if !idle.contains_key(&proxy)
            && idle.len() >= MAX_POOL_ROUTES
            && let Some(evict) = idle.keys().next().cloned()
        {
            idle.remove(&evict);
        }
        let queue = idle.entry(proxy).or_default();
        if queue.len() >= MAX_IDLE_GUESTS_PER_ROUTE {
            queue.pop_front();
        }
        queue.push_back(guest);
    }
    #[cfg(test)]
    fn idle_count(&self, proxy: &ProxyTarget) -> usize {
        self.idle.lock().get(proxy).map_or(0, VecDeque::len)
    }
}

static GLOBAL_RWP_GUEST_POOL: LazyLock<Arc<RwpGuestPool>> =
    LazyLock::new(|| Arc::new(RwpGuestPool::default()));

fn global_rwp_guest_pool() -> Arc<RwpGuestPool> {
    Arc::clone(&GLOBAL_RWP_GUEST_POOL)
}

enum CelestialLtFailure {
    RateLimited(DanmakuError),
    AuthRejected(DanmakuError),
    Transient(DanmakuError),
}

impl CelestialLtFailure {
    fn into_error(self) -> DanmakuError {
        match self {
            Self::RateLimited(err) | Self::AuthRejected(err) | Self::Transient(err) => err,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
enum RwpPhase {
    #[default]
    Disconnected,
    AwaitingLogin {
        mid: String,
    },
    AwaitingJoin {
        mid: String,
    },
    Joined,
}

/// Bounded FIFO set of recently seen RWP server frame IDs (`m`).
struct BoundedStringSet {
    order: VecDeque<String>,
    members: FxHashSet<String>,
    capacity: usize,
}

impl BoundedStringSet {
    fn new(capacity: usize) -> Self {
        Self {
            order: VecDeque::new(),
            members: FxHashSet::default(),
            capacity,
        }
    }

    fn insert(&mut self, value: &str) -> bool {
        if self.capacity == 0 || value.is_empty() {
            return true;
        }
        if self.members.contains(value) {
            return false;
        }
        let owned = value.to_owned();
        self.members.insert(owned.clone());
        self.order.push_back(owned);
        while self.order.len() > self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.members.remove(&oldest);
            }
        }
        true
    }
}

#[derive(Deserialize)]
struct CelestialLtResponse {
    #[serde(default)]
    success: bool,
    code: Option<i64>,
    data: Option<CelestialLtData>,
}

#[derive(Deserialize)]
struct CelestialLtData {
    #[serde(alias = "aLt")]
    a_lt: Option<String>,
    #[serde(alias = "expiredTime")]
    expired_time: Option<u64>,
}

/// RedBook chat.
pub(crate) struct RedBookDanmu;

/// Task-owned RedBook RWP WebSocket protocol state.
pub(crate) struct RedBookDanmuProtocol {
    client: Client,
    proxy: ProxyTarget,
    history: DanmuHistory,
    guest_pool: Arc<RwpGuestPool>,
    rate_limiter: Option<Arc<RedBookRateLimiter>>,
    guest: Option<RwpGuest>,
    guest_disposition: GuestDisposition,
    guest_used_cached_token: bool,
    phase: RwpPhase,
    handshake_started_at: Option<Instant>,
    seen_server_mids: BoundedStringSet,
    /// `(cooldown_until, probe_sent)`: skips business heartbeats until
    /// `cooldown_until`, then sends one probe heartbeat before clearing
    /// `consecutive_throttles` on the following unthrottled tick.
    heartbeat_cooldown: Option<(Instant, bool)>,
    consecutive_throttles: u32,
    #[cfg(test)]
    activate_url_override: Option<String>,
    #[cfg(test)]
    celestial_lt_url_override: Option<String>,
}

impl Drop for RedBookDanmuProtocol {
    fn drop(&mut self) {
        self.release_guest();
    }
}

impl RedBookDanmuProtocol {
    fn new(connection: ConnectionInputs) -> Self {
        let proxy = connection
            .proxy
            .as_ref()
            .map_or(ProxyTarget::Direct, |p| p.target_for_host(EDITH_HOST));
        Self {
            client: connection.client,
            proxy,
            history: connection.history,
            guest_pool: global_rwp_guest_pool(),
            rate_limiter: None,
            guest: None,
            guest_disposition: GuestDisposition::Keep,
            guest_used_cached_token: false,
            phase: RwpPhase::Disconnected,
            handshake_started_at: None,
            seen_server_mids: BoundedStringSet::new(SERVER_MID_CAPACITY),
            heartbeat_cooldown: None,
            consecutive_throttles: 0,
            #[cfg(test)]
            activate_url_override: None,
            #[cfg(test)]
            celestial_lt_url_override: None,
        }
    }

    fn rate_limiter(&self) -> &RedBookRateLimiter {
        self.rate_limiter
            .as_deref()
            .unwrap_or_else(|| global_rate_limiter())
    }

    fn release_guest(&mut self) {
        let Some(mut guest) = self.guest.take() else {
            return;
        };
        match self.guest_disposition {
            GuestDisposition::Keep => {
                self.guest_pool.checkin(self.proxy.clone(), guest);
            }
            GuestDisposition::RefreshToken => {
                guest.a_lt = None;
                self.guest_pool.checkin(self.proxy.clone(), guest);
            }
            GuestDisposition::Discard => {}
        }
        self.guest_disposition = GuestDisposition::Keep;
        self.guest_used_cached_token = false;
    }

    fn gen_mid() -> String {
        Uuid::new_v4().simple().to_string()
    }

    fn chrome_version() -> &'static str {
        DEFAULT_UA
            .split("Chrome/")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or("142.0.0.0")
    }

    fn is_throttle_code(code: i64) -> bool {
        matches!(code, ERR_THROTTLE_GLOBAL | ERR_THROTTLE_BIZ)
    }

    fn is_discard_code(code: i64) -> bool {
        matches!(code, ERR_SOCKET_LIMIT | ERR_CLOSE_KICK_OUT | ERR_TICK_OUT)
    }

    fn is_reauth_code(code: i64) -> bool {
        matches!(
            code,
            ERR_SOCKET_LIMIT
                | ERR_CLOSE_KICK_OUT
                | ERR_CLOSE_UN_AUTH
                | ERR_LOGIN_EXPIRED
                | ERR_NO_AUTH
                | ERR_TICK_OUT
        )
    }

    fn mark_auth_failure(&mut self, code: i64) {
        if Self::is_discard_code(code) {
            self.guest_disposition = GuestDisposition::Discard;
        } else if self.phase == RwpPhase::Joined || self.guest_used_cached_token {
            self.guest_disposition = GuestDisposition::RefreshToken;
        } else {
            self.guest_disposition = GuestDisposition::Discard;
        }
    }

    fn record_biz_throttle(&mut self) -> Duration {
        let shift = self.consecutive_throttles.min(3);
        self.consecutive_throttles = self.consecutive_throttles.saturating_add(1);
        let delay = THROTTLE_COOLDOWN_BASE
            .saturating_mul(1u32 << shift)
            .min(THROTTLE_COOLDOWN_MAX);
        self.heartbeat_cooldown = Some((Instant::now() + delay, false));
        delay
    }

    async fn acquire_rwp_guest(&self) -> Result<(RwpGuest, bool)> {
        #[cfg(test)]
        let activate_url = self
            .activate_url_override
            .as_deref()
            .unwrap_or(WEB_ACTIVATE_URL);
        #[cfg(not(test))]
        let activate_url = WEB_ACTIVATE_URL;

        #[cfg(test)]
        let lt_url = self
            .celestial_lt_url_override
            .as_deref()
            .unwrap_or(CELESTIAL_LT_URL);
        #[cfg(not(test))]
        let lt_url = CELESTIAL_LT_URL;

        if let Some(mut leased) = self.guest_pool.checkout(&self.proxy) {
            if leased.a_lt.is_some() && Instant::now() < leased.refresh_at {
                return Ok((leased, true));
            }
            match self
                .fetch_celestial_lt(lt_url, &leased.a1, &leased.web_session, &leased.device_id)
                .await
            {
                Ok((a_lt, refresh_at)) => {
                    leased.a_lt = Some(a_lt);
                    leased.refresh_at = refresh_at;
                    return Ok((leased, false));
                }
                Err(CelestialLtFailure::AuthRejected(_)) => {
                    // Guest `web_session` expired; discard and activate a fresh guest below.
                }
                Err(
                    err @ (CelestialLtFailure::RateLimited(_) | CelestialLtFailure::Transient(_)),
                ) => {
                    leased.a_lt = None;
                    self.guest_pool.checkin(self.proxy.clone(), leased);
                    return Err(err.into_error());
                }
            }
        }

        let creds = guest::activate_web_guest(
            &self.client,
            &self.proxy,
            self.rate_limiter(),
            activate_url,
            Some(AUTH_TIMEOUT),
        )
        .await
        .map_err(|e| DanmakuError::connection(format!("RedBook guest activate: {e}")))?;
        let user_id = creds.user_id.filter(|u| !u.is_empty()).ok_or_else(|| {
            DanmakuError::connection("RedBook Web guest activation returned no user_id")
        })?;
        let device_id = Uuid::new_v4().to_string();
        match self
            .fetch_celestial_lt(lt_url, &creds.a1, &creds.web_session, &device_id)
            .await
        {
            Ok((a_lt, refresh_at)) => Ok((
                RwpGuest {
                    a1: creds.a1,
                    web_session: creds.web_session,
                    user_id,
                    device_id,
                    a_lt: Some(a_lt),
                    refresh_at,
                },
                false,
            )),
            Err(err @ (CelestialLtFailure::RateLimited(_) | CelestialLtFailure::Transient(_))) => {
                // Keep the newly activated guest so retries only call `celestial/lt`.
                self.guest_pool.checkin(
                    self.proxy.clone(),
                    RwpGuest {
                        a1: creds.a1,
                        web_session: creds.web_session,
                        user_id,
                        device_id,
                        a_lt: None,
                        refresh_at: Instant::now(),
                    },
                );
                Err(err.into_error())
            }
            Err(err @ CelestialLtFailure::AuthRejected(_)) => Err(err.into_error()),
        }
    }

    async fn fetch_celestial_lt(
        &self,
        lt_url: &str,
        a1: &str,
        web_session: &str,
        device_id: &str,
    ) -> std::result::Result<(String, Instant), CelestialLtFailure> {
        let rate_limiter = self.rate_limiter();
        rate_limiter
            .acquire(&self.proxy, RedBookEndpoint::WebCelestialLt)
            .await
            .map_err(|e| {
                CelestialLtFailure::RateLimited(DanmakuError::connection(format!(
                    "RedBook celestial/lt: {e}"
                )))
            })?;

        let url = reqwest::Url::parse(lt_url).map_err(|e| {
            CelestialLtFailure::Transient(DanmakuError::connection(format!(
                "invalid celestial/lt URL: {e}"
            )))
        })?;
        let path = &url[url::Position::BeforePath..];
        let (xs, xt) = signing::sign_with_timestamp(path, a1);

        let mut headers = HeaderMap::with_capacity(8);
        headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_UA));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/plain, */*"),
        );
        headers.insert(ORIGIN, HeaderValue::from_static(WEB_ORIGIN));
        headers.insert(REFERER, HeaderValue::from_static(WEB_REFERER));
        let mut cookie =
            HeaderValue::from_str(&format!("web_session={web_session}")).map_err(|e| {
                CelestialLtFailure::AuthRejected(DanmakuError::connection(format!(
                    "invalid guest cookie: {e}"
                )))
            })?;
        cookie.set_sensitive(true);
        headers.insert(COOKIE, cookie);
        // Omitting `c_device_id` makes the gateway reject with HTTP 503.
        headers.insert(
            "c_device_id",
            HeaderValue::from_str(device_id).map_err(|e| {
                CelestialLtFailure::Transient(DanmakuError::connection(format!(
                    "invalid device_id header: {e}"
                )))
            })?,
        );
        headers.insert(
            "X-s",
            HeaderValue::from_str(&xs).map_err(|e| {
                CelestialLtFailure::Transient(DanmakuError::connection(format!(
                    "invalid X-s header: {e}"
                )))
            })?,
        );
        headers.insert(
            "X-t",
            HeaderValue::from_str(&xt.to_string()).map_err(|e| {
                CelestialLtFailure::Transient(DanmakuError::connection(format!(
                    "invalid X-t header: {e}"
                )))
            })?,
        );

        let response = self
            .client
            .get(url)
            .timeout(AUTH_TIMEOUT)
            .headers(headers)
            .send()
            .await
            .map_err(|e| {
                CelestialLtFailure::Transient(DanmakuError::connection(format!(
                    "RedBook celestial/lt request: {e}"
                )))
            })?;
        rate_limiter
            .check_http_throttle(&self.proxy, RedBookEndpoint::WebCelestialLt, &response)
            .map_err(|e| {
                CelestialLtFailure::RateLimited(DanmakuError::connection(format!(
                    "RedBook celestial/lt: {e}"
                )))
            })?;
        let status = response.status();
        if !status.is_success() {
            let err = DanmakuError::connection(format!("RedBook celestial/lt HTTP {status}"));
            return Err(
                if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                    CelestialLtFailure::AuthRejected(err)
                } else {
                    CelestialLtFailure::Transient(err)
                },
            );
        }
        let parsed: CelestialLtResponse = response.json().await.map_err(|e| {
            CelestialLtFailure::Transient(DanmakuError::protocol(format!(
                "RedBook celestial/lt JSON: {e}"
            )))
        })?;
        if parsed.code == Some(guest::RISK_CONTROL_CODE) {
            let err = rate_limiter.record_throttle(
                &self.proxy,
                RedBookEndpoint::WebCelestialLt,
                guest::RISK_CONTROL_CODE.to_string(),
                None,
            );
            return Err(CelestialLtFailure::RateLimited(DanmakuError::connection(
                format!("RedBook celestial/lt: {err}"),
            )));
        }
        if !parsed.success {
            return Err(CelestialLtFailure::AuthRejected(DanmakuError::connection(
                format!("RedBook celestial/lt failed (code: {:?})", parsed.code),
            )));
        }
        let (a_lt, expired_time) = match parsed.data {
            Some(data) => (
                data.a_lt.filter(|token| !token.is_empty()),
                data.expired_time,
            ),
            None => (None, None),
        };
        let Some(a_lt) = a_lt else {
            return Err(CelestialLtFailure::AuthRejected(DanmakuError::connection(
                "RedBook celestial/lt returned no token",
            )));
        };
        rate_limiter.record_success(&self.proxy, RedBookEndpoint::WebCelestialLt);
        let ttl_secs = expired_time
            .filter(|&secs| secs > 0)
            .unwrap_or(DEFAULT_LT_EXPIRED_SECS);
        let refresh_after =
            Duration::from_secs((ttl_secs / 2).clamp(MIN_LT_REFRESH_SECS, MAX_LT_REFRESH_SECS));
        Ok((a_lt, Instant::now() + refresh_after))
    }

    fn build_login_frame(guest: &RwpGuest, mid: &str) -> Result<Message> {
        let a_lt = guest
            .a_lt
            .as_deref()
            .ok_or_else(|| DanmakuError::protocol("RedBook RWP token missing"))?;
        let fingerprint = jiff::Timestamp::now().as_millisecond().max(0).to_string();
        let packet = json!({
            "v": 1,
            "t": PKT_SIGNAL,
            "m": mid,
            "b": {
                "d": {
                    "a": ACK_IMMEDIATELY,
                    "s": SIG_LOGIN,
                    "b": {
                        "appId": "xhs-pc",
                        "authInfo": {
                            "authType": "generic",
                            "sid": a_lt,
                            "uid": guest.user_id,
                            "domain": "red",
                        },
                        "deviceInfo": {
                            "deviceId": guest.device_id,
                            "fingerprint": fingerprint,
                            "platform": "browser",
                            "os": "web",
                            "osVersion": "10.15",
                            "deviceName": "Chrome",
                            "appVersion": Self::chrome_version(),
                            "userAgent": DEFAULT_UA,
                        },
                        "serviceTag": "",
                        "bizInfos": [{"bizName": "room", "serializeType": "json"}],
                        "roomInfo": [],
                        "roomInfos": [],
                        "tagInfo": [],
                        "extInfo": {},
                        "state": 1,
                    }
                }
            }
        });
        serde_json::to_string(&packet)
            .map(|text| Message::Text(text.into()))
            .map_err(|e| DanmakuError::protocol(format!("encode RWP LOGIN: {e}")))
    }

    fn build_join_room_frame(room_id: &str, mid: &str) -> Result<Message> {
        let packet = json!({
            "v": 1,
            "t": PKT_SIGNAL,
            "m": mid,
            "b": {
                "d": {
                    "a": ACK_IMMEDIATELY,
                    "s": SIG_JOIN_ROOM,
                    "b": {
                        "info": {
                            "bizName": "room",
                            "roomId": room_id,
                            "roomType": "LIVE",
                        }
                    }
                }
            }
        });
        serde_json::to_string(&packet)
            .map(|text| Message::Text(text.into()))
            .map_err(|e| DanmakuError::protocol(format!("encode RWP JOIN_ROOM: {e}")))
    }

    fn build_sync_ack_frame(server_mid: &str) -> Result<Message> {
        let packet = json!({
            "v": 1,
            "t": PKT_SYNC,
            "m": server_mid,
            "b": {
                "a": {
                    "c": 0,
                    "m": "success",
                }
            }
        });
        serde_json::to_string(&packet)
            .map(|text| Message::Text(text.into()))
            .map_err(|e| DanmakuError::protocol(format!("encode RWP SYNC ACK: {e}")))
    }

    /// Encodes the PC Web business `liveHeartBeat` DATA frame.
    ///
    /// On the wire, `b.d.b` carries Base64-encoded UTF-8 JSON (matching
    /// `RwpDataFrameManager`'s binary framing), not a raw JSON string.
    fn build_live_heartbeat_frame(room_id: &str, user_id: &str) -> Result<Message> {
        let custom_data = serde_json::to_string(&json!({
            "type": "viewer_heart",
            "priority": 0,
            "profile": {
                "nickname": "",
                "avatar": "",
                "user_id": user_id,
                "role": 0,
            },
            "source": "web_live",
            "desc": "",
        }))
        .map_err(|e| DanmakuError::protocol(format!("encode RWP heartbeat customData: {e}")))?;

        let outer_bytes = serde_json::to_vec(&json!({
            "roomId": room_id,
            "roomType": "LIVE",
            "command": ROOM_PUSH_COMMAND,
            "customData": custom_data,
        }))
        .map_err(|e| DanmakuError::protocol(format!("encode RWP heartbeat outer: {e}")))?;

        let packet = json!({
            "v": 1,
            "t": PKT_DATA,
            "m": Self::gen_mid(),
            "b": {
                "d": {
                    "a": ACK_NONE,
                    "c": "liveHeartBeat",
                    "biz": "room",
                    "b": B64.encode(outer_bytes),
                    "e": {},
                    "s": "rrmp.o.l",
                }
            }
        });
        serde_json::to_string(&packet)
            .map(|text| Message::Text(text.into()))
            .map_err(|e| DanmakuError::protocol(format!("encode RWP liveHeartBeat: {e}")))
    }

    fn value_as_string(value: Option<&Value>) -> Option<String> {
        match value? {
            Value::String(s) => {
                let trimmed = s.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            }
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }

    fn value_as_i64(value: Option<&Value>) -> Option<i64> {
        match value? {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        }
    }

    fn value_as_u64(value: Option<&Value>) -> Option<u64> {
        match value? {
            Value::Number(n) => n.as_u64(),
            Value::String(s) => s.trim().parse::<u64>().ok(),
            _ => None,
        }
    }

    fn value_as_positive_u32(value: Option<&Value>) -> Option<u32> {
        let raw = Self::value_as_i64(value)?;
        if raw <= 0 {
            return None;
        }
        Some(u32::try_from(raw).unwrap_or(u32::MAX))
    }

    fn timestamp_from_unix(raw: i64) -> Option<jiff::Timestamp> {
        const FIRST_MILLIS: i64 = 100_000_000_000;
        match raw {
            ..=0 => None,
            1..FIRST_MILLIS => jiff::Timestamp::from_second(raw).ok(),
            _ => jiff::Timestamp::from_millisecond(raw).ok(),
        }
    }

    fn event_timestamp(payload: &Value, outer_ts: Option<i64>) -> jiff::Timestamp {
        Self::value_as_i64(payload.get("current_time"))
            .and_then(Self::timestamp_from_unix)
            .or_else(|| outer_ts.and_then(Self::timestamp_from_unix))
            .unwrap_or_else(jiff::Timestamp::now)
    }

    fn parse_text_message(
        &self,
        payload: &Value,
        outer_msg_id: Option<&str>,
        outer_ts: Option<i64>,
    ) -> Option<DanmuMessage> {
        let content = payload.get("desc").and_then(Value::as_str)?.trim();
        if content.is_empty() {
            return None;
        }
        let comment_id = Self::value_as_string(payload.get("commentId"))
            .or_else(|| outer_msg_id.map(str::to_owned));
        if let Some(id) = comment_id
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|&id| id != 0)
            && !self.history.insert_message(id)
        {
            return None;
        }

        let profile = payload.get("profile");
        let user_id = profile
            .and_then(|p| Self::value_as_string(p.get("user_id")))
            .unwrap_or_default();
        let username = profile
            .and_then(|p| {
                Self::value_as_string(p.get("nickname"))
                    .or_else(|| Self::value_as_string(p.get("nick_name")))
            })
            .unwrap_or_else(|| user_id.clone());

        let mut danmu = DanmuMessage::chat(
            comment_id.unwrap_or_else(|| Uuid::new_v4().to_string()),
            user_id,
            username,
            content,
        )
        .with_timestamp(Self::event_timestamp(payload, outer_ts));

        if let Some(color) = payload
            .pointer("/atmosphere/text_color")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            danmu = danmu.with_color(color);
        }
        if let Some(role) = profile.and_then(|p| Self::value_as_i64(p.get("role"))) {
            danmu = danmu.with_metadata("role", json!(role));
        }
        if let Some(fans_level) = profile
            .and_then(|p| p.pointer("/fans_group/fans_level"))
            .and_then(|v| Self::value_as_u64(Some(v)))
            .filter(|&level| level > 0)
        {
            danmu = danmu.with_metadata("fans_level", json!(fans_level));
        }
        if let Some(badge_name) = profile
            .and_then(|p| p.pointer("/fans_group/group_name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            danmu = danmu.with_metadata("badge_name", json!(badge_name));
        }
        Some(danmu)
    }

    fn flatten_comment_v2_segments(segments: &[Value]) -> String {
        let mut out = String::new();
        for seg in segments {
            let kind = seg
                .get("type")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_ascii_uppercase();
            // Dispatch by explicit `type` first so segments with `"text": null`
            // (common in Protobuf/Java JSON) are never misread as empty text.
            let resolved = match kind.as_str() {
                "TEXT" | "CAPSULE" | "IMAGE" => kind.as_str(),
                "" => {
                    if seg.get("text").is_some_and(|v| !v.is_null()) {
                        "TEXT"
                    } else if seg.get("capsule").is_some_and(|v| !v.is_null()) {
                        "CAPSULE"
                    } else if seg.get("image").is_some_and(|v| !v.is_null()) {
                        "IMAGE"
                    } else {
                        ""
                    }
                }
                _ => "",
            };
            match resolved {
                "TEXT" => match seg.get("text") {
                    Some(Value::Object(obj)) => {
                        if let Some(text) = obj.get("text").and_then(Value::as_str) {
                            out.push_str(text);
                        }
                    }
                    Some(Value::String(text)) => out.push_str(text),
                    _ => {}
                },
                "CAPSULE" => {
                    if let Some(text) = seg
                        .pointer("/capsule/capsule_text")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        out.push('[');
                        out.push_str(text);
                        out.push(']');
                    }
                }
                "IMAGE" => out.push_str("[image]"),
                _ => {}
            }
        }
        out
    }

    fn parse_comment_v2(
        &self,
        payload: &Value,
        outer_msg_id: Option<&str>,
        outer_ts: Option<i64>,
    ) -> Option<DanmuMessage> {
        let data = payload.get("data")?;
        let segments = data.get("comments")?.as_array()?;
        let flattened = Self::flatten_comment_v2_segments(segments);
        let content = flattened.trim();
        if content.is_empty() {
            return None;
        }
        let comment_id = Self::value_as_string(data.get("live_msg_id"))
            .or_else(|| outer_msg_id.map(str::to_owned));
        if let Some(id) = comment_id
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|&id| id != 0)
            && !self.history.insert_message(id)
        {
            return None;
        }

        let user_info = data.get("user_info");
        let user_id = user_info
            .and_then(|u| Self::value_as_string(u.get("user_id")))
            .unwrap_or_default();
        let username = user_info
            .and_then(|u| Self::value_as_string(u.get("nickname")))
            .unwrap_or_else(|| user_id.clone());

        let mut danmu = DanmuMessage::chat(
            comment_id.unwrap_or_else(|| Uuid::new_v4().to_string()),
            user_id,
            username,
            content,
        )
        .with_timestamp(Self::event_timestamp(payload, outer_ts));

        if let Some(color) = data
            .pointer("/atmosphere/text_color")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            danmu = danmu.with_color(color);
        }
        Some(danmu)
    }

    /// Parses a `gift_dock_and_effect` or `gift_comment` event, counting only
    /// how much `comb_count` grew past the recorded high-water mark for
    /// `comb_key`.
    fn parse_gift_message(
        &self,
        event_type: &str,
        payload: &Value,
        room_id: &str,
        outer_msg_id: Option<&str>,
        outer_ts: Option<i64>,
    ) -> Option<DanmuMessage> {
        if event_type == "gift_dock_and_effect"
            && let Some(event_room_id) = Self::value_as_string(payload.pointer("/room_info/id"))
            && event_room_id != room_id
        {
            return None;
        }

        let base = payload.get("base_gift_info")?;
        let action = payload.get("gift_action_info")?;
        let sender = payload.get("send_user_info");
        let extra = action.get("gift_extra_info");

        let raw_count = Self::value_as_positive_u32(action.get("count"));
        let comb_count = Self::value_as_positive_u32(action.get("comb_count"));
        let cur_total = match (raw_count, comb_count) {
            (Some(c), Some(comb)) => comb.max(c),
            (None, Some(comb)) => comb,
            (Some(c), None) => c,
            (None, None) => return None,
        };

        let dedup_key = Self::value_as_string(action.get("comb_key"))
            .or_else(|| Self::value_as_string(action.get("transaction_id")))
            .or_else(|| outer_msg_id.map(str::to_owned));
        let delta = match dedup_key.as_deref() {
            Some(key) => self.history.advance_named_combo(key, cur_total),
            None => cur_total,
        };
        if delta == 0 {
            return None;
        }

        let gift_id = Self::value_as_string(base.get("id"))
            .or_else(|| Self::value_as_string(action.get("gift_id")));
        let gift_name = Self::value_as_string(base.get("name"))
            .or_else(|| extra.and_then(|e| Self::value_as_string(e.get("gift_name"))))
            .or_else(|| gift_id.as_deref().map(|id| format!("gift#{id}")))?;

        let user_id = sender
            .and_then(|s| {
                Self::value_as_string(s.get("id"))
                    .or_else(|| Self::value_as_string(s.get("user_id")))
            })
            .unwrap_or_default();
        let username = sender
            .and_then(|s| {
                Self::value_as_string(s.get("nick_name"))
                    .or_else(|| Self::value_as_string(s.get("nickname")))
            })
            .unwrap_or_else(|| user_id.clone());

        let msg_id = outer_msg_id
            .map(str::to_owned)
            .or_else(|| Self::value_as_string(action.get("transaction_id")))
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let timestamp = Self::value_as_i64(payload.get("current_time"))
            .and_then(Self::timestamp_from_unix)
            .or_else(|| {
                extra
                    .and_then(|e| Self::value_as_i64(e.get("send_time_from_server")))
                    .and_then(Self::timestamp_from_unix)
            })
            .or_else(|| outer_ts.and_then(Self::timestamp_from_unix))
            .unwrap_or_else(jiff::Timestamp::now);

        let mut danmu = DanmuMessage::gift(msg_id, user_id, username, gift_name, delta)
            .with_timestamp(timestamp);
        if let Some(gift_id) = gift_id {
            danmu = danmu.with_metadata("gift_id", json!(gift_id));
        }
        // Always read unit price from the frame itself: Xiaohongshu has free
        // (`type=2, coins=0`) and paid (`type=0, coins=1`) gifts sharing the same
        // display name under different IDs.
        if let Some(coins) = Self::value_as_u64(base.get("coins")) {
            danmu = danmu.with_gift_value(GiftValue::new(coins, Coin::RedbookCoin));
        }
        Some(danmu)
    }

    fn decode_signal_frame(&mut self, pkt: &Value, room_id: &str) -> Result<DanmuProtocolOutput> {
        let mid = pkt.get("m").and_then(Value::as_str).unwrap_or("");
        let body = pkt.get("b");

        if let Some(ack) = body.and_then(|b| b.get("a")).filter(|v| !v.is_null()) {
            let code = Self::value_as_i64(ack.get("c")).unwrap_or(-1);
            let reason = ack
                .get("m")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);

            match &self.phase {
                RwpPhase::AwaitingLogin { mid: login_mid } if mid == login_mid => {
                    if code != 0 {
                        if Self::is_throttle_code(code) {
                            self.guest_disposition = GuestDisposition::Keep;
                        } else {
                            self.mark_auth_failure(code);
                        }
                        return Err(DanmakuError::connection(format!(
                            "RedBook RWP login rejected (code {code})"
                        )));
                    }
                    let join_mid = Self::gen_mid();
                    let join_frame = Self::build_join_room_frame(room_id, &join_mid)?;
                    self.phase = RwpPhase::AwaitingJoin { mid: join_mid };
                    debug!(room_id, "RedBook RWP login accepted; joining room");
                    return Ok(DanmuProtocolOutput::outbound(vec![join_frame]));
                }
                RwpPhase::AwaitingJoin { mid: join_mid } if mid == join_mid => {
                    if code == 0 {
                        self.phase = RwpPhase::Joined;
                        self.guest_disposition = GuestDisposition::Keep;
                        debug!(room_id, "RedBook RWP joined room");
                        return Ok(DanmuProtocolOutput::default());
                    }
                    if code == ERR_ROOM_CLOSED {
                        self.guest_disposition = GuestDisposition::Keep;
                        return Ok(vec![DanmuItem::Control(DanmuControlEvent::StreamClosed {
                            message: reason.or_else(|| Some("房间已关闭".to_owned())),
                            action: Some(ERR_ROOM_CLOSED as u64),
                        })]
                        .into());
                    }
                    if Self::is_throttle_code(code) {
                        self.guest_disposition = GuestDisposition::Keep;
                    } else {
                        self.mark_auth_failure(code);
                    }
                    return Err(DanmakuError::connection(format!(
                        "RedBook RWP join room rejected (code {code})"
                    )));
                }
                _ => {
                    if Self::is_throttle_code(code) {
                        let delay = self.record_biz_throttle();
                        debug!(
                            room_id,
                            code,
                            cooldown_secs = delay.as_secs(),
                            "RedBook RWP throttled signal; pausing upstream heartbeats"
                        );
                    } else if Self::is_reauth_code(code) {
                        self.mark_auth_failure(code);
                        return Err(DanmakuError::connection(format!(
                            "RedBook RWP session rejected (code {code})"
                        )));
                    }
                }
            }
            return Ok(DanmuProtocolOutput::default());
        }

        if let Some(data) = body.and_then(|b| b.get("d")).filter(|v| !v.is_null()) {
            let signal = Self::value_as_i64(data.get("s")).unwrap_or(-1);
            let event_room_id = Self::value_as_string(data.pointer("/b/info/roomId"));
            let matches_room = event_room_id
                .as_deref()
                .is_none_or(|event_rid| event_rid == room_id);

            match signal {
                SIG_DISMISS_ROOM if matches_room => {
                    self.guest_disposition = GuestDisposition::Keep;
                    return Ok(vec![DanmuItem::Control(DanmuControlEvent::StreamClosed {
                        message: Some("直播间已关播".to_owned()),
                        action: Some(SIG_DISMISS_ROOM as u64),
                    })]
                    .into());
                }
                SIG_KICK_OUT_ROOM if matches_room => {
                    self.guest_disposition = GuestDisposition::Discard;
                    return Err(DanmakuError::connection("RedBook RWP kicked out of room"));
                }
                SIG_KICK_OUT => {
                    self.guest_disposition = GuestDisposition::Discard;
                    return Err(DanmakuError::connection("RedBook RWP session kicked out"));
                }
                _ => {}
            }
        }

        Ok(DanmuProtocolOutput::default())
    }

    fn decode_data_frame(&mut self, pkt: &Value, room_id: &str) -> Result<DanmuProtocolOutput> {
        let Some(ack) = pkt.pointer("/b/a").filter(|v| !v.is_null()) else {
            return Ok(DanmuProtocolOutput::default());
        };
        let code = Self::value_as_i64(ack.get("c")).unwrap_or(0);
        if code == 0 {
            return Ok(DanmuProtocolOutput::default());
        }
        if code == ERR_ROOM_CLOSED {
            let reason = ack
                .get("m")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            return Ok(vec![DanmuItem::Control(DanmuControlEvent::StreamClosed {
                message: reason.or_else(|| Some("房间已关闭".to_owned())),
                action: Some(ERR_ROOM_CLOSED as u64),
            })]
            .into());
        }
        if code == ERR_NOT_IN_ROOM {
            return Err(DanmakuError::connection(
                "RedBook RWP reported not in room (code 9002)",
            ));
        }
        if Self::is_throttle_code(code) {
            let delay = self.record_biz_throttle();
            debug!(
                room_id,
                code,
                cooldown_secs = delay.as_secs(),
                "RedBook RWP throttled heartbeat; pausing upstream heartbeats"
            );
            return Ok(DanmuProtocolOutput::default());
        }
        if Self::is_reauth_code(code) {
            self.mark_auth_failure(code);
            return Err(DanmakuError::connection(format!(
                "RedBook RWP session rejected (code {code})"
            )));
        }
        Ok(DanmuProtocolOutput::default())
    }

    fn decode_sync_frame(&mut self, pkt: &Value, room_id: &str) -> Result<DanmuProtocolOutput> {
        let server_mid = pkt.get("m").and_then(Value::as_str).unwrap_or("");
        let Some(d) = pkt.pointer("/b/d").filter(|v| !v.is_null()) else {
            return Ok(DanmuProtocolOutput::default());
        };

        let mut outbound = Vec::new();
        let ack_mode = Self::value_as_i64(d.get("a")).unwrap_or(ACK_NONE);
        if ack_mode != ACK_NONE && !server_mid.is_empty() {
            outbound.push(Self::build_sync_ack_frame(server_mid)?);
        }

        if !self.seen_server_mids.insert(server_mid) {
            return Ok(DanmuProtocolOutput::outbound(outbound));
        }

        if d.get("biz").and_then(Value::as_str) != Some("room") {
            return Ok(DanmuProtocolOutput::outbound(outbound));
        }

        let batch_ts = Self::value_as_i64(d.get("t"));
        let Some(events) = d.get("b").and_then(Value::as_array) else {
            return Ok(DanmuProtocolOutput::outbound(outbound));
        };

        let mut items = Vec::new();
        for entry in events {
            let Some(encoded) = entry.get("d").and_then(Value::as_str) else {
                continue;
            };
            if encoded.is_empty() {
                continue;
            }
            let Ok(decoded_bytes) = B64.decode(encoded) else {
                debug!("Skipping RedBook SYNC event with invalid Base64 payload");
                continue;
            };
            let Ok(outer) = serde_json::from_slice::<Value>(&decoded_bytes) else {
                debug!("Skipping RedBook SYNC event with invalid outer JSON");
                continue;
            };
            let command = Self::value_as_i64(outer.get("command")).unwrap_or(0);
            if !matches!(
                command,
                ROOM_PUSH_COMMAND | ROOM_PUSH_MESSAGE | ROOM_PUSH_C2C
            ) {
                continue;
            }
            if let Some(event_room_id) = Self::value_as_string(outer.get("roomId"))
                && event_room_id != room_id
            {
                continue;
            }

            let outer_msg_id = Self::value_as_string(outer.get("msgId"))
                .or_else(|| Self::value_as_string(entry.get("m")));
            let outer_ts = Self::value_as_i64(outer.get("ts")).or(batch_ts);

            let custom_data: Value = match outer.get("customData") {
                Some(Value::String(raw)) => match serde_json::from_str(raw) {
                    Ok(value) => value,
                    Err(_) => {
                        debug!("Skipping RedBook SYNC event with malformed customData JSON");
                        continue;
                    }
                },
                Some(value @ Value::Object(_)) => value.clone(),
                _ => continue,
            };

            let Some(event_type) = custom_data.get("type").and_then(Value::as_str) else {
                continue;
            };

            let message = match event_type {
                "text" => self.parse_text_message(&custom_data, outer_msg_id.as_deref(), outer_ts),
                "comment_v2" => {
                    self.parse_comment_v2(&custom_data, outer_msg_id.as_deref(), outer_ts)
                }
                "gift_dock_and_effect" | "gift_comment" => self.parse_gift_message(
                    event_type,
                    &custom_data,
                    room_id,
                    outer_msg_id.as_deref(),
                    outer_ts,
                ),
                _ => None,
            };
            if let Some(danmu) = message {
                items.push(DanmuItem::Message(danmu));
            }
        }

        Ok(DanmuProtocolOutput::new(items, outbound))
    }
}

impl DanmuProtocolFactory for RedBookDanmu {
    type Protocol = RedBookDanmuProtocol;

    fn platform(&self) -> &str {
        "redbook"
    }

    /// Joins with the session of a guest it activates itself.
    fn uses_account(&self) -> bool {
        false
    }

    fn supports_url(&self, url: &str) -> bool {
        URL_REGEX.is_match(url)
    }

    fn room_id_extras(&self) -> &'static [&'static str] {
        &["room_id"]
    }

    fn extract_room_id(&self, url: &str) -> Option<String> {
        if let Some(parsed) = parse_normalized_url(url)
            && let Some((room_id, _)) = parse_room_from_url(&parsed)
        {
            return Some(room_id);
        }
        let short_key = canonical_short_link_key(url)?;
        global_short_link_cache()
            .get(&short_key)
            .map(|target| target.room_id)
    }

    fn create_protocol(&self, connection: ConnectionInputs) -> Self::Protocol {
        RedBookDanmuProtocol::new(connection)
    }
}

impl DanmuProtocol for RedBookDanmuProtocol {
    async fn websocket_url(&mut self, room_id: &str) -> Result<String> {
        if !valid_room_id(room_id) {
            return Err(DanmakuError::connection(format!(
                "invalid RedBook room ID: {room_id}"
            )));
        }
        self.release_guest();
        self.phase = RwpPhase::Disconnected;
        self.handshake_started_at = None;
        self.heartbeat_cooldown = None;
        self.consecutive_throttles = 0;
        let (guest, used_cached_token) = self.acquire_rwp_guest().await?;
        self.guest = Some(guest);
        self.guest_disposition = GuestDisposition::Keep;
        self.guest_used_cached_token = used_cached_token;
        Ok(RWP_WS_URL.to_owned())
    }

    fn headers(&self, _room_id: &str) -> WsHeaderMap {
        ws_headers_origin_ua(WEB_ORIGIN, DEFAULT_UA)
    }

    async fn handshake_messages(&mut self, _room_id: &str) -> Result<Vec<Message>> {
        let guest = self
            .guest
            .as_ref()
            .ok_or_else(|| DanmakuError::protocol("RedBook RWP auth not initialized"))?;
        let mid = Self::gen_mid();
        let login = Self::build_login_frame(guest, &mid)?;
        self.phase = RwpPhase::AwaitingLogin { mid };
        self.handshake_started_at = Some(Instant::now());
        // Until JOIN_ROOM succeeds (or ends cleanly via room-closed / throttle),
        // treat any drop, timeout, or unlisted rejection as suspect so a bad
        // guest or stale token cannot lock a room out of chat.
        self.guest_disposition = if self.guest_used_cached_token {
            GuestDisposition::RefreshToken
        } else {
            GuestDisposition::Discard
        };
        Ok(vec![login])
    }

    fn heartbeat_message(&self) -> Option<Message> {
        Some(Message::Text(PING_FRAME.into()))
    }

    fn heartbeat_interval(&self) -> Duration {
        Duration::from_secs(HEARTBEAT_INTERVAL_SECS)
    }

    async fn decode_message(
        &mut self,
        message: &Message,
        room_id: &str,
    ) -> Result<DanmuProtocolOutput> {
        match message {
            Message::Text(text) => {
                let Ok(pkt) = serde_json::from_str::<Value>(text.as_str()) else {
                    debug!("Skipping malformed RedBook RWP JSON frame");
                    return Ok(DanmuProtocolOutput::default());
                };
                match Self::value_as_i64(pkt.get("t")) {
                    Some(PKT_PING) => {
                        if self.phase != RwpPhase::Joined {
                            if self
                                .handshake_started_at
                                .is_some_and(|started| started.elapsed() >= HANDSHAKE_TIMEOUT)
                            {
                                return Err(DanmakuError::connection(
                                    "RedBook RWP handshake timed out before joining room",
                                ));
                            }
                            return Ok(DanmuProtocolOutput::default());
                        }
                        let now = Instant::now();
                        if let Some((until, probe_sent)) = &mut self.heartbeat_cooldown {
                            if now < *until {
                                return Ok(DanmuProtocolOutput::default());
                            }
                            if *probe_sent {
                                self.heartbeat_cooldown = None;
                                self.consecutive_throttles = 0;
                            } else {
                                *probe_sent = true;
                            }
                        }
                        if let Some(guest) = &self.guest {
                            let hb = Self::build_live_heartbeat_frame(room_id, &guest.user_id)?;
                            return Ok(DanmuProtocolOutput::outbound(vec![hb]));
                        }
                        Ok(DanmuProtocolOutput::default())
                    }
                    Some(PKT_SIGNAL) => self.decode_signal_frame(&pkt, room_id),
                    Some(PKT_DATA) => self.decode_data_frame(&pkt, room_id),
                    Some(PKT_SYNC) => self.decode_sync_frame(&pkt, room_id),
                    _ => Ok(DanmuProtocolOutput::default()),
                }
            }
            Message::Close(_) => Err(DanmakuError::connection(
                "RedBook RWP WebSocket closed by server",
            )),
            _ => Ok(DanmuProtocolOutput::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::danmaku::DanmuType;
    use crate::extractor::test_support::{Reply, serve_in_order};

    fn sync_frame(
        server_mid: &str,
        ack_mode: i64,
        room_id: &str,
        outer_msg_id: &str,
        custom_data: &Value,
    ) -> Message {
        let outer = json!({
            "command": ROOM_PUSH_COMMAND,
            "roomId": room_id,
            "roomType": "LIVE",
            "msgId": outer_msg_id,
            "ts": 1_798_020_194_613_i64,
            "customData": custom_data.to_string(),
        });
        let encoded = B64.encode(outer.to_string().as_bytes());
        let pkt = json!({
            "v": 1,
            "t": PKT_SYNC,
            "m": server_mid,
            "b": {
                "d": {
                    "a": ack_mode,
                    "biz": "room",
                    "b": [{"d": encoded, "e": {}, "m": outer_msg_id}],
                    "t": 1_798_020_194_613_i64,
                }
            }
        });
        Message::Text(pkt.to_string().into())
    }

    #[test]
    fn resolves_livestream_urls_and_prefers_extractor_extras() {
        for (url, expected) in [
            (
                "https://www.xiaohongshu.com/livestream/570574639368374994",
                Some("570574639368374994"),
            ),
            (
                "https://www.rednote.com/livestream/dynpathAbc/570574639368374994?source=share",
                Some("570574639368374994"),
            ),
            (
                "https://www.xiaohongshu.com/hina/livestream/570574639368374994/",
                Some("570574639368374994"),
            ),
        ] {
            assert!(RedBookDanmu.supports_url(url), "{url}");
            assert_eq!(
                RedBookDanmu.extract_room_id(url).as_deref(),
                expected,
                "{url}"
            );
        }
        assert!(RedBookDanmu.supports_url("https://xhslink.com/m/uncachedShareCode999"));
        assert_eq!(
            RedBookDanmu.extract_room_id("https://xhslink.com/m/uncachedShareCode999"),
            None
        );
        assert_eq!(RedBookDanmu.room_id_extras(), &["room_id"]);
    }

    #[tokio::test]
    async fn websocket_url_activates_guest_and_fetches_celestial_lt_with_required_headers() {
        let (base, received) = serve_in_order(vec![
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"session":"0300guest","user_id":"6700guestuid000000000001"}}"#,
            ),
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"a_lt":"a1:token_value","r_lt":"o1:refresh","expired_time":10080}}"#,
            ),
        ])
        .await;

        let limiter = Arc::new(RedBookRateLimiter::new_unpaced());
        let pool = Arc::new(RwpGuestPool::default());
        let mut protocol = RedBookDanmuProtocol::new(ConnectionInputs {
            cookies: Some("web_session=user_secret_cookie".to_owned()),
            ..ConnectionInputs::default()
        });
        protocol.rate_limiter = Some(Arc::clone(&limiter));
        protocol.guest_pool = Arc::clone(&pool);
        protocol.activate_url_override = Some(format!("{base}api/sns/web/v1/login/activate"));
        protocol.celestial_lt_url_override = Some(format!("{base}api/sns/web/v1/celestial/lt"));

        let ws_url = protocol.websocket_url("570574639368374994").await.unwrap();
        assert_eq!(ws_url, RWP_WS_URL);

        {
            let reqs = received.lock().unwrap();
            assert_eq!(reqs.len(), 2);
            // Never leak user cookies to guest activation or celestial/lt.
            for req in reqs.iter() {
                assert!(!req.contains("user_secret_cookie"), "{req}");
            }
            let lt_req = &reqs[1];
            assert!(
                lt_req.contains("cookie: web_session=0300guest\r\n"),
                "{lt_req}"
            );
            assert!(lt_req.contains("c_device_id: "), "{lt_req}");
            assert!(lt_req.contains("x-s: XYS_"), "{lt_req}");
            assert!(lt_req.contains("x-t: "), "{lt_req}");
        }

        // Rejects missing user_id from activate and HTTP 503 from celestial/lt
        // on a fresh pool (discarding the previously leased guest first).
        protocol.guest_disposition = GuestDisposition::Discard;
        let (base_err, _) = serve_in_order(vec![
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"session":"0300no_uid"}}"#,
            ),
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"session":"0300ok","user_id":"6700uid"}}"#,
            ),
            Reply::json("503 Service Unavailable", r#"{"code":-1}"#),
        ])
        .await;
        protocol.activate_url_override = Some(format!("{base_err}api/sns/web/v1/login/activate"));
        protocol.celestial_lt_url_override = Some(format!("{base_err}api/sns/web/v1/celestial/lt"));
        assert!(protocol.websocket_url("570574639368374994").await.is_err());
        assert!(protocol.websocket_url("570574639368374994").await.is_err());
    }

    #[tokio::test]
    async fn rate_limits_guest_auth_per_proxy_and_leases_guests_exclusively() {
        use crate::danmaku::DanmuProxy;

        // 1. Exclusive leasing + reconnect reuse + token-only refresh + kick discard.
        let (base, received) = serve_in_order(vec![
            // Conn A activates guest 1 + fetches a_lt 1.
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"session":"0300g1","user_id":"uid_1"}}"#,
            ),
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"a_lt":"a1:lt_1","expired_time":10080}}"#,
            ),
            // Concurrent Conn B gets its own guest 2 + a_lt 2 (never shares uid_1).
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"session":"0300g2","user_id":"uid_2"}}"#,
            ),
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"a_lt":"a1:lt_2","expired_time":10080}}"#,
            ),
            // After ERR_LOGIN_EXPIRED while Joined, next reconnect only calls celestial/lt.
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"a_lt":"a1:lt_refreshed","expired_time":10080}}"#,
            ),
            // After SIG_KICK_OUT, guest is discarded and next connect re-activates guest 3.
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"session":"0300g3","user_id":"uid_3"}}"#,
            ),
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"a_lt":"a1:lt_3","expired_time":10080}}"#,
            ),
        ])
        .await;

        let limiter = Arc::new(RedBookRateLimiter::new_unpaced());
        let pool = Arc::new(RwpGuestPool::default());
        let make_protocol = |proxy: Option<DanmuProxy>| {
            let mut p = RedBookDanmuProtocol::new(ConnectionInputs {
                proxy,
                ..ConnectionInputs::default()
            });
            p.rate_limiter = Some(Arc::clone(&limiter));
            p.guest_pool = Arc::clone(&pool);
            p.activate_url_override = Some(format!("{base}api/sns/web/v1/login/activate"));
            p.celestial_lt_url_override = Some(format!("{base}api/sns/web/v1/celestial/lt"));
            p
        };

        let mut conn_a = make_protocol(None);
        conn_a.websocket_url("570574639368374994").await.unwrap();
        let mut conn_b = make_protocol(None);
        conn_b.websocket_url("570574639368374995").await.unwrap();
        assert_eq!(conn_a.guest.as_ref().unwrap().user_id, "uid_1");
        assert_eq!(conn_b.guest.as_ref().unwrap().user_id, "uid_2");
        assert_eq!(received.lock().unwrap().len(), 4);

        // Normal disconnect returns guest 1 to the idle pool; next connect reuses it
        // with zero HTTP requests.
        drop(conn_a);
        let mut conn_a_reconn = make_protocol(None);
        conn_a_reconn
            .websocket_url("570574639368374994")
            .await
            .unwrap();
        assert_eq!(conn_a_reconn.guest.as_ref().unwrap().user_id, "uid_1");
        assert_eq!(
            conn_a_reconn.guest.as_ref().unwrap().a_lt.as_deref(),
            Some("a1:lt_1")
        );
        assert_eq!(received.lock().unwrap().len(), 4);

        // ERR_LOGIN_EXPIRED while Joined keeps web_session and refreshes only celestial/lt.
        conn_a_reconn.phase = RwpPhase::Joined;
        let expired_ack = json!({"v": 1, "t": PKT_DATA, "m": "hb", "b": {"a": {"c": ERR_LOGIN_EXPIRED, "m": "expired"}}});
        assert!(
            conn_a_reconn
                .decode_message(
                    &Message::Text(expired_ack.to_string().into()),
                    "570574639368374994"
                )
                .await
                .is_err()
        );
        drop(conn_a_reconn);

        let mut conn_a_refreshed = make_protocol(None);
        conn_a_refreshed
            .websocket_url("570574639368374994")
            .await
            .unwrap();
        assert_eq!(conn_a_refreshed.guest.as_ref().unwrap().user_id, "uid_1");
        assert_eq!(
            conn_a_refreshed.guest.as_ref().unwrap().a_lt.as_deref(),
            Some("a1:lt_refreshed")
        );
        assert_eq!(received.lock().unwrap().len(), 5);

        // SIG_KICK_OUT discards guest 1 so reconnect activates guest 3.
        let kick = json!({"v": 1, "t": PKT_SIGNAL, "m": "k", "b": {"d": {"a": 0, "s": SIG_KICK_OUT, "b": {}}}});
        assert!(
            conn_a_refreshed
                .decode_message(
                    &Message::Text(kick.to_string().into()),
                    "570574639368374994"
                )
                .await
                .is_err()
        );
        drop(conn_a_refreshed);

        let mut conn_a_fresh = make_protocol(None);
        conn_a_fresh
            .websocket_url("570574639368374994")
            .await
            .unwrap();
        assert_eq!(conn_a_fresh.guest.as_ref().unwrap().user_id, "uid_3");
        assert_eq!(received.lock().unwrap().len(), 7);
        drop(conn_a_fresh);
        drop(conn_b);

        // 2. Shared rate limiter records 461/300012 cooldown per ProxyTarget and
        // isolates explicit proxies (while honoring no_proxy bypass -> Direct).
        let (base_rl, rl_reqs) = serve_in_order(vec![
            Reply::json("461", r#"{"code":300012,"success":false,"msg":"risk"}"#),
            Reply::json(
                "200 OK",
                r#"{"success":true,"code":0,"data":{"session":"0300px","user_id":"uid_px"}}"#,
            ),
            Reply::json("429 Too Many Requests", r#"{"code":-1,"success":false}"#),
        ])
        .await;

        let rl_limiter = Arc::new(RedBookRateLimiter::new_unpaced());
        let rl_pool = Arc::new(RwpGuestPool::default());
        let make_rl = |proxy: Option<DanmuProxy>| {
            let mut p = RedBookDanmuProtocol::new(ConnectionInputs {
                proxy,
                ..ConnectionInputs::default()
            });
            p.rate_limiter = Some(Arc::clone(&rl_limiter));
            p.guest_pool = Arc::clone(&rl_pool);
            p.activate_url_override = Some(format!("{base_rl}api/sns/web/v1/login/activate"));
            p.celestial_lt_url_override = Some(format!("{base_rl}api/sns/web/v1/celestial/lt"));
            p
        };

        // Direct route hits 461 on login/activate -> records cooldown.
        let mut direct_1 = make_rl(None);
        assert!(direct_1.websocket_url("570574639368374994").await.is_err());
        assert_eq!(rl_reqs.lock().unwrap().len(), 1);

        // Follow-up Direct connect (and a proxy bypassing xiaohongshu.com -> Direct)
        // fails fast without sending another HTTP request.
        let mut direct_2 = make_rl(Some(
            DanmuProxy::parse("http://127.0.0.1:18080")
                .unwrap()
                .with_no_proxy(Some("xiaohongshu.com".to_owned())),
        ));
        assert_eq!(direct_2.proxy, ProxyTarget::Direct);
        assert!(direct_2.websocket_url("570574639368374994").await.is_err());
        assert_eq!(rl_reqs.lock().unwrap().len(), 1);

        // Explicit proxy route is isolated from Direct's cooldown, activates guest,
        // hits 429 on celestial/lt (recording cooldown on WebCelestialLt and keeping
        // the newly activated guest), and then fails fast on retry without another HTTP call.
        let explicit_proxy = DanmuProxy::parse("http://127.0.0.1:18080").unwrap();
        let mut proxied_1 = make_rl(Some(explicit_proxy.clone()));
        assert!(matches!(proxied_1.proxy, ProxyTarget::Explicit(_)));
        assert!(proxied_1.websocket_url("570574639368374994").await.is_err());
        assert_eq!(rl_reqs.lock().unwrap().len(), 3);

        let mut proxied_2 = make_rl(Some(explicit_proxy));
        assert!(proxied_2.websocket_url("570574639368374994").await.is_err());
        assert_eq!(
            rl_reqs.lock().unwrap().len(),
            3,
            "celestial/lt 429 cooldown must fail fast without re-activating or re-requesting"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn guest_disposition_handles_handshake_failures_kicks_and_throttles() {
        let make_guest = |uid: &str, token: &str| RwpGuest {
            a1: format!("a1_{uid}"),
            web_session: format!("0300_{uid}"),
            user_id: uid.to_owned(),
            device_id: format!("dev_{uid}"),
            a_lt: Some(token.to_owned()),
            refresh_at: Instant::now() + Duration::from_secs(3600),
        };
        let make_protocol = |pool: &Arc<RwpGuestPool>, guest: RwpGuest, cached: bool| {
            let mut p = RedBookDanmuProtocol::new(ConnectionInputs::default());
            p.guest_pool = Arc::clone(pool);
            p.guest = Some(guest);
            p.guest_used_cached_token = cached;
            p
        };

        // 1. Handshake timeout: cached token refreshes `a_lt`; fresh token discards guest.
        let pool = Arc::new(RwpGuestPool::default());
        let mut cached_timeout = make_protocol(&pool, make_guest("u_cached", "a1:old"), true);
        cached_timeout.handshake_messages("R1").await.unwrap();
        tokio::time::advance(HANDSHAKE_TIMEOUT).await;
        assert!(
            cached_timeout
                .decode_message(&Message::Text(PING_FRAME.into()), "R1")
                .await
                .is_err()
        );
        drop(cached_timeout);
        let returned = pool
            .checkout(&ProxyTarget::Direct)
            .expect("returned for refresh");
        assert_eq!(returned.user_id, "u_cached");
        assert_eq!(
            returned.a_lt, None,
            "timed-out cached token must be cleared"
        );

        let mut fresh_timeout = make_protocol(&pool, make_guest("u_fresh", "a1:new"), false);
        fresh_timeout.handshake_messages("R1").await.unwrap();
        tokio::time::advance(HANDSHAKE_TIMEOUT).await;
        assert!(
            fresh_timeout
                .decode_message(&Message::Text(PING_FRAME.into()), "R1")
                .await
                .is_err()
        );
        drop(fresh_timeout);
        assert!(
            pool.checkout(&ProxyTarget::Direct).is_none(),
            "fresh guest timing out before join must be discarded"
        );

        // 2. Unlisted JOIN_ROOM rejection: cached refreshes token; fresh discards guest.
        for (cached, uid) in [(true, "u_join_cached"), (false, "u_join_fresh")] {
            let mut p = make_protocol(&pool, make_guest(uid, "a1:tok"), cached);
            let login = p.handshake_messages("R1").await.unwrap();
            let Message::Text(login_text) = &login[0] else {
                panic!("expected login frame");
            };
            let login_mid = serde_json::from_str::<Value>(login_text.as_str()).unwrap()["m"]
                .as_str()
                .unwrap()
                .to_owned();
            let login_ack =
                json!({"v": 1, "t": PKT_SIGNAL, "m": login_mid, "b": {"a": {"c": 0, "m": "ok"}}});
            let (_, outbound) = p
                .decode_message(&Message::Text(login_ack.to_string().into()), "R1")
                .await
                .unwrap()
                .into_parts();
            let Message::Text(join_text) = &outbound[0] else {
                panic!("expected join frame");
            };
            let join_mid = serde_json::from_str::<Value>(join_text.as_str()).unwrap()["m"]
                .as_str()
                .unwrap()
                .to_owned();
            let unlisted_err = json!({"v": 1, "t": PKT_SIGNAL, "m": join_mid, "b": {"a": {"c": 9999, "m": "denied"}}});
            assert!(
                p.decode_message(&Message::Text(unlisted_err.to_string().into()), "R1")
                    .await
                    .is_err()
            );
            drop(p);
            let pooled = pool.checkout(&ProxyTarget::Direct);
            if cached {
                let g = pooled.expect("cached guest returned for token refresh");
                assert_eq!(g.a_lt, None);
            } else {
                assert!(
                    pooled.is_none(),
                    "fresh guest rejected on join must be discarded"
                );
            }
        }

        // 3. SIG_KICK_OUT_ROOM discards guest even after joining.
        let mut kicked = make_protocol(&pool, make_guest("u_kicked", "a1:tok"), false);
        kicked.phase = RwpPhase::Joined;
        let kick_room = json!({
            "v": 1,
            "t": PKT_SIGNAL,
            "m": "srv_kick",
            "b": {"d": {"a": 0, "s": SIG_KICK_OUT_ROOM, "b": {"info": {"bizName": "room", "roomId": "R1", "roomType": "LIVE"}}}}
        });
        assert!(
            kicked
                .decode_message(&Message::Text(kick_room.to_string().into()), "R1")
                .await
                .is_err()
        );
        drop(kicked);
        assert!(
            pool.checkout(&ProxyTarget::Direct).is_none(),
            "room-kicked guest must be discarded"
        );

        // 4. Throttled LOGIN / JOIN_ROOM (2000022/2000023) and room-closed (9001)
        // keep a fresh guest and its token intact.
        for code in [ERR_THROTTLE_GLOBAL, ERR_THROTTLE_BIZ] {
            let mut p = make_protocol(&pool, make_guest("u_throttled", "a1:good"), false);
            let login = p.handshake_messages("R1").await.unwrap();
            let Message::Text(login_text) = &login[0] else {
                panic!("expected login frame");
            };
            let login_mid = serde_json::from_str::<Value>(login_text.as_str()).unwrap()["m"]
                .as_str()
                .unwrap()
                .to_owned();
            let throttled = json!({"v": 1, "t": PKT_SIGNAL, "m": login_mid, "b": {"a": {"c": code, "m": "throttled"}}});
            assert!(
                p.decode_message(&Message::Text(throttled.to_string().into()), "R1")
                    .await
                    .is_err()
            );
            drop(p);
            let kept = pool
                .checkout(&ProxyTarget::Direct)
                .expect("throttled login must keep guest");
            assert_eq!(kept.a_lt.as_deref(), Some("a1:good"));
        }

        let mut closed = make_protocol(&pool, make_guest("u_closed", "a1:good"), false);
        let login = closed.handshake_messages("R1").await.unwrap();
        let Message::Text(login_text) = &login[0] else {
            panic!("expected login frame");
        };
        let login_mid = serde_json::from_str::<Value>(login_text.as_str()).unwrap()["m"]
            .as_str()
            .unwrap()
            .to_owned();
        let login_ack =
            json!({"v": 1, "t": PKT_SIGNAL, "m": login_mid, "b": {"a": {"c": 0, "m": "ok"}}});
        let (_, outbound) = closed
            .decode_message(&Message::Text(login_ack.to_string().into()), "R1")
            .await
            .unwrap()
            .into_parts();
        let Message::Text(join_text) = &outbound[0] else {
            panic!("expected join frame");
        };
        let join_mid = serde_json::from_str::<Value>(join_text.as_str()).unwrap()["m"]
            .as_str()
            .unwrap()
            .to_owned();
        let room_closed = json!({"v": 1, "t": PKT_SIGNAL, "m": join_mid, "b": {"a": {"c": ERR_ROOM_CLOSED, "m": "房间已关闭"}}});
        let (items, _) = closed
            .decode_message(&Message::Text(room_closed.to_string().into()), "R1")
            .await
            .unwrap()
            .into_parts();
        assert!(matches!(
            items.as_slice(),
            [DanmuItem::Control(DanmuControlEvent::StreamClosed { .. })]
        ));
        drop(closed);
        let kept = pool
            .checkout(&ProxyTarget::Direct)
            .expect("room-closed join must keep guest");
        assert_eq!(kept.a_lt.as_deref(), Some("a1:good"));
    }

    #[tokio::test(start_paused = true)]
    async fn rwp_handshake_login_then_join_and_pong_sends_business_heartbeat() {
        let mut protocol = RedBookDanmuProtocol::new(ConnectionInputs::default());
        protocol.guest_pool = Arc::new(RwpGuestPool::default());
        protocol.guest = Some(RwpGuest {
            a1: "a1_test".to_owned(),
            web_session: "0300_test".to_owned(),
            user_id: "6700guestuid000000000001".to_owned(),
            device_id: "dev-uuid-1".to_owned(),
            a_lt: Some("a1:lt_secret".to_owned()),
            refresh_at: Instant::now() + Duration::from_secs(3600),
        });

        let handshake = protocol
            .handshake_messages("570575616977964038")
            .await
            .unwrap();
        let [Message::Text(login_text)] = handshake.as_slice() else {
            panic!("expected one LOGIN text frame");
        };
        let login_pkt: Value = serde_json::from_str(login_text.as_str()).unwrap();
        assert_eq!(login_pkt["t"], PKT_SIGNAL);
        assert_eq!(login_pkt["b"]["d"]["s"], SIG_LOGIN);
        assert_eq!(login_pkt["b"]["d"]["b"]["authInfo"]["authType"], "generic");
        assert_eq!(login_pkt["b"]["d"]["b"]["authInfo"]["sid"], "a1:lt_secret");
        assert_eq!(
            login_pkt["b"]["d"]["b"]["bizInfos"][0],
            json!({"bizName": "room", "serializeType": "json"})
        );
        let login_mid = login_pkt["m"].as_str().unwrap().to_owned();

        // Transport PONG before JOIN_ROOM completes does not emit business heartbeat,
        // and fails the connection if the handshake has stalled past HANDSHAKE_TIMEOUT.
        let (items, outbound) = protocol
            .decode_message(&Message::Text(PING_FRAME.into()), "570575616977964038")
            .await
            .unwrap()
            .into_parts();
        assert!(items.is_empty() && outbound.is_empty());
        tokio::time::advance(HANDSHAKE_TIMEOUT).await;
        assert!(
            protocol
                .decode_message(&Message::Text(PING_FRAME.into()), "570575616977964038")
                .await
                .is_err()
        );
        protocol.handshake_started_at = Some(Instant::now());

        // LOGIN ACK -> sends JOIN_ROOM.
        let login_ack = json!({
            "v": 1,
            "t": PKT_SIGNAL,
            "m": login_mid,
            "b": {"a": {"c": 0, "m": "success", "b": {"socketId": "sock#1"}}}
        });
        let (items, outbound) = protocol
            .decode_message(
                &Message::Text(login_ack.to_string().into()),
                "570575616977964038",
            )
            .await
            .unwrap()
            .into_parts();
        assert!(items.is_empty());
        let [Message::Text(join_text)] = outbound.as_slice() else {
            panic!("expected JOIN_ROOM frame after LOGIN ACK");
        };
        let join_pkt: Value = serde_json::from_str(join_text.as_str()).unwrap();
        assert_eq!(join_pkt["b"]["d"]["s"], SIG_JOIN_ROOM);
        assert_eq!(
            join_pkt["b"]["d"]["b"]["info"],
            json!({"bizName": "room", "roomId": "570575616977964038", "roomType": "LIVE"})
        );
        let join_mid = join_pkt["m"].as_str().unwrap().to_owned();

        // JOIN_ROOM ACK -> Joined.
        let join_ack = json!({
            "v": 1,
            "t": PKT_SIGNAL,
            "m": join_mid,
            "b": {"a": {"c": 0, "m": "success"}}
        });
        let (items, outbound) = protocol
            .decode_message(
                &Message::Text(join_ack.to_string().into()),
                "570575616977964038",
            )
            .await
            .unwrap()
            .into_parts();
        assert!(items.is_empty() && outbound.is_empty());
        assert_eq!(protocol.phase, RwpPhase::Joined);

        // Transport PONG while Joined emits Base64-encoded liveHeartBeat DATA frame.
        let (items, outbound) = protocol
            .decode_message(&Message::Text(PING_FRAME.into()), "570575616977964038")
            .await
            .unwrap()
            .into_parts();
        assert!(items.is_empty());
        let [Message::Text(hb_text)] = outbound.as_slice() else {
            panic!("expected liveHeartBeat DATA frame on PONG");
        };
        let hb_pkt: Value = serde_json::from_str(hb_text.as_str()).unwrap();
        assert_eq!(hb_pkt["t"], PKT_DATA);
        assert_eq!(hb_pkt["b"]["d"]["c"], "liveHeartBeat");
        assert_eq!(hb_pkt["b"]["d"]["s"], "rrmp.o.l");
        let b64_body = hb_pkt["b"]["d"]["b"].as_str().unwrap();
        let outer: Value = serde_json::from_slice(&B64.decode(b64_body).unwrap()).unwrap();
        assert_eq!(outer["roomId"], "570575616977964038");
        let inner: Value = serde_json::from_str(outer["customData"].as_str().unwrap()).unwrap();
        assert_eq!(inner["type"], "viewer_heart");
        assert_eq!(inner["profile"]["user_id"], "6700guestuid000000000001");

        // Server throttle ACK pauses business heartbeats across at least two 25s
        // heartbeat intervals (60s base cooldown), escalates to 120s on a consecutive
        // throttle, and resets after an unthrottled probe survives.
        let throttle_ack = json!({"v": 1, "t": PKT_DATA, "m": "hb1", "b": {"a": {"c": ERR_THROTTLE_GLOBAL, "m": "throttled"}}});
        let (_, outbound) = protocol
            .decode_message(
                &Message::Text(throttle_ack.to_string().into()),
                "570575616977964038",
            )
            .await
            .unwrap()
            .into_parts();
        assert!(outbound.is_empty());

        for _ in 0..2 {
            tokio::time::advance(Duration::from_secs(HEARTBEAT_INTERVAL_SECS)).await;
            let (_, outbound) = protocol
                .decode_message(&Message::Text(PING_FRAME.into()), "570575616977964038")
                .await
                .unwrap()
                .into_parts();
            assert!(
                outbound.is_empty(),
                "business heartbeat must stay paused through 25s and 50s ticks"
            );
        }

        // At 75s (>= 60s), a probe heartbeat is sent.
        tokio::time::advance(Duration::from_secs(HEARTBEAT_INTERVAL_SECS)).await;
        let (_, outbound) = protocol
            .decode_message(&Message::Text(PING_FRAME.into()), "570575616977964038")
            .await
            .unwrap()
            .into_parts();
        assert_eq!(outbound.len(), 1);

        // Throttling the probe escalates cooldown to 120s.
        let _ = protocol
            .decode_message(
                &Message::Text(throttle_ack.to_string().into()),
                "570575616977964038",
            )
            .await
            .unwrap();
        tokio::time::advance(Duration::from_secs(100)).await;
        let (_, outbound) = protocol
            .decode_message(&Message::Text(PING_FRAME.into()), "570575616977964038")
            .await
            .unwrap()
            .into_parts();
        assert!(
            outbound.is_empty(),
            "escalated 120s cooldown must still hold at 100s"
        );

        // After 120s, probe resumes and an unthrottled follow-up tick clears backoff.
        tokio::time::advance(Duration::from_secs(20)).await;
        let (_, outbound) = protocol
            .decode_message(&Message::Text(PING_FRAME.into()), "570575616977964038")
            .await
            .unwrap()
            .into_parts();
        assert_eq!(outbound.len(), 1);
        tokio::time::advance(Duration::from_secs(HEARTBEAT_INTERVAL_SECS)).await;
        let (_, outbound) = protocol
            .decode_message(&Message::Text(PING_FRAME.into()), "570575616977964038")
            .await
            .unwrap()
            .into_parts();
        assert_eq!(outbound.len(), 1);
        assert_eq!(protocol.consecutive_throttles, 0);
    }

    #[tokio::test]
    async fn room_closed_and_dismiss_emit_stream_closed_and_kick_forces_reconnect() {
        let mut protocol = RedBookDanmuProtocol::new(ConnectionInputs::default());
        protocol.phase = RwpPhase::AwaitingJoin {
            mid: "join1".to_owned(),
        };
        let closed_ack = json!({
            "v": 1,
            "t": PKT_SIGNAL,
            "m": "join1",
            "b": {"a": {"c": ERR_ROOM_CLOSED, "m": "房间已关闭"}}
        });
        let (items, _) = protocol
            .decode_message(&Message::Text(closed_ack.to_string().into()), "R1")
            .await
            .unwrap()
            .into_parts();
        assert!(matches!(
            items.as_slice(),
            [DanmuItem::Control(DanmuControlEvent::StreamClosed {
                message: Some(msg),
                action: Some(9001),
            })] if msg == "房间已关闭"
        ));

        // DISMISS_ROOM for another room is ignored; matching room emits StreamClosed.
        let other_dismiss = json!({
            "v": 1,
            "t": PKT_SIGNAL,
            "m": "srv1",
            "b": {"d": {"a": 0, "s": SIG_DISMISS_ROOM, "b": {"info": {"bizName": "room", "roomId": "OTHER", "roomType": "LIVE"}}}}
        });
        let (items, _) = protocol
            .decode_message(&Message::Text(other_dismiss.to_string().into()), "R1")
            .await
            .unwrap()
            .into_parts();
        assert!(items.is_empty());

        let dismiss = json!({
            "v": 1,
            "t": PKT_SIGNAL,
            "m": "srv2",
            "b": {"d": {"a": 0, "s": SIG_DISMISS_ROOM, "b": {"info": {"bizName": "room", "roomId": "R1", "roomType": "LIVE"}}}}
        });
        let (items, _) = protocol
            .decode_message(&Message::Text(dismiss.to_string().into()), "R1")
            .await
            .unwrap()
            .into_parts();
        assert!(matches!(
            items.as_slice(),
            [DanmuItem::Control(DanmuControlEvent::StreamClosed {
                action: Some(11),
                ..
            })]
        ));

        // KICK_OUT and NOT_IN_ROOM fail the connection so the runner reconnects.
        let kick = json!({
            "v": 1,
            "t": PKT_SIGNAL,
            "m": "srv3",
            "b": {"d": {"a": 0, "s": SIG_KICK_OUT, "b": {}}}
        });
        assert!(
            protocol
                .decode_message(&Message::Text(kick.to_string().into()), "R1")
                .await
                .is_err()
        );
        let not_in_room = json!({
            "v": 1,
            "t": PKT_DATA,
            "m": "hb2",
            "b": {"a": {"c": ERR_NOT_IN_ROOM, "m": "not in room"}}
        });
        assert!(
            protocol
                .decode_message(&Message::Text(not_in_room.to_string().into()), "R1")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn decodes_text_comment_v2_acks_and_deduplicates_across_reconnects() {
        let history = DanmuHistory::default();
        let mut protocol = RedBookDanmuProtocol::new(ConnectionInputs {
            history: history.clone(),
            ..ConnectionInputs::default()
        });

        let text_event = json!({
            "type": "text",
            "desc": "弹幕正文 [偷笑R]",
            "commentId": "7716876614426509780",
            "current_time": 1_796_725_350_400_i64,
            "profile": {
                "user_id": "5c08c56b0000000007012bcc",
                "nickname": "小红薯",
                "role": 2,
                "fans_group": {"fans_level": 5, "group_name": "铁粉"}
            },
            "atmosphere": {"text_color": "#FF8800"}
        });
        let frame = sync_frame("mid-1", ACK_IMMEDIATELY, "R1", "m1", &text_event);
        let (items, outbound) = protocol
            .decode_message(&frame, "R1")
            .await
            .unwrap()
            .into_parts();
        let [DanmuItem::Message(msg)] = items.as_slice() else {
            panic!("expected one chat message");
        };
        assert_eq!(msg.id, "7716876614426509780");
        assert_eq!(msg.user_id, "5c08c56b0000000007012bcc");
        assert_eq!(msg.username, "小红薯");
        assert_eq!(msg.content, "弹幕正文 [偷笑R]");
        assert_eq!(msg.rgb_color(), Some(0xFF8800));
        assert_eq!(msg.timestamp.as_millisecond(), 1_796_725_350_400);
        assert_eq!(msg.message_type, DanmuType::Chat);
        let meta = msg.metadata.as_ref().unwrap();
        assert_eq!(meta["role"], 2);
        assert_eq!(meta["fans_level"], 5);
        assert_eq!(meta["badge_name"], "铁粉");

        // SYNC ACK sent for a != 0.
        let [Message::Text(ack_text)] = outbound.as_slice() else {
            panic!("expected SYNC ACK");
        };
        let ack: Value = serde_json::from_str(ack_text.as_str()).unwrap();
        assert_eq!(
            ack,
            json!({"v": 1, "t": 4, "m": "mid-1", "b": {"a": {"c": 0, "m": "success"}}})
        );

        // Duplicate server_mid still ACKs but does not re-emit the message.
        let (items, outbound) = protocol
            .decode_message(&frame, "R1")
            .await
            .unwrap()
            .into_parts();
        assert!(items.is_empty());
        assert_eq!(outbound.len(), 1);

        // comment_v2 flattens TEXT + CAPSULE + IMAGE segments, including segments
        // that serialize explicit null sibling fields (`"text": null`).
        let v2_event = json!({
            "type": "comment_v2",
            "current_time": 1_796_725_351_000_i64,
            "data": {
                "live_msg_id": "v2-msg-1",
                "user_info": {"user_id": "u2", "nickname": "富文本"},
                "comments": [
                    {"type": "CAPSULE", "text": null, "capsule": {"capsule_text": "榜一"}},
                    {"type": "TEXT", "text": {"text": " 你好"}, "capsule": null},
                    {"type": "IMAGE", "text": null, "capsule": null, "image": {"icon": "https://example.invalid/e.png"}}
                ],
                "atmosphere": {"text_color": "#00CCFF"}
            }
        });
        let (items, outbound) = protocol
            .decode_message(&sync_frame("mid-2", ACK_NONE, "R1", "m2", &v2_event), "R1")
            .await
            .unwrap()
            .into_parts();
        assert!(outbound.is_empty());
        let [DanmuItem::Message(v2_msg)] = items.as_slice() else {
            panic!("expected comment_v2 message");
        };
        assert_eq!(v2_msg.content, "[榜一] 你好[image]");
        assert_eq!(v2_msg.rgb_color(), Some(0x00CCFF));

        // Image-only comment_v2 with `"text": null` must not be dropped.
        let v2_image_only = json!({
            "type": "comment_v2",
            "current_time": 1_796_725_352_000_i64,
            "data": {
                "live_msg_id": "v2-img-only",
                "user_info": {"user_id": "u3", "nickname": "表情党"},
                "comments": [
                    {"type": "IMAGE", "text": null, "image": {"icon": "https://example.invalid/sticker.png"}}
                ]
            }
        });
        let (items, _) = protocol
            .decode_message(
                &sync_frame("mid-2b", ACK_NONE, "R1", "m2b", &v2_image_only),
                "R1",
            )
            .await
            .unwrap()
            .into_parts();
        let [DanmuItem::Message(img_msg)] = items.as_slice() else {
            panic!("expected image-only comment_v2 message");
        };
        assert_eq!(img_msg.content, "[image]");

        // Another room's push on the same connection is ignored.
        let (items, _) = protocol
            .decode_message(
                &sync_frame("mid-3", ACK_NONE, "OTHER", "m3", &v2_event),
                "R1",
            )
            .await
            .unwrap()
            .into_parts();
        assert!(items.is_empty());

        // Reconnect with shared history drops re-delivered numeric commentId.
        let mut reconnected = RedBookDanmuProtocol::new(ConnectionInputs {
            history,
            ..ConnectionInputs::default()
        });
        let (items, _) = reconnected
            .decode_message(
                &sync_frame("mid-new", ACK_NONE, "R1", "m4", &text_event),
                "R1",
            )
            .await
            .unwrap()
            .into_parts();
        assert!(items.is_empty());
    }

    #[tokio::test]
    async fn records_gifts_across_dock_and_comment_handling_ooo_dock_only_reconnect_and_prices() {
        const LIVE_ROOM_ID: &str = "570597749328102057";
        const LIVE_ROOM_NUM: u64 = 570_597_749_328_102_057;
        const OTHER_ROOM_NUM: u64 = 570_597_749_328_102_999;

        #[expect(clippy::too_many_arguments, reason = "test fixture builder")]
        fn gift_payload(
            event_type: &str,
            room_id: u64,
            gift_id: u64,
            name: &str,
            coins: u64,
            gift_type: i64,
            count: u32,
            comb_count: u32,
            comb_key: &str,
            tx_id: &str,
        ) -> Value {
            let mut obj = json!({
                "type": event_type,
                "current_time": 1_798_020_194_613_i64,
                "send_user_info": {"id": "604c4332000000000101eb3d", "nick_name": "Alice"},
                "receive_user_info": {"id": "5c08c56b0000000007012bcc", "nick_name": "Host"},
                "base_gift_info": {
                    "id": gift_id,
                    "name": name,
                    "type": gift_type,
                    "coins": coins,
                },
                "gift_action_info": {
                    "gift_id": gift_id,
                    "count": count,
                    "comb_count": comb_count,
                    "comb_key": comb_key,
                    "transaction_id": tx_id,
                    "gift_extra_info": {
                        "send_time": "1798020194505",
                        "send_time_from_server": "1798020194567"
                    }
                }
            });
            if event_type == "gift_dock_and_effect" {
                // Wire format sends `room_info.id` as a 64-bit JSON integer.
                obj["room_info"] = json!({"id": room_id, "host_id": "5c08c56b0000000007012bcc"});
            }
            obj
        }

        let frames = vec![
            // Out-of-order 5-hit combo: dock 1, 2, 4, 3(OOO), 5 -> comment 5 (reusing tx1).
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                100,
                "大赏金币",
                1,
                0,
                1,
                1,
                "ck_ooo",
                "tx1",
            ),
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                100,
                "大赏金币",
                1,
                0,
                1,
                2,
                "ck_ooo",
                "tx2",
            ),
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                100,
                "大赏金币",
                1,
                0,
                1,
                4,
                "ck_ooo",
                "tx4",
            ),
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                100,
                "大赏金币",
                1,
                0,
                1,
                3,
                "ck_ooo",
                "tx3",
            ),
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                100,
                "大赏金币",
                1,
                0,
                1,
                5,
                "ck_ooo",
                "tx5",
            ),
            gift_payload(
                "gift_comment",
                LIVE_ROOM_NUM,
                100,
                "大赏金币",
                1,
                0,
                5,
                5,
                "ck_ooo",
                "tx1",
            ),
            // gift_comment arrives BEFORE gift_dock_and_effect for the same comb_key.
            gift_payload(
                "gift_comment",
                LIVE_ROOM_NUM,
                101,
                "美美花环",
                199,
                0,
                2,
                2,
                "ck_early_comment",
                "tx_e1",
            ),
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                101,
                "美美花环",
                199,
                0,
                2,
                2,
                "ck_early_comment",
                "tx_e1",
            ),
            // Dock-only gift (first-time fans badge never gets gift_comment).
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                200,
                "粉丝团灯牌",
                1,
                1,
                1,
                1,
                "ck_fans",
                "tx_f1",
            ),
            // Missed final dock recovered by gift_comment (across reconnect below).
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                300,
                "跑车",
                1999,
                0,
                1,
                1,
                "ck_reconn",
                "tx_r1",
            ),
            gift_payload(
                "gift_comment",
                LIVE_ROOM_NUM,
                300,
                "跑车",
                1999,
                0,
                3,
                3,
                "ck_reconn",
                "tx_r1",
            ),
            // Same display name "人气票": free (type=2, coins=0) vs paid (type=0, coins=1).
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                401,
                "人气票",
                0,
                2,
                3,
                3,
                "ck_free",
                "tx_fr",
            ),
            gift_payload(
                "gift_dock_and_effect",
                LIVE_ROOM_NUM,
                402,
                "人气票",
                1,
                0,
                2,
                2,
                "ck_paid",
                "tx_pd",
            ),
            // Dock event tagged with a different room_info.id is ignored.
            gift_payload(
                "gift_dock_and_effect",
                OTHER_ROOM_NUM,
                100,
                "大赏金币",
                1,
                0,
                1,
                1,
                "ck_other",
                "tx_o",
            ),
            // Legacy gift_settle is ignored.
            json!({"type": "gift_settle", "settle_info": {"count": 1}}),
        ];

        // Split across a reconnect right after the first hit of `ck_reconn`.
        let history = DanmuHistory::default();
        let mut recorded = Vec::new();
        for (chunk_idx, chunk) in frames.chunks(10).enumerate() {
            let mut protocol = RedBookDanmuProtocol::new(ConnectionInputs {
                history: history.clone(),
                ..ConnectionInputs::default()
            });
            for (idx, payload) in chunk.iter().enumerate() {
                let mid = format!("s-{chunk_idx}-{idx}");
                let (items, _) = protocol
                    .decode_message(
                        &sync_frame(&mid, ACK_NONE, LIVE_ROOM_ID, &mid, payload),
                        LIVE_ROOM_ID,
                    )
                    .await
                    .unwrap()
                    .into_parts();
                for item in items {
                    let DanmuItem::Message(msg) = item else {
                        panic!("expected gift message, got {item:?}");
                    };
                    assert_eq!(msg.message_type, DanmuType::Gift);
                    let meta = msg.metadata.unwrap();
                    recorded.push((
                        meta["gift_name"].as_str().unwrap().to_owned(),
                        meta["gift_count"].as_u64().unwrap(),
                        msg.gift_value.unwrap(),
                        msg.gift_value.unwrap().milli_yuan(),
                    ));
                }
            }
        }

        let coin = |coins| (GiftValue::new(coins, Coin::RedbookCoin), coins * 100);
        assert_eq!(
            recorded,
            vec![
                ("大赏金币".to_owned(), 1, coin(1).0, coin(1).1),
                ("大赏金币".to_owned(), 1, coin(1).0, coin(1).1),
                ("大赏金币".to_owned(), 2, coin(1).0, coin(1).1),
                ("大赏金币".to_owned(), 1, coin(1).0, coin(1).1),
                ("美美花环".to_owned(), 2, coin(199).0, coin(199).1),
                ("粉丝团灯牌".to_owned(), 1, coin(1).0, coin(1).1),
                ("跑车".to_owned(), 1, coin(1999).0, coin(1999).1),
                ("跑车".to_owned(), 2, coin(1999).0, coin(1999).1),
                ("人气票".to_owned(), 3, coin(0).0, 0),
                ("人气票".to_owned(), 2, coin(1).0, coin(1).1),
            ]
        );
    }

    /// Live integration check against an active RedBook room, including
    /// dropping once and reconnecting with the pooled guest session.
    /// Run with:
    ///   REDBOOK_LIVE_ROOM_ID=<room_id> cargo test -p platforms-parser redbook::danmu::tests::test_real_connection -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn test_real_connection() {
        use crate::danmaku::websocket::WebSocketDanmuProvider;
        use crate::danmaku::{ConnectionConfig, DanmuProvider};
        use crate::extractor::default::default_client;

        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .try_init();

        let room_id = std::env::var("REDBOOK_LIVE_ROOM_ID")
            .expect("set REDBOOK_LIVE_ROOM_ID to a live RedBook room id");
        let provider = WebSocketDanmuProvider::new(RedBookDanmu, default_client());
        let config = ConnectionConfig::default();

        // First connection activates a fresh guest and receives live messages.
        let mut items = provider
            .connect(&room_id, config.clone())
            .await
            .expect("initial connect");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let mut first_received = 0usize;
        while let Ok(Some(item)) = tokio::time::timeout_at(deadline, items.recv()).await {
            println!("[conn1] {item:?}");
            if matches!(item, DanmuItem::Message(_)) {
                first_received += 1;
                if first_received >= 3 {
                    break;
                }
            }
        }
        assert!(first_received > 0, "expected live items before disconnect");

        // Drop the connection and wait briefly for the spawned task to return
        // the guest to the idle pool.
        drop(items);
        let checkin_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while global_rwp_guest_pool().idle_count(&ProxyTarget::Direct) == 0 {
            assert!(
                tokio::time::Instant::now() < checkin_deadline,
                "expected dropped connection to return its guest to the pool"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Second connection checks out the pooled guest (zero HTTP auth calls)
        // and verifies live chat resumes.
        let mut items = provider.connect(&room_id, config).await.expect("reconnect");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let mut second_received = 0usize;
        while let Ok(Some(item)) = tokio::time::timeout_at(deadline, items.recv()).await {
            println!("[conn2] {item:?}");
            if matches!(item, DanmuItem::Message(_)) {
                second_received += 1;
                if second_received >= 3 {
                    break;
                }
            }
        }
        assert_eq!(
            global_rwp_guest_pool().idle_count(&ProxyTarget::Direct),
            0,
            "second connection should have checked out the pooled guest"
        );
        assert!(
            second_received > 0,
            "expected live items to resume after reconnecting with pooled guest"
        );
    }
}
