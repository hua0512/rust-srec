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

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use reqwest::Client;
use reqwest::header::{ACCEPT, COOKIE, HeaderMap, HeaderValue, ORIGIN, REFERER, USER_AGENT};
use rustc_hash::FxHashSet;
use serde::Deserialize;
use serde_json::{Value, json};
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

use super::URL_REGEX;
use super::guest::{self, WEB_ACTIVATE_URL, WEB_ORIGIN, WEB_REFERER};
use super::metadata::{
    canonical_short_link_key, parse_normalized_url, parse_room_from_url, valid_room_id,
};
use super::rate_limit::global_short_link_cache;
use super::signing;

const RWP_WS_URL: &str = "wss://apppush-rws.xiaohongshu.com/rwp";
const CELESTIAL_LT_URL: &str = "https://edith.xiaohongshu.com/api/sns/web/v1/celestial/lt";
const HEARTBEAT_INTERVAL_SECS: u64 = 25;
const AUTH_TIMEOUT: Duration = Duration::from_secs(15);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const THROTTLE_COOLDOWN: Duration = Duration::from_secs(15);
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

/// Guest RWP session credentials. Holds `a_lt`, so it deliberately does not
/// implement `Debug`.
struct RwpAuth {
    user_id: String,
    device_id: String,
    a_lt: String,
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
}

/// RedBook chat.
pub(crate) struct RedBookDanmu;

/// Task-owned RedBook RWP WebSocket protocol state.
pub(crate) struct RedBookDanmuProtocol {
    client: Client,
    history: DanmuHistory,
    auth: Option<RwpAuth>,
    phase: RwpPhase,
    handshake_started_at: Option<Instant>,
    seen_server_mids: BoundedStringSet,
    biz_heartbeat_cooldown_until: Option<Instant>,
    #[cfg(test)]
    activate_url_override: Option<String>,
    #[cfg(test)]
    celestial_lt_url_override: Option<String>,
}

impl RedBookDanmuProtocol {
    fn new(connection: ConnectionInputs) -> Self {
        Self {
            client: connection.client,
            history: connection.history,
            auth: None,
            phase: RwpPhase::Disconnected,
            handshake_started_at: None,
            seen_server_mids: BoundedStringSet::new(SERVER_MID_CAPACITY),
            biz_heartbeat_cooldown_until: None,
            #[cfg(test)]
            activate_url_override: None,
            #[cfg(test)]
            celestial_lt_url_override: None,
        }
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

    async fn fetch_rwp_auth(&self) -> Result<RwpAuth> {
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

        let creds = guest::activate_web_guest_direct(&self.client, activate_url, AUTH_TIMEOUT)
            .await
            .map_err(|e| DanmakuError::connection(format!("RedBook guest activate: {e}")))?;
        let user_id = creds.user_id.filter(|u| !u.is_empty()).ok_or_else(|| {
            DanmakuError::connection("RedBook Web guest activation returned no user_id")
        })?;
        let device_id = Uuid::new_v4().to_string();
        let a_lt = self
            .fetch_celestial_lt(lt_url, &creds.a1, &creds.web_session, &device_id)
            .await?;
        Ok(RwpAuth {
            user_id,
            device_id,
            a_lt,
        })
    }

    async fn fetch_celestial_lt(
        &self,
        lt_url: &str,
        a1: &str,
        web_session: &str,
        device_id: &str,
    ) -> Result<String> {
        let url = reqwest::Url::parse(lt_url)
            .map_err(|e| DanmakuError::connection(format!("invalid celestial/lt URL: {e}")))?;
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
        let mut cookie = HeaderValue::from_str(&format!("web_session={web_session}"))
            .map_err(|e| DanmakuError::connection(format!("invalid guest cookie: {e}")))?;
        cookie.set_sensitive(true);
        headers.insert(COOKIE, cookie);
        // Omitting `c_device_id` makes the gateway reject with HTTP 503.
        headers.insert(
            "c_device_id",
            HeaderValue::from_str(device_id)
                .map_err(|e| DanmakuError::connection(format!("invalid device_id header: {e}")))?,
        );
        headers.insert(
            "X-s",
            HeaderValue::from_str(&xs)
                .map_err(|e| DanmakuError::connection(format!("invalid X-s header: {e}")))?,
        );
        headers.insert(
            "X-t",
            HeaderValue::from_str(&xt.to_string())
                .map_err(|e| DanmakuError::connection(format!("invalid X-t header: {e}")))?,
        );

        let response = self
            .client
            .get(url)
            .timeout(AUTH_TIMEOUT)
            .headers(headers)
            .send()
            .await
            .map_err(|e| DanmakuError::connection(format!("RedBook celestial/lt request: {e}")))?;
        let status = response.status();
        if !status.is_success() {
            return Err(DanmakuError::connection(format!(
                "RedBook celestial/lt HTTP {status}"
            )));
        }
        let parsed: CelestialLtResponse = response
            .json()
            .await
            .map_err(|e| DanmakuError::protocol(format!("RedBook celestial/lt JSON: {e}")))?;
        let a_lt = parsed
            .data
            .and_then(|d| d.a_lt)
            .filter(|token| !token.is_empty());
        if !parsed.success {
            return Err(DanmakuError::connection(format!(
                "RedBook celestial/lt failed (code: {:?})",
                parsed.code
            )));
        }
        a_lt.ok_or_else(|| DanmakuError::connection("RedBook celestial/lt returned no token"))
    }

    fn build_login_frame(auth: &RwpAuth, mid: &str) -> Result<Message> {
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
                            "sid": auth.a_lt,
                            "uid": auth.user_id,
                            "domain": "red",
                        },
                        "deviceInfo": {
                            "deviceId": auth.device_id,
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
                .unwrap_or("")
                .to_ascii_uppercase();
            if kind == "TEXT" || seg.get("text").is_some() {
                match seg.get("text") {
                    Some(Value::Object(obj)) => {
                        if let Some(text) = obj.get("text").and_then(Value::as_str) {
                            out.push_str(text);
                        }
                    }
                    Some(Value::String(text)) => out.push_str(text),
                    _ => {}
                }
            } else if kind == "CAPSULE" || seg.get("capsule").is_some() {
                if let Some(text) = seg
                    .pointer("/capsule/capsule_text")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    out.push('[');
                    out.push_str(text);
                    out.push(']');
                }
            } else if kind == "IMAGE" || seg.get("image").is_some() {
                out.push_str("[image]");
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
        // and paid gifts sharing the same display name under different IDs.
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
                        debug!(room_id, "RedBook RWP joined room");
                        return Ok(DanmuProtocolOutput::default());
                    }
                    if code == ERR_ROOM_CLOSED {
                        return Ok(vec![DanmuItem::Control(DanmuControlEvent::StreamClosed {
                            message: reason.or_else(|| Some("房间已关闭".to_owned())),
                            action: Some(ERR_ROOM_CLOSED as u64),
                        })]
                        .into());
                    }
                    return Err(DanmakuError::connection(format!(
                        "RedBook RWP join room rejected (code {code})"
                    )));
                }
                _ => {
                    if Self::is_throttle_code(code) {
                        self.biz_heartbeat_cooldown_until =
                            Some(Instant::now() + THROTTLE_COOLDOWN);
                        debug!(
                            room_id,
                            code, "RedBook RWP throttled signal; pausing upstream heartbeats"
                        );
                    } else if Self::is_reauth_code(code) {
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
                    return Ok(vec![DanmuItem::Control(DanmuControlEvent::StreamClosed {
                        message: Some("直播间已关播".to_owned()),
                        action: Some(SIG_DISMISS_ROOM as u64),
                    })]
                    .into());
                }
                SIG_KICK_OUT_ROOM if matches_room => {
                    return Err(DanmakuError::connection("RedBook RWP kicked out of room"));
                }
                SIG_KICK_OUT => {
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
            self.biz_heartbeat_cooldown_until = Some(Instant::now() + THROTTLE_COOLDOWN);
            debug!(
                room_id,
                code, "RedBook RWP throttled heartbeat; pausing upstream heartbeats"
            );
            return Ok(DanmuProtocolOutput::default());
        }
        if Self::is_reauth_code(code) {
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
        self.phase = RwpPhase::Disconnected;
        self.handshake_started_at = None;
        self.biz_heartbeat_cooldown_until = None;
        self.auth = Some(self.fetch_rwp_auth().await?);
        Ok(RWP_WS_URL.to_owned())
    }

    fn headers(&self, _room_id: &str) -> WsHeaderMap {
        ws_headers_origin_ua(WEB_ORIGIN, DEFAULT_UA)
    }

    async fn handshake_messages(&mut self, _room_id: &str) -> Result<Vec<Message>> {
        let auth = self
            .auth
            .as_ref()
            .ok_or_else(|| DanmakuError::protocol("RedBook RWP auth not initialized"))?;
        let mid = Self::gen_mid();
        let login = Self::build_login_frame(auth, &mid)?;
        self.phase = RwpPhase::AwaitingLogin { mid };
        self.handshake_started_at = Some(Instant::now());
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
                        let cooling_down = self
                            .biz_heartbeat_cooldown_until
                            .is_some_and(|until| Instant::now() < until);
                        if !cooling_down && let Some(auth) = &self.auth {
                            let hb = Self::build_live_heartbeat_frame(room_id, &auth.user_id)?;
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

        let mut protocol = RedBookDanmuProtocol::new(ConnectionInputs {
            cookies: Some("web_session=user_secret_cookie".to_owned()),
            ..ConnectionInputs::default()
        });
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

        // Rejects missing user_id from activate and HTTP 503 from celestial/lt.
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
    async fn rwp_handshake_login_then_join_and_pong_sends_business_heartbeat() {
        let mut protocol = RedBookDanmuProtocol::new(ConnectionInputs::default());
        protocol.auth = Some(RwpAuth {
            user_id: "6700guestuid000000000001".to_owned(),
            device_id: "dev-uuid-1".to_owned(),
            a_lt: "a1:lt_secret".to_owned(),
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
        protocol.handshake_started_at = Some(Instant::now() - HANDSHAKE_TIMEOUT);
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

        // Server throttle ACK pauses business heartbeats without dropping the socket.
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
        let (_, outbound) = protocol
            .decode_message(&Message::Text(PING_FRAME.into()), "570575616977964038")
            .await
            .unwrap()
            .into_parts();
        assert!(outbound.is_empty(), "business heartbeat should cool down");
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

        // comment_v2 flattens TEXT + CAPSULE + IMAGE segments.
        let v2_event = json!({
            "type": "comment_v2",
            "current_time": 1_796_725_351_000_i64,
            "data": {
                "live_msg_id": "v2-msg-1",
                "user_info": {"user_id": "u2", "nickname": "富文本"},
                "comments": [
                    {"type": "CAPSULE", "capsule": {"capsule_text": "榜一"}},
                    {"type": "TEXT", "text": {"text": " 你好"}},
                    {"type": "IMAGE", "image": {"icon": "https://example.invalid/e.png"}}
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

    /// Live integration check against an active RedBook room.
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
        let mut items = provider
            .connect(&room_id, ConnectionConfig::default())
            .await
            .expect("connect");

        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let mut received = 0usize;
        while let Ok(Some(item)) = tokio::time::timeout_at(deadline, items.recv()).await {
            println!("{item:?}");
            received += 1;
            if received >= 10 {
                break;
            }
        }
        assert!(received > 0, "expected at least one danmu item");
    }
}
