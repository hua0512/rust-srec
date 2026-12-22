//! Douyin (抖音) danmu provider.
//!
//! Implements danmu collection for the Douyin streaming platform using the generic
//! WebSocket provider with Protobuf protocol for message encoding/decoding.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use flate2::read::GzDecoder;
use md5::{Digest, Md5};
use prost::Message as ProstMessage;
use rand::seq::IndexedRandom;
use reqwest::Client;
use tokio_tungstenite::tungstenite::http::{HeaderMap, HeaderValue, header};
use tokio_tungstenite::tungstenite::protocol::Message;
use tracing::{debug, warn};
use url::Url;

use crate::danmaku::error::{DanmakuError, Result};
use crate::danmaku::websocket::{
    DanmuProtocol, DanmuProtocolFactory, DanmuProtocolOutput, MAX_DECOMPRESSED_FRAME_BYTES,
    WebSocketDanmuProvider, read_bounded, ws_headers_origin_ua,
};
use crate::danmaku::{DanmuControlEvent, DanmuHistory, DanmuItem, DanmuMessage};
use crate::extractor::default::{DEFAULT_UA, default_client};
use crate::extractor::platforms::douyin::apis::{LIVE_DOUYIN_URL, WEBCAST_IM_FETCH_URL};
use crate::extractor::platforms::douyin::douyin_proto::webcast::{data, im as proto};
use crate::extractor::platforms::douyin::generate_xbogus;
use crate::extractor::platforms::douyin::utils::{GlobalTtwidManager, browser_version};
use crate::extractor::utils::{capture_group_1_owned, has_cookie, merge_cookie_headers};

use super::URL_REGEX;

/// Fallback Douyin WebSocket endpoints used when `/webcast/im/fetch/` does not
/// supply a usable `push_server`.
const DOUYIN_WS_FALLBACK_URLS: &[&str] = &[
    "wss://webcast100-ws-web-lq.douyin.com/webcast/im/push/v2/",
    "wss://webcast100-ws-web-hl.douyin.com/webcast/im/push/v2/",
    "wss://webcast100-ws-web-lf.douyin.com/webcast/im/push/v2/",
];

const DOUYIN_REFERER: &str = "https://live.douyin.com/";
const VERSION_CODE: &str = "180800";
const WEBCAST_SDK_VERSION: &str = "1.0.15";
const UPDATE_VERSION_CODE: &str = "1.0.15";

const PAYLOAD_TYPE_MSG: &str = "msg";
const PAYLOAD_TYPE_RECONNECT: &str = "reconnect";
const PAYLOAD_TYPE_ACK: &str = "ack";
const PAYLOAD_TYPE_CLOSE: &str = "close";

/// `ControlMessage.action` value that ends the broadcast.
const CONTROL_ACTION_STREAM_ENDED: i64 = 3;

/// Gift prices are recorded in thousandths of a yuan, the unit Bilibili gifts
/// use and danmaku converters expect. Douyin sells 10 diamonds (抖币) per yuan.
const GIFT_PRICE_PER_DIAMOND: u64 = 100;

/// Heartbeat packet (`PushFrame { payload_type: "hb" }`).
const HEARTBEAT: &[u8] = b":\x02hb";
/// Default and minimum heartbeat interval in seconds.
const HEARTBEAT_INTERVAL_SECS: u64 = 10;
/// Upper clamp so a malformed server interval cannot disable heartbeats.
const MAX_HEARTBEAT_INTERVAL_SECS: u64 = 300;
/// Timeout for the best-effort `/webcast/im/fetch/` handshake request.
const IM_FETCH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Default)]
struct ImHandshake {
    push_server: Option<Url>,
    cursor: Option<String>,
    internal_ext: Option<String>,
    heartbeat_interval: Option<Duration>,
}

/// Douyin Protocol Implementation.
#[derive(Clone)]
pub struct DouyinDanmuProtocol {
    client: Client,
    /// Optional cookies supplied by the factory or caller.
    cookies: Option<String>,
    /// Fresh `ttwid` fetched for the current attempt when `cookies` omits one.
    ttwid: Option<String>,
    /// Numeric room ID supplied through connection extras (`id_str`), if any.
    room_id: Option<String>,
    /// Heartbeat interval for the current connection attempt.
    heartbeat_interval: Duration,
    history: DanmuHistory,
    #[cfg(test)]
    im_fetch_url: Option<String>,
}

impl Default for DouyinDanmuProtocol {
    fn default() -> Self {
        Self::from_parts(default_client(), None)
    }
}

impl DouyinDanmuProtocol {
    fn from_parts(client: Client, cookies: Option<String>) -> Self {
        Self {
            client,
            cookies,
            ttwid: None,
            room_id: None,
            heartbeat_interval: Duration::from_secs(HEARTBEAT_INTERVAL_SECS),
            history: DanmuHistory::default(),
            #[cfg(test)]
            im_fetch_url: None,
        }
    }

    /// Create a new DouyinDanmuProtocol instance.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a new DouyinDanmuProtocol with cookies.
    pub fn with_cookies(cookies: impl Into<String>) -> Self {
        Self::from_parts(default_client(), Some(cookies.into()))
    }

    #[cfg(test)]
    fn with_im_fetch_url(mut self, url: impl Into<String>) -> Self {
        self.im_fetch_url = Some(url.into());
        self
    }

    fn numeric_room_id(room_id: &str) -> bool {
        !room_id.is_empty() && room_id.bytes().all(|b| b.is_ascii_digit())
    }

    fn host_in_domain(host: &str, domain: &str) -> bool {
        let h = host.as_bytes();
        let d = domain.as_bytes();
        h.eq_ignore_ascii_case(d)
            || (h.len() > d.len()
                && h[h.len() - d.len() - 1] == b'.'
                && h[h.len() - d.len()..].eq_ignore_ascii_case(d))
    }

    fn validate_push_server_url(raw: &str) -> Option<Url> {
        let parsed = Url::parse(raw.trim()).ok()?;
        if parsed.scheme() != "wss"
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.fragment().is_some()
        {
            return None;
        }
        let host = parsed.host_str()?;
        let allowed = ["douyin.com", "amemv.com", "snssdk.com"]
            .into_iter()
            .any(|domain| Self::host_in_domain(host, domain));
        allowed.then_some(parsed)
    }

    fn clamp_heartbeat_interval(secs: i64) -> Option<Duration> {
        u64::try_from(secs)
            .ok()
            .filter(|&secs| secs > 0)
            .map(|secs| {
                Duration::from_secs(
                    secs.clamp(HEARTBEAT_INTERVAL_SECS, MAX_HEARTBEAT_INTERVAL_SECS),
                )
            })
    }

    /// Decodes a `Response` payload, transparently decompressing gzip frames.
    ///
    /// Valid protobuf wire bytes never begin with `0x1f` (wire type 7 is invalid),
    /// so gzip magic reliably distinguishes compressed payloads even when framing
    /// headers are omitted or mislabeled.
    fn decode_im_response(data: &[u8]) -> Result<proto::Response> {
        if data.starts_with(&[0x1f, 0x8b]) {
            let decompressed = read_bounded(
                GzDecoder::new(data),
                MAX_DECOMPRESSED_FRAME_BYTES,
                "Douyin gzip",
            )?;
            Ok(proto::Response::decode(decompressed.as_slice())?)
        } else {
            Ok(proto::Response::decode(data)?)
        }
    }

    async fn try_fetch_im_handshake(
        &self,
        room_id: &str,
        user_id: &str,
        cookie_header: Option<&str>,
    ) -> Result<ImHandshake> {
        #[cfg(test)]
        let endpoint = self.im_fetch_url.as_deref().unwrap_or(WEBCAST_IM_FETCH_URL);
        #[cfg(not(test))]
        let endpoint = WEBCAST_IM_FETCH_URL;

        let mut request = self
            .client
            .get(endpoint)
            .timeout(IM_FETCH_TIMEOUT)
            .header(reqwest::header::USER_AGENT, DEFAULT_UA)
            .header(reqwest::header::REFERER, DOUYIN_REFERER)
            .header(
                reqwest::header::ACCEPT,
                "application/protobuffer, application/octet-stream, */*",
            )
            .query(&[
                ("aid", "6383"),
                ("app_name", "douyin_web"),
                ("live_id", "1"),
                ("device_platform", "web"),
                ("language", "zh-CN"),
                ("browser_language", "zh-CN"),
                ("browser_platform", "Win32"),
                ("browser_name", "Chrome"),
                ("browser_version", browser_version()),
                ("room_id", room_id),
                ("resp_content_type", "protobuf"),
                ("did_rule", "3"),
                ("fetch_rule", "1"),
                ("endpoint", "live_pc"),
                ("support_wrds", "1"),
                ("user_unique_id", user_id),
                ("im_path", "/webcast/im/fetch/"),
                ("cursor", ""),
                ("internal_ext", ""),
                ("last_rtt", "0"),
                ("version_code", VERSION_CODE),
            ]);

        if let Some(cookies) = cookie_header
            && !cookies.is_empty()
            && let Ok(mut value) = reqwest::header::HeaderValue::from_str(cookies)
        {
            value.set_sensitive(true);
            request = request.header(reqwest::header::COOKIE, value);
        }

        let response = request
            .send()
            .await
            .map_err(|e| DanmakuError::connection(format!("im/fetch request: {e}")))?;
        if !response.status().is_success() {
            return Err(DanmakuError::connection(format!(
                "im/fetch HTTP {}",
                response.status()
            )));
        }
        if response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| {
                ct.as_bytes()
                    .windows(4)
                    .any(|w| w.eq_ignore_ascii_case(b"json"))
            })
        {
            return Err(DanmakuError::protocol("im/fetch returned JSON"));
        }

        let body = response
            .bytes()
            .await
            .map_err(|e| DanmakuError::connection(format!("im/fetch body: {e}")))?;
        if body.is_empty()
            || body.len() > MAX_DECOMPRESSED_FRAME_BYTES
            || matches!(body[0], b'{' | b'<')
        {
            return Err(DanmakuError::protocol(format!(
                "im/fetch returned unusable payload ({} bytes)",
                body.len()
            )));
        }

        let im_response = Self::decode_im_response(&body)?;
        let push_server = Self::validate_push_server_url(&im_response.push_server)
            .or_else(|| Self::validate_push_server_url(&im_response.push_server_v2));

        Ok(ImHandshake {
            push_server,
            cursor: (!im_response.cursor.is_empty()).then_some(im_response.cursor),
            internal_ext: (!im_response.internal_ext.is_empty())
                .then_some(im_response.internal_ext),
            heartbeat_interval: Self::clamp_heartbeat_interval(im_response.heartbeat_duration),
        })
    }

    /// Best-effort Web `/webcast/im/fetch/` handshake returning room-assigned
    /// `push_server`, `cursor`, `internal_ext`, and heartbeat cadence.
    async fn fetch_im_handshake(
        &self,
        room_id: &str,
        user_id: &str,
        cookie_header: Option<&str>,
    ) -> Option<ImHandshake> {
        match self
            .try_fetch_im_handshake(room_id, user_id, cookie_header)
            .await
        {
            Ok(handshake) => Some(handshake),
            Err(error) => {
                debug!(%error, "Douyin im/fetch handshake failed; falling back to default hosts");
                None
            }
        }
    }

    /// Computes lowercase ASCII hex MD5 of the webcast WebSocket signature input
    /// directly on the stack without intermediate string allocation.
    fn signature_md5_hex(room_id: &str, user_id: &str) -> [u8; 32] {
        const HEX: &[u8; 16] = b"0123456789abcdef";

        let mut hasher = Md5::new();
        for part in [
            "live_id=1,aid=6383,version_code=",
            VERSION_CODE,
            ",webcast_sdk_version=",
            WEBCAST_SDK_VERSION,
            ",room_id=",
            room_id,
            ",sub_room_id=,sub_channel_id=,did_rule=3,user_unique_id=",
            user_id,
            ",device_platform=web,device_type=,ac=,identity=audience",
        ] {
            hasher.update(part.as_bytes());
        }
        let digest = hasher.finalize();
        let mut hex = [0u8; 32];
        for (i, &byte) in digest.iter().enumerate() {
            hex[i * 2] = HEX[(byte >> 4) as usize];
            hex[i * 2 + 1] = HEX[(byte & 0x0f) as usize];
        }
        hex
    }

    /// Creates the WebSocket URL with all required parameters properly percent-encoded.
    fn build_websocket_url(
        room_id: &str,
        user_id: &str,
        handshake: Option<ImHandshake>,
    ) -> Result<String> {
        let (push_server, cursor, internal_ext) = match handshake {
            Some(h) => (h.push_server, h.cursor, h.internal_ext),
            None => (None, None, None),
        };

        let mut url = match push_server {
            Some(url) => url,
            None => {
                let mut rng = rand::rng();
                let fallback = DOUYIN_WS_FALLBACK_URLS
                    .choose(&mut rng)
                    .copied()
                    .unwrap_or(DOUYIN_WS_FALLBACK_URLS[0]);
                Url::parse(fallback).map_err(|e| {
                    DanmakuError::connection(format!("invalid Douyin WebSocket URL: {e}"))
                })?
            }
        };

        let md5_hash = Self::signature_md5_hex(room_id, user_id);
        let signature_bytes = generate_xbogus(&md5_hash, 1);
        let signature = std::str::from_utf8(&signature_bytes)
            .map_err(|e| DanmakuError::protocol(format!("non-ASCII xbogus signature: {e}")))?;

        {
            let mut query = url.query_pairs_mut();
            for (key, value) in [
                ("app_name", "douyin_web"),
                ("aid", "6383"),
                ("live_id", "1"),
                ("device_platform", "web"),
                ("compress", "gzip"),
                ("browser_language", "zh-CN"),
                ("browser_platform", "Win32"),
                ("browser_name", "Mozilla"),
                ("browser_version", browser_version()),
                ("enter_from", "web_live"),
                ("version_code", VERSION_CODE),
                ("webcast_sdk_version", WEBCAST_SDK_VERSION),
                ("update_version_code", UPDATE_VERSION_CODE),
                ("host", LIVE_DOUYIN_URL),
                ("did_rule", "3"),
                ("identity", "audience"),
                ("endpoint", "live_pc"),
                ("need_persist_msg_count", "15"),
                ("heartbeatDuration", "0"),
                ("room_id", room_id),
                ("user_unique_id", user_id),
            ] {
                query.append_pair(key, value);
            }
            if let Some(cursor) = cursor.as_deref() {
                query.append_pair("cursor", cursor);
            }
            if let Some(internal_ext) = internal_ext.as_deref() {
                query.append_pair("internal_ext", internal_ext);
            }
            query.append_pair("signature", signature);
        }

        Ok(url.into())
    }

    /// Generate a random user unique ID.
    fn generate_user_unique_id() -> String {
        const BASE: u64 = 7_300_000_000_000_000_000;
        const RANGE: u64 = 699_999_999_999_999_999;
        // `SystemTime` can be before UNIX_EPOCH on misconfigured systems; default to 0.
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        (BASE + (ts % RANGE)).to_string()
    }

    fn create_ack_packet(log_id: u64, internal_ext: Vec<u8>) -> Bytes {
        let ack_frame = proto::PushFrame {
            log_id,
            payload_type: PAYLOAD_TYPE_ACK.to_string(),
            payload: internal_ext,
            ..Default::default()
        };
        Bytes::from(ack_frame.encode_to_vec())
    }

    fn header_value<'a>(frame: &'a proto::PushFrame, key: &str) -> Option<&'a str> {
        frame
            .headers
            .iter()
            .find(|h| h.key == key)
            .map(|h| h.value.as_str())
    }

    /// Decodes a `PushFrame` from raw bytes, decompressing gzip payloads when present
    /// and returning `None` for control/non-message frames (such as `close` or `hb`).
    fn decode_push_frame(data: &[u8]) -> Result<(proto::PushFrame, Option<proto::Response>)> {
        let frame = proto::PushFrame::decode(data)?;
        if !matches!(
            frame.payload_type.as_str(),
            PAYLOAD_TYPE_MSG | PAYLOAD_TYPE_RECONNECT | ""
        ) || frame.payload.is_empty()
        {
            return Ok((frame, None));
        }

        let response = Self::decode_im_response(&frame.payload)?;
        Ok((frame, Some(response)))
    }

    /// Converts a Unix time in seconds or milliseconds. Douyin mixes the units
    /// within one field: `create_time` is in seconds on the message that ends a
    /// gift combo and in milliseconds on the others.
    fn timestamp_from_unix(time: i64) -> Option<jiff::Timestamp> {
        const FIRST_MILLIS: i64 = 100_000_000_000;
        match time {
            ..=0 => None,
            1..FIRST_MILLIS => jiff::Timestamp::from_second(time).ok(),
            _ => jiff::Timestamp::from_millisecond(time).ok(),
        }
    }

    /// Message ID and send time from the shared message header.
    fn common_parts(common: Option<&proto::Common>) -> (String, Option<jiff::Timestamp>) {
        common.map_or_else(Default::default, |common| {
            (
                common.msg_id.to_string(),
                Self::timestamp_from_unix(common.create_time),
            )
        })
    }

    fn user_parts(user: Option<data::User>) -> (String, String) {
        user.map_or_else(Default::default, |user| {
            (user.id.to_string(), user.nickname)
        })
    }

    fn parse_chat(payload: &[u8]) -> Result<DanmuItem> {
        let chat = proto::ChatMessage::decode(payload)?;
        let (msg_id, create_time) = Self::common_parts(chat.common.as_ref());
        let (user_id, username) = Self::user_parts(chat.user);
        let color = [chat.rtf_content_v2, chat.rtf_content]
            .into_iter()
            .flatten()
            .filter_map(|text| text.default_format)
            .map(|format| format.color)
            .find(|color| !color.is_empty())
            .unwrap_or_else(|| "#FFFFFF".to_string());
        let timestamp = Self::timestamp_from_unix(chat.event_time)
            .or(create_time)
            .unwrap_or_else(jiff::Timestamp::now);

        Ok(DanmuItem::Message(
            DanmuMessage::chat(msg_id, user_id, username, chat.content)
                .with_timestamp(timestamp)
                .with_color(color),
        ))
    }

    /// Number of gifts a message adds to those already recorded.
    ///
    /// `repeat_count` is the running total of the combo `group_id`. Recording
    /// only its growth keeps the total right when Douyin leaves out messages of
    /// a combo, including the last one, or sends one twice.
    fn new_gifts(&mut self, message: &proto::GiftMessage) -> u32 {
        let count = |count: i64| u32::try_from(count.max(1)).unwrap_or(u32::MAX);
        if message.group_id == 0 {
            return count(message.group_count);
        }
        let sender = message.user.as_ref().map_or(0, |user| user.id);
        self.history
            .advance_combo(sender, message.group_id, count(message.repeat_count))
    }

    fn parse_gift(&mut self, payload: &[u8]) -> Result<Option<DanmuItem>> {
        let mut message = proto::GiftMessage::decode(payload)?;
        let Some(gift) = message.gift.take() else {
            return Ok(None);
        };
        let count = self.new_gifts(&message);
        if count == 0 {
            return Ok(None);
        }
        let gift_id = if gift.id != 0 {
            gift.id
        } else {
            message.gift_id
        };
        let gift_name = if gift.name.is_empty() {
            format!("gift#{gift_id}")
        } else {
            gift.name
        };
        let diamonds = u64::try_from(gift.diamond_count).unwrap_or(0);
        let (msg_id, create_time) = Self::common_parts(message.common.as_ref());
        let (user_id, username) = Self::user_parts(message.user);

        Ok(Some(DanmuItem::Message(
            DanmuMessage::gift(msg_id, user_id, username, gift_name, count)
                .with_timestamp(create_time.unwrap_or_else(jiff::Timestamp::now))
                .with_metadata("gift_id", serde_json::json!(gift_id))
                .with_metadata("diamond_count", serde_json::json!(diamonds))
                .with_metadata(
                    "price",
                    serde_json::json!(diamonds * GIFT_PRICE_PER_DIAMOND),
                ),
        )))
    }

    fn parse_control(payload: &[u8]) -> Result<Option<DanmuItem>> {
        let control = proto::ControlMessage::decode(payload)?;
        if control.action != CONTROL_ACTION_STREAM_ENDED {
            return Ok(None);
        }
        let tips = control.tips.trim();
        Ok(Some(DanmuItem::Control(DanmuControlEvent::StreamClosed {
            message: (!tips.is_empty()).then(|| tips.to_owned()),
            action: u64::try_from(control.action).ok(),
        })))
    }

    /// Parses a list of messages from a `Response` into danmu items.
    fn parse_response_messages(&mut self, messages: &[proto::Message]) -> Vec<DanmuItem> {
        let mut items = Vec::new();
        for message in messages {
            let parsed = match message.method.as_str() {
                "WebcastChatMessage" => Self::parse_chat(&message.payload).map(Some),
                "WebcastGiftMessage" => self.parse_gift(&message.payload),
                "WebcastControlMessage" => Self::parse_control(&message.payload),
                _ => continue,
            };
            if message.msg_id != 0 && !self.history.insert_message(message.msg_id) {
                continue;
            }
            match parsed {
                Ok(item) => items.extend(item),
                Err(error) => {
                    debug!(%error, method = message.method, "Skipping malformed Douyin message");
                }
            }
        }
        items
    }
}

impl DanmuProtocolFactory for DouyinDanmuProtocol {
    type Protocol = Self;

    fn platform(&self) -> &str {
        "douyin"
    }

    fn supports_url(&self, url: &str) -> bool {
        URL_REGEX.is_match(url)
    }

    fn extract_room_id(&self, url: &str) -> Option<String> {
        capture_group_1_owned(&URL_REGEX, url)
    }

    fn create_protocol(&self) -> Self::Protocol {
        #[allow(unused_mut)]
        let mut proto = Self::from_parts(self.client.clone(), self.cookies.clone());
        #[cfg(test)]
        {
            proto.im_fetch_url = self.im_fetch_url.clone();
        }
        proto
    }
}

impl DanmuProtocol for DouyinDanmuProtocol {
    fn use_http_client(&mut self, client: Client) {
        self.client = client;
    }

    fn use_history(&mut self, history: DanmuHistory) {
        self.history = history;
    }

    fn cookies(&self) -> Option<String> {
        self.cookies.clone()
    }

    fn configure_connection(
        &mut self,
        cookies: Option<&str>,
        extras: Option<&HashMap<String, String>>,
    ) {
        if let Some(c) = cookies.map(str::trim).filter(|c| !c.is_empty()) {
            self.cookies = Some(c.to_string());
        }
        self.room_id = extras
            .and_then(|map| map.get("id_str"))
            .map(String::as_str)
            .map(str::trim)
            .filter(|id| Self::numeric_room_id(id))
            .map(str::to_owned);
        self.ttwid = None;
        self.heartbeat_interval = Duration::from_secs(HEARTBEAT_INTERVAL_SECS);
    }

    async fn websocket_url(&mut self, room_id: &str) -> Result<String> {
        let effective_room_id = self.room_id.as_deref().unwrap_or(room_id);
        self.heartbeat_interval = Duration::from_secs(HEARTBEAT_INTERVAL_SECS);
        self.ttwid = None;

        let fetched_ttwid_cookie = if self
            .cookies
            .as_deref()
            .is_some_and(|c| has_cookie(c, "ttwid"))
        {
            None
        } else {
            let ttwid = GlobalTtwidManager::ensure_global_ttwid(&self.client)
                .await
                .map_err(|e| DanmakuError::connection(format!("fetch Douyin ttwid: {e}")))?;
            let cookie = format!("ttwid={ttwid}");
            self.ttwid = Some(ttwid);
            Some(cookie)
        };

        let active_cookies =
            merge_cookie_headers(fetched_ttwid_cookie.as_deref(), self.cookies.as_deref());
        let user_id = Self::generate_user_unique_id();
        let handshake = self
            .fetch_im_handshake(effective_room_id, &user_id, active_cookies.as_deref())
            .await;
        if let Some(interval) = handshake.as_ref().and_then(|h| h.heartbeat_interval) {
            self.heartbeat_interval = interval;
        }

        Self::build_websocket_url(effective_room_id, &user_id, handshake)
    }

    fn headers(&self, _room_id: &str) -> HeaderMap {
        let mut headers = ws_headers_origin_ua(LIVE_DOUYIN_URL, DEFAULT_UA);
        // Caller cookies are merged over this by the connection runner, so a
        // user-provided ttwid still wins without duplicating the cookie.
        if let Some(ttwid) = self.ttwid.as_deref()
            && let Ok(mut value) = HeaderValue::from_str(&format!("ttwid={ttwid}"))
        {
            value.set_sensitive(true);
            headers.insert(header::COOKIE, value);
        }
        headers
    }

    async fn handshake_messages(&mut self, _room_id: &str) -> Result<Vec<Message>> {
        Ok(vec![])
    }

    fn heartbeat_message(&self) -> Option<Message> {
        Some(Message::Binary(Bytes::from_static(HEARTBEAT)))
    }

    fn heartbeat_interval(&self) -> Duration {
        self.heartbeat_interval
    }

    async fn decode_message(
        &mut self,
        message: &Message,
        _room_id: &str,
    ) -> Result<DanmuProtocolOutput> {
        let Message::Binary(data) = message else {
            if let Message::Text(text) = message {
                debug!("Received text message: {text}");
            }
            return Ok(DanmuProtocolOutput::default());
        };

        let (frame, response) = Self::decode_push_frame(data)?;
        let Some(response) = response else {
            if frame.payload_type == PAYLOAD_TYPE_CLOSE {
                let reason = Self::header_value(&frame, "close_reason").unwrap_or("");
                warn!(reason, "Douyin webcast socket closed by server");
                return Err(DanmakuError::connection(format!(
                    "Douyin webcast socket closed by server: {reason}"
                )));
            }
            return Ok(DanmuProtocolOutput::default());
        };

        let outbound =
            if response.need_ack && matches!(frame.payload_type.as_str(), PAYLOAD_TYPE_MSG | "") {
                let ack = Self::create_ack_packet(frame.log_id, response.internal_ext.into_bytes());
                vec![Message::Binary(ack)]
            } else {
                Vec::new()
            };

        Ok(DanmuProtocolOutput::new(
            self.parse_response_messages(&response.messages),
            outbound,
        ))
    }
}

/// Douyin danmu provider type alias.
pub type DouyinDanmuProvider = WebSocketDanmuProvider<DouyinDanmuProtocol>;

/// Creates a new Douyin danmu provider.
pub fn create_douyin_danmu_provider() -> DouyinDanmuProvider {
    WebSocketDanmuProvider::with_factory(DouyinDanmuProtocol::default())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::{Compression, write::GzEncoder};

    use crate::extractor::test_support::{Reply, serve_in_order};

    use super::*;

    /// Carries fields the schema leaves out (`common.room` and a malformed
    /// `background_image`), which must not cost the chat line.
    const CHAT_WIRE: &[u8] = &[
        0x0a, 7, 0x10, 1, 0x82, 1, 2, 8, 1, // common: msg_id=1, room.id=1
        0x12, 7, 8, 1, 0x1a, 3, b'b', b'o', b'b', // user: id=1, nickname=bob
        0x1a, 2, b'h', b'i', // content=hi
        0x28, 1, // background_image: a message field sent as a varint
    ];

    fn gzip_bytes(raw: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(raw).unwrap();
        encoder.finish().unwrap()
    }

    #[tokio::test]
    async fn decodes_gzipped_chat_with_undeclared_fields_and_acknowledges_it() {
        let response = proto::Response {
            messages: vec![proto::Message {
                method: "WebcastChatMessage".into(),
                payload: CHAT_WIRE.to_vec(),
                ..Default::default()
            }],
            internal_ext: "internal_src:dim|seq:7".into(),
            need_ack: true,
            ..Default::default()
        };
        let frame = proto::PushFrame {
            log_id: 42,
            payload_type: PAYLOAD_TYPE_MSG.into(),
            payload: gzip_bytes(&response.encode_to_vec()),
            ..Default::default()
        };
        let (items, outbound) = DouyinDanmuProtocol::default()
            .decode_message(&Message::Binary(frame.encode_to_vec().into()), "room")
            .await
            .unwrap()
            .into_parts();
        let [DanmuItem::Message(message)] = items.as_slice() else {
            panic!("expected one chat message");
        };
        assert_eq!(message.id, "1");
        assert_eq!(message.user_id, "1");
        assert_eq!(message.username, "bob");
        assert_eq!(message.content, "hi");
        let [Message::Binary(ack)] = outbound.as_slice() else {
            panic!("expected an acknowledgement");
        };
        let ack = proto::PushFrame::decode(ack.clone()).unwrap();
        assert_eq!(ack.log_id, 42);
        assert_eq!(ack.payload_type, PAYLOAD_TYPE_ACK);
        // Raw UTF-8 bytes of internal_ext, not a protobuf StringValue wrapper.
        assert_eq!(ack.payload, b"internal_src:dim|seq:7");
    }

    #[test]
    fn records_every_gift_of_a_combo_once_with_its_unit_price() {
        const MILLIS: i64 = 1_797_957_774_928;
        const SECONDS: i64 = 1_797_957_778;
        // (group_id, group_count, repeat_count, diamonds, create_time)
        let messages = [
            // The ending repeats the total, and can arrive twice.
            (1, 1, 1, 1, MILLIS),
            (1, 1, 2, 1, MILLIS),
            (1, 1, 2, 1, SECONDS),
            (1, 1, 2, 1, SECONDS),
            // A total that skips ahead covers messages Douyin left out.
            (2, 3, 7, 9, MILLIS),
            (1, 1, 5, 1, MILLIS),
            (2, 3, 10, 9, MILLIS),
            // Only the ending arrived.
            (3, 1, 4, 52, SECONDS),
            // An expensive gift is a combo of its own.
            (4, 1, 1, 3000, MILLIS),
            (0, 2, 2, 99, MILLIS),
            (0, 2, 2, 99, MILLIS),
        ]
        .into_iter()
        .zip(1..)
        .map(
            |((group_id, group_count, repeat_count, diamond_count, create_time), msg_id)| {
                proto::Message {
                    method: "WebcastGiftMessage".into(),
                    payload: proto::GiftMessage {
                        common: Some(proto::Common {
                            msg_id,
                            create_time,
                        }),
                        group_id,
                        group_count,
                        repeat_count,
                        gift: Some(data::GiftStruct {
                            diamond_count,
                            ..Default::default()
                        }),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                    msg_id,
                }
            },
        )
        .collect::<Vec<_>>();

        // The link drops in the middle of the first combo.
        let history = DanmuHistory::default();
        let recorded = messages
            .chunks(4)
            .flat_map(|messages| {
                let mut protocol = DouyinDanmuProtocol::default();
                protocol.use_history(history.clone());
                protocol.parse_response_messages(messages)
            })
            .map(|item| {
                let DanmuItem::Message(message) = item else {
                    panic!("expected a gift, got {item:?}");
                };
                let metadata = message.metadata.unwrap();
                (
                    message.id,
                    metadata["gift_count"].as_u64().unwrap(),
                    metadata["price"].as_u64().unwrap(),
                    message.timestamp.as_second(),
                )
            })
            .collect::<Vec<_>>();
        let sent = MILLIS / 1000;
        assert_eq!(
            recorded,
            [
                ("1".into(), 1, 100, sent),
                ("2".into(), 1, 100, sent),
                ("5".into(), 7, 900, sent),
                ("6".into(), 3, 100, sent),
                ("7".into(), 3, 900, sent),
                ("8".into(), 4, 5_200, SECONDS),
                ("9".into(), 1, 300_000, sent),
                ("10".into(), 2, 9_900, sent),
                ("11".into(), 2, 9_900, sent),
            ]
        );
    }

    #[tokio::test]
    async fn handles_uncompressed_mislabeled_non_msg_and_close_frames() {
        let mut protocol = DouyinDanmuProtocol::default();
        let response = proto::Response {
            messages: vec![proto::Message {
                method: "WebcastChatMessage".into(),
                payload: CHAT_WIRE.to_vec(),
                msg_id: 101,
            }],
            need_ack: false,
            ..Default::default()
        };

        // Plain uncompressed protobuf bytes even when compress_type is mislabeled as gzip.
        let mislabeled = proto::PushFrame {
            log_id: 1,
            headers: vec![proto::PushHeader {
                key: "compress_type".into(),
                value: "gzip".into(),
            }],
            payload_type: PAYLOAD_TYPE_MSG.into(),
            payload: response.encode_to_vec(),
        };
        let (items, outbound) = protocol
            .decode_message(&Message::Binary(mislabeled.encode_to_vec().into()), "room")
            .await
            .unwrap()
            .into_parts();
        assert_eq!(items.len(), 1);
        assert!(outbound.is_empty());

        // Re-delivery with the same msg_id is dropped.
        let redelivery = protocol
            .decode_message(&Message::Binary(mislabeled.encode_to_vec().into()), "room")
            .await
            .unwrap()
            .into_parts()
            .0;
        assert!(redelivery.is_empty());

        // Non-message control frames (with non-empty invalid protobuf bytes to exercise the
        // payload_type guard) and empty msg payloads are ignored cleanly.
        for frame in [
            proto::PushFrame {
                payload_type: "hb".into(),
                payload: vec![0xff, 0xff],
                ..Default::default()
            },
            proto::PushFrame {
                payload_type: PAYLOAD_TYPE_MSG.into(),
                payload: Vec::new(),
                ..Default::default()
            },
        ] {
            let (items, outbound) = protocol
                .decode_message(&Message::Binary(frame.encode_to_vec().into()), "room")
                .await
                .unwrap()
                .into_parts();
            assert!(items.is_empty());
            assert!(outbound.is_empty());
        }

        // Server close PushFrame triggers a connection error so the runner reconnects.
        let close = proto::PushFrame {
            payload_type: PAYLOAD_TYPE_CLOSE.into(),
            headers: vec![proto::PushHeader {
                key: "close_reason".into(),
                value: "kicked".into(),
            }],
            ..Default::default()
        };
        let err = protocol
            .decode_message(&Message::Binary(close.encode_to_vec().into()), "room")
            .await
            .unwrap_err();
        assert!(
            matches!(err, DanmakuError::Connection(ref msg) if msg.contains("kicked")),
            "err={err:?}"
        );
    }

    #[tokio::test]
    async fn im_fetch_handshake_supplies_push_server_cursor_heartbeat_and_encodes_query() {
        let im_resp = proto::Response {
            cursor: "t-123+4/5".into(),
            internal_ext: "internal_src:dim|seq=1+2".into(),
            heartbeat_duration: 15,
            push_server: "wss://webcast100-ws-web-lf.douyin.com/webcast/im/push/v2/".into(),
            ..Default::default()
        };
        let (base, captured) = serve_in_order(vec![Reply::bytes(
            "200 OK",
            "application/protobuffer",
            im_resp.encode_to_vec(),
        )])
        .await;

        let mut protocol = DouyinDanmuProtocol::default().with_im_fetch_url(base);
        let extras = HashMap::from([("id_str".to_string(), "7717367058983389971".to_string())]);
        protocol.configure_connection(Some("ttwid=caller_ttwid; foo=bar"), Some(&extras));

        let ws_url =
            tokio::time::timeout(Duration::from_secs(5), protocol.websocket_url("cc520qaq"))
                .await
                .expect("local im/fetch timed out")
                .unwrap();

        assert_eq!(protocol.heartbeat_interval(), Duration::from_secs(15));
        // Caller already supplied ttwid, so headers() must not synthesize a duplicate Cookie.
        assert!(protocol.headers("cc520qaq").get(header::COOKIE).is_none());

        let parsed = Url::parse(&ws_url).unwrap();
        assert_eq!(parsed.scheme(), "wss");
        assert_eq!(parsed.host_str(), Some("webcast100-ws-web-lf.douyin.com"));
        assert_eq!(parsed.path(), "/webcast/im/push/v2/");
        // Raw '+' in query values would be decoded as spaces by the server.
        assert!(!parsed.query().unwrap().contains('+'));

        let query: HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(query["room_id"], "7717367058983389971");
        assert_eq!(query["host"], LIVE_DOUYIN_URL);
        assert_eq!(query["cursor"], "t-123+4/5");
        assert_eq!(query["internal_ext"], "internal_src:dim|seq=1+2");
        assert_eq!(query["signature"].len(), 16);

        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert!(
            reqs[0]
                .to_ascii_lowercase()
                .contains("cookie: ttwid=caller_ttwid; foo=bar")
        );
        assert!(reqs[0].contains("room_id=7717367058983389971"));
    }

    #[tokio::test]
    async fn im_fetch_clamps_heartbeat_and_falls_back_on_untrusted_or_json_responses() {
        let untrusted = proto::Response {
            heartbeat_duration: -1,
            push_server: "wss://evil.example.com/webcast/im/push/v2/".into(),
            push_server_v2: "ws://webcast100-ws-web-hl.douyin.com/webcast/im/push/v2/".into(),
            ..Default::default()
        };
        let (base, _) = serve_in_order(vec![
            Reply::bytes(
                "200 OK",
                "application/protobuffer",
                untrusted.encode_to_vec(),
            ),
            Reply::json("200 OK", r#"{"data":[],"status_code":0}"#),
        ])
        .await;

        let mut protocol =
            DouyinDanmuProtocol::with_cookies("ttwid=caller_ttwid").with_im_fetch_url(base);

        for case in ["untrusted_push_server_and_negative_hb", "json_fallback"] {
            let ws_url = tokio::time::timeout(
                Duration::from_secs(5),
                protocol.websocket_url("7717367058983389971"),
            )
            .await
            .expect("local im/fetch timed out")
            .unwrap();

            assert_eq!(
                protocol.heartbeat_interval(),
                Duration::from_secs(HEARTBEAT_INTERVAL_SECS),
                "{case}"
            );
            assert!(
                DOUYIN_WS_FALLBACK_URLS
                    .iter()
                    .any(|prefix| ws_url.starts_with(prefix)),
                "{case}: expected fallback URL, got {ws_url}"
            );
            let parsed = Url::parse(&ws_url).unwrap();
            let query: HashMap<_, _> = parsed.query_pairs().into_owned().collect();
            assert_eq!(query["room_id"], "7717367058983389971", "{case}");
            assert!(!query.contains_key("cursor"), "{case}");
        }

        assert_eq!(DouyinDanmuProtocol::clamp_heartbeat_interval(0), None);
        assert_eq!(
            DouyinDanmuProtocol::clamp_heartbeat_interval(5),
            Some(Duration::from_secs(HEARTBEAT_INTERVAL_SECS))
        );
        assert_eq!(
            DouyinDanmuProtocol::clamp_heartbeat_interval(9999),
            Some(Duration::from_secs(MAX_HEARTBEAT_INTERVAL_SECS))
        );
    }

    /// Real integration test - connects to an actual Douyin live room.
    ///
    /// Set `DOUYIN_LIVE_URL` (e.g. `https://live.douyin.com/<web_rid>`) or `DOUYIN_ROOM_ID`
    /// and run with:
    /// `cargo test --locked -p platforms-parser --lib douyin::danmu::tests::test_real_connection -- --ignored --nocapture`
    #[tokio::test]
    #[ignore] // Requires network access and a live room
    async fn test_real_connection() {
        use futures::{SinkExt, StreamExt};
        use tokio_tungstenite::connect_async;
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;

        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .try_init();

        let room_id = if let Ok(url) = std::env::var("DOUYIN_LIVE_URL") {
            use crate::extractor::platform_extractor::PlatformExtractor;
            use crate::extractor::platforms::douyin::Douyin;

            let media = Douyin::new(url, default_client(), None, None)
                .extract()
                .await
                .expect("Failed to extract Douyin room");
            println!(
                "Extracted room: title={:?}, artist={:?}, is_live={}, extras={:?}",
                media.title, media.artist, media.is_live, media.extras
            );
            assert!(media.is_live, "Room is not currently live");
            media
                .extras
                .as_ref()
                .and_then(|e| e.get("id_str"))
                .cloned()
                .expect("Extracted live room missing id_str")
        } else {
            std::env::var("DOUYIN_ROOM_ID").unwrap_or_else(|_| "7592278867031231283".to_string())
        };

        let mut protocol = DouyinDanmuProtocol::default();
        let ws_url = protocol
            .websocket_url(&room_id)
            .await
            .expect("Failed to generate WebSocket URL");
        println!(
            "Connecting to: {ws_url}\nHeartbeat interval: {:?}",
            protocol.heartbeat_interval()
        );

        let mut request = ws_url
            .into_client_request()
            .expect("Failed to build request");
        for (name, value) in protocol.headers(&room_id) {
            if let Some(name) = name {
                request.headers_mut().insert(name, value);
            }
        }

        let (mut ws_stream, response) = connect_async(request).await.expect("Failed to connect");
        println!("Connected! Response: {:?}", response.status());

        let mut frame_count = 0usize;
        let mut ack_count = 0usize;
        let mut chat_count = 0usize;
        let max_frames = 10usize;
        let timeout = Duration::from_secs(30);

        let result = tokio::time::timeout(timeout, async {
            while let Some(msg_result) = ws_stream.next().await {
                match msg_result {
                    Ok(msg) => {
                        let output = protocol
                            .decode_message(&msg, &room_id)
                            .await
                            .expect("Failed to decode Douyin WS message");
                        let (items, outbound) = output.into_parts();
                        for frame in outbound {
                            ws_stream.send(frame).await.expect("Failed to send ACK");
                            ack_count += 1;
                        }
                        for item in items {
                            match item {
                                DanmuItem::Message(danmu) => {
                                    chat_count += 1;
                                    println!(
                                        "    [{}] {}: {}",
                                        danmu.timestamp, danmu.username, danmu.content
                                    );
                                }
                                DanmuItem::Control(control) => {
                                    println!("    [control] {control:?}");
                                }
                                DanmuItem::Established => println!("    [established]"),
                            }
                        }
                        if matches!(msg, Message::Binary(_)) {
                            frame_count += 1;
                            if frame_count >= max_frames {
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        println!("Error receiving message: {e}");
                        break;
                    }
                }
            }
        })
        .await;

        println!("Result={result:?}, frames={frame_count}, acks={ack_count}, chats={chat_count}");
        assert!(
            frame_count > 0,
            "Should have received at least one binary frame"
        );
    }
}
