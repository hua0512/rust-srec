//! Bigo Live guest WebSocket danmu provider.
//!
//! Protocol (receive-only guest):
//! 1. POST getWebSocketLink → uidToken / userId / deviceId
//! 2. WSS connect; server challenge (eid 256) → MD5-signed 79108 + LOGIN 512279
//! 3. LOGIN res 200 → enter room (1304) with studio roomId
//! 4. NORMAL_TEXT 2584: tag 1/2 chat, tag 6 gift
//! 5. Ping 791 every ~10s

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use md5::{Digest, Md5};
use reqwest::Client;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::http::HeaderMap;
use tokio_tungstenite::tungstenite::protocol::Message;
use tracing::debug;

use crate::danmaku::websocket::ws_headers_origin_ua;
use crate::danmaku::websocket::{DanmuProtocol, DanmuProtocolFactory, DanmuProtocolOutput};
use crate::danmaku::{Coin, DanmakuError, DanmuItem, DanmuMessage, GiftValue, Result};
use crate::digest_to_hex;
use crate::extractor::default::{DEFAULT_UA, default_client};
use crate::extractor::platforms::bigo::URL_REGEX;
use crate::extractor::platforms::bigo::gift_prices::{self, GiftPrices};
use crate::extractor::platforms::bigo::models::{WsLinkData, WsLinkResponse};
use crate::extractor::utils::capture_group_1_owned;

pub(super) const WS_LINK_URL: &str = "https://ta.bigo.tv/official_website/studio/getWebSocketLink";
const WSS_URL: &str = "wss://wss.bigolive.tv/live/official/web";
const HEARTBEAT_INTERVAL_SECS: u64 = 10;

const EID_CHALLENGE: u32 = 256;
const EID_CHALLENGE_RESP: u32 = 79108;
const EID_LOGIN_REQ: u32 = 512279;
const EID_LOGIN_RES: u32 = 512535;
const EID_ENTER_REQ: u32 = 1304;
const EID_ENTER_RES: u32 = 1560;
const EID_NORMAL_TEXT: u32 = 2584;
const EID_PING: u32 = 791;

const TAG_NORMAL: i64 = 1;
const TAG_DANMAKU: i64 = 2;

/// `oriUri` of an [`EID_NORMAL_TEXT`] frame that carries a gift.
const URI_GIFT: &str = "760969";

#[derive(Clone)]
struct GuestSession {
    device_id: String,
    user_id: String,
    uid_token: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BigoConnectionPhase {
    #[default]
    AwaitingChallenge,
    AwaitingLogin,
    AwaitingEnter,
    Joined,
}

/// Task-owned Bigo guest session and handshake state.
pub(crate) struct BigoDanmuProtocol {
    client: Client,
    session: Option<GuestSession>,
    room_password: Option<String>,
    phase: BigoConnectionPhase,
    gift_prices: Arc<GiftPrices>,
}

impl Default for BigoDanmuProtocol {
    fn default() -> Self {
        Self {
            client: default_client(),
            session: None,
            room_password: None,
            phase: BigoConnectionPhase::default(),
            gift_prices: Arc::default(),
        }
    }
}

impl BigoDanmuProtocol {
    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    fn now_sec() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    fn pack(eid: u32, body: &Value) -> Message {
        let compact = serde_json::to_string(body).unwrap_or_else(|_| "{}".to_string());
        Message::Text(format!("{eid}{compact}").into())
    }

    fn parse_frame(text: &str) -> Option<(u32, Value)> {
        let i = text.find('{')?;
        let eid: u32 = text[..i].trim().parse().ok()?;
        let body: Value = serde_json::from_str(&text[i..]).ok()?;
        Some((eid, body))
    }

    fn decode_payload_content(content_b64: &str) -> Option<Value> {
        let raw = B64.decode(content_b64).ok()?;
        if let Ok(v) = serde_json::from_slice::<Value>(&raw) {
            return Some(v);
        }
        if let Ok(s) = std::str::from_utf8(&raw)
            && let Ok(v) = serde_json::from_str::<Value>(s)
        {
            return Some(v);
        }
        // latin-1 fallback
        let s: String = raw.iter().map(|&b| b as char).collect();
        serde_json::from_str(&s).ok()
    }

    fn challenge_response(challenge: &str) -> Message {
        let ts = Self::now_sec().to_string();
        let tail_start = challenge
            .char_indices()
            .rev()
            .nth(7)
            .map_or(0, |(index, _)| index);
        let tail = &challenge[tail_start..];
        let material = format!("60#4#5#{ts}#1#1#1#1#{tail}");
        let mut hasher = Md5::new();
        hasher.update(material.as_bytes());
        let sign = digest_to_hex(&hasher.finalize());
        let body = json!({
            "appId": "60",
            "osType": "4",
            "clientVersion": "5",
            "timeStamp": ts,
            "nonce": "1",
            "reservedForSecurity": "1",
            "appSign": "1",
            "redundancy": "1",
            "sign": sign,
        });
        Self::pack(EID_CHALLENGE_RESP, &body)
    }

    fn login_message(session: &GuestSession) -> Message {
        let body = json!({
            "uid": session.user_id,
            "cookie": session.uid_token,
            "secret": "0",
            "userName": "0",
            "deviceId": session.device_id,
            "userFlag": "0",
            "status": "0",
            "password": "0",
            "sdkVersion": "0",
            "displayType": "0",
            "pbVersion": "0",
            "lang": "cn",
            "loginLevel": "0",
            "clientVersionCode": "0",
            "clientType": "7",
            "clientOsVer": "0",
            "netConf": {
                "clientIp": "0",
                "proxySwitch": "0",
                "proxyTimestamp": "0",
                "mcc": "0",
                "mnc": "0",
                "countryCode": "CN"
            }
        });
        Self::pack(EID_LOGIN_REQ, &body)
    }

    fn enter_message(session: &GuestSession, room_id: &str, secret_key: &str) -> Message {
        let body = json!({
            "secretKey": secret_key,
            "seqId": Self::now_ms().to_string(),
            "roomId": room_id,
            "reserver": "1",
            "clientVersion": "0",
            "clientType": "7",
            "version": "15",
            "deviceid": session.device_id,
            "other": []
        });
        Self::pack(EID_ENTER_REQ, &body)
    }

    fn ping_message() -> Message {
        let body = json!({
            "status": "0",
            "seqid": Self::now_ms().to_string(),
            "flag": "0",
            "roomId": "0",
            "ownerStatus": "0",
            "micUid": "0"
        });
        Self::pack(EID_PING, &body)
    }

    /// Bigo sends the same field as a string or a number.
    fn field(object: &Value, key: &str) -> Option<String> {
        object.get(key).map(|value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
    }

    fn normal_text_to_message(&self, frame: &Value, room_id: &str) -> Option<DanmuMessage> {
        let payload = frame.get("payload")?;
        let seq = Self::field(payload, "seqId")
            .or_else(|| Self::field(frame, "seqId"))
            .unwrap_or_else(|| format!("bigo-{}", Self::now_ms()));

        if Self::field(frame, "oriUri").as_deref() == Some(URI_GIFT) {
            return self.gift_to_message(payload, room_id, seq);
        }

        let tag: i64 = Self::field(payload, "tag")?.parse().ok()?;
        // Tag 6 is the chat line of a gift, which only has the gift's number.
        // The gift itself comes in a `URI_GIFT` frame.
        if !matches!(tag, TAG_NORMAL | TAG_DANMAKU) {
            return None;
        }
        let content = Self::decode_payload_content(payload.get("content")?.as_str()?)?;
        let text = |keys: &[&str]| keys.iter().find_map(|key| content.get(key)?.as_str());
        let message = text(&["m", "msg", "text"]).filter(|message| !message.is_empty())?;
        let uid = Self::field(payload, "uid")
            .or_else(|| Self::field(frame, "from_uid"))
            .unwrap_or_else(|| "0".to_string());
        let nick = text(&["n", "nick"]).unwrap_or(&uid).to_string();
        let danmu = DanmuMessage::chat(seq, uid, nick, message);
        Some(match payload.get("grade") {
            Some(grade) => danmu.with_metadata("grade", grade.clone()),
            None => danmu,
        })
    }

    fn gift_to_message(&self, payload: &Value, room_id: &str, seq: String) -> Option<DanmuMessage> {
        // During a PK, the room also gets the gifts to the other host.
        let to_this_room = Self::field(payload, "room_id")? == room_id;
        // What a mystery box contained. The box itself was sent as a gift.
        let from_box = Self::field(payload, "send_times").as_deref() == Some("0");
        if !to_this_room || from_box {
            return None;
        }
        let uid = Self::field(payload, "from_uid")?;
        let nick = Self::field(payload, "nick_name").unwrap_or_else(|| uid.clone());
        let name = Self::field(payload, "vgift_name")?;
        let count = Self::field(payload, "vgift_count")?.parse().ok()?;
        let gift = DanmuMessage::gift(seq, uid, nick, name, count);
        let price = Self::field(payload, "vgift_typeid")
            .and_then(|id| self.gift_prices.get(&id.parse().ok()?).copied());
        Some(match price {
            Some(diamonds) => gift.with_gift_value(GiftValue::new(diamonds, Coin::BigoDiamond)),
            None => gift,
        })
    }

    async fn fetch_guest(&self) -> Result<GuestSession> {
        let mut entropy = [0u8; 16];
        rand::rng().fill(&mut entropy);
        let mut hasher = Md5::new();
        hasher.update(entropy);
        let device_id = format!("web_{}", digest_to_hex(&hasher.finalize()));

        let response = self
            .client
            .post(WS_LINK_URL)
            .header("User-Agent", DEFAULT_UA)
            .header("Referer", "https://www.bigo.tv/")
            .header("Origin", "https://www.bigo.tv")
            .header("Accept", "application/json")
            .header(
                "Content-Type",
                "application/x-www-form-urlencoded; charset=UTF-8",
            )
            .form(&[("deviceId", device_id.as_str())])
            .send()
            .await
            .map_err(|e| DanmakuError::connection(format!("getWebSocketLink failed: {e}")))?;

        if !response.status().is_success() {
            return Err(DanmakuError::connection(format!(
                "getWebSocketLink HTTP {}",
                response.status()
            )));
        }

        let payload: WsLinkResponse = response
            .json()
            .await
            .map_err(|e| DanmakuError::protocol(format!("getWebSocketLink parse: {e}")))?;

        if !payload.is_success() {
            return Err(DanmakuError::protocol(format!(
                "getWebSocketLink error: code={:?}",
                payload.code
            )));
        }

        let data: WsLinkData = payload.data.unwrap_or_default();
        let uid_token = data
            .uid_token
            .filter(|s| !s.is_empty())
            .map(|s| s.replace("###VER2", ""))
            .ok_or_else(|| DanmakuError::protocol("getWebSocketLink missing uidToken"))?;
        let user_id = data
            .user_id
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DanmakuError::protocol("getWebSocketLink missing userId"))?;
        let device_id = data
            .device_id
            .filter(|s| !s.is_empty())
            .unwrap_or(device_id);

        Ok(GuestSession {
            device_id,
            user_id,
            uid_token,
        })
    }
}

// rand::RngExt is used in fetch_guest
use rand::RngExt;

impl DanmuProtocolFactory for BigoDanmuProtocol {
    type Protocol = Self;

    fn platform(&self) -> &str {
        "bigo"
    }

    fn supports_url(&self, url: &str) -> bool {
        URL_REGEX.is_match(url)
    }

    fn room_id_extras(&self) -> &'static [&'static str] {
        // Chat is joined by the studio room id, not the site id in the URL.
        &["room_id"]
    }

    fn extract_room_id(&self, url: &str) -> Option<String> {
        // siteId from URL — studio roomId must come from MediaInfo.extras.
        capture_group_1_owned(&URL_REGEX, url)
    }

    fn create_protocol(&self) -> Self::Protocol {
        Self {
            client: self.client.clone(),
            session: None,
            room_password: None,
            phase: BigoConnectionPhase::default(),
            gift_prices: Arc::default(),
        }
    }
}

impl DanmuProtocol for BigoDanmuProtocol {
    fn use_http_client(&mut self, client: Client) {
        self.client = client;
    }

    fn configure_connection(
        &mut self,
        _cookies: Option<&str>,
        extras: Option<&HashMap<String, String>>,
    ) {
        if let Some(e) = extras {
            let pwd = e
                .get("stream_password")
                .or_else(|| e.get("password"))
                .cloned()
                .filter(|s| !s.is_empty());
            self.room_password = pwd;
        }
        self.session = None;
        self.phase = BigoConnectionPhase::AwaitingChallenge;
    }

    async fn websocket_url(&mut self, _room_id: &str) -> Result<String> {
        let (guest, prices) = tokio::join!(self.fetch_guest(), gift_prices::load(&self.client));
        let guest = guest?;
        self.gift_prices = prices;
        debug!(
            user_id = %guest.user_id,
            device_id = %guest.device_id,
            "bigo guest session ready"
        );
        self.session = Some(guest);
        self.phase = BigoConnectionPhase::AwaitingChallenge;
        Ok(WSS_URL.to_string())
    }

    fn headers(&self, _room_id: &str) -> HeaderMap {
        ws_headers_origin_ua("https://www.bigo.tv", DEFAULT_UA)
    }

    fn send_cookie_header(&self) -> bool {
        false
    }

    async fn handshake_messages(&mut self, _room_id: &str) -> Result<Vec<Message>> {
        // Challenge-driven; optional delayed login if server never challenges.
        // We intentionally return empty here — login is sent on challenge or
        // would need a timer outside the trait. Python waits 2s without challenge;
        // research shows challenge usually arrives first.
        Ok(vec![])
    }

    fn heartbeat_message(&self) -> Option<Message> {
        Some(Self::ping_message())
    }

    fn heartbeat_interval(&self) -> Duration {
        Duration::from_secs(HEARTBEAT_INTERVAL_SECS)
    }

    async fn decode_message(
        &mut self,
        message: &Message,
        room_id: &str,
    ) -> Result<DanmuProtocolOutput> {
        let text = match message {
            Message::Text(t) => t.as_str(),
            Message::Binary(b) => match std::str::from_utf8(b) {
                Ok(s) => s,
                Err(_) => return Ok(DanmuProtocolOutput::default()),
            },
            Message::Ping(_) | Message::Pong(_) => {
                return Ok(DanmuProtocolOutput::default());
            }
            Message::Close(frame) => {
                debug!(?frame, "bigo ws close");
                return Err(DanmakuError::connection("Connection closed by server"));
            }
            _ => return Ok(DanmuProtocolOutput::default()),
        };

        let Some((eid, data)) = Self::parse_frame(text) else {
            debug!(%text, "bigo unparseable frame");
            return Ok(DanmuProtocolOutput::default());
        };

        match eid {
            EID_CHALLENGE => {
                if let Some(challenge) = data.get("challenge").and_then(|c| c.as_str()) {
                    let mut outbound = vec![Self::challenge_response(challenge)];
                    if self.phase == BigoConnectionPhase::AwaitingChallenge {
                        let session = self.session.as_ref().ok_or_else(|| {
                            DanmakuError::protocol("Bigo challenge received without guest session")
                        })?;
                        outbound.push(Self::login_message(session));
                        self.phase = BigoConnectionPhase::AwaitingLogin;
                    }
                    return Ok(DanmuProtocolOutput::outbound(outbound));
                }
                Ok(DanmuProtocolOutput::default())
            }
            EID_LOGIN_RES => {
                let res = Self::field(&data, "res").unwrap_or_default();
                if res == "200" {
                    debug!("bigo login ok");
                    if self.phase == BigoConnectionPhase::AwaitingLogin {
                        let session = self.session.as_ref().ok_or_else(|| {
                            DanmakuError::protocol("Bigo login succeeded without guest session")
                        })?;
                        let secret = self
                            .room_password
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("0");
                        let enter = Self::enter_message(session, room_id, secret);
                        self.phase = BigoConnectionPhase::AwaitingEnter;
                        return Ok(DanmuProtocolOutput::outbound(vec![enter]));
                    }
                    if self.phase == BigoConnectionPhase::AwaitingChallenge {
                        return Err(DanmakuError::protocol(
                            "Bigo login response received before login request",
                        ));
                    }
                } else {
                    return Err(DanmakuError::connection(format!(
                        "Bigo login rejected: res={res}"
                    )));
                }
                Ok(DanmuProtocolOutput::default())
            }
            EID_ENTER_RES => {
                let code = Self::field(&data, "resCode").unwrap_or_default();
                if code == "200" {
                    if self.phase == BigoConnectionPhase::AwaitingChallenge
                        || self.phase == BigoConnectionPhase::AwaitingLogin
                    {
                        return Err(DanmakuError::protocol(
                            "Bigo enter response received before enter request",
                        ));
                    }
                    self.phase = BigoConnectionPhase::Joined;
                    debug!(%room_id, "bigo enter room ok");
                } else {
                    return Err(DanmakuError::connection(format!(
                        "Bigo enter room rejected: room_id={room_id} resCode={code}"
                    )));
                }
                Ok(DanmuProtocolOutput::default())
            }
            EID_NORMAL_TEXT => Ok(self
                .normal_text_to_message(&data, room_id)
                .map(DanmuItem::Message)
                .into_iter()
                .collect::<Vec<_>>()
                .into()),
            EID_PING => Ok(DanmuProtocolOutput::default()),
            _ => {
                debug!(eid, "bigo ignored frame");
                Ok(DanmuProtocolOutput::default())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_frame_and_pack() {
        let msg = BigoDanmuProtocol::pack(256, &json!({"challenge":"abc"}));
        if let Message::Text(t) = msg {
            let (eid, body) = BigoDanmuProtocol::parse_frame(t.as_str()).unwrap();
            assert_eq!(eid, 256);
            assert_eq!(body["challenge"], "abc");
        } else {
            panic!("expected text");
        }
    }

    #[test]
    fn challenge_sign_material() {
        // Just ensure packing challenge response produces text with sign field.
        // The last input's byte length minus 8 lands inside a multi-byte char,
        // so byte-based tail slicing in challenge_response would panic on it.
        for challenge in ["12345678abcdefgh", "挑战令牌abcdefgh", "挑战令牌abcdefg"] {
            let msg = BigoDanmuProtocol::challenge_response(challenge);
            if let Message::Text(t) = msg {
                assert!(t.starts_with("79108{"));
                assert!(t.contains("\"sign\":"));
            } else {
                panic!("expected text");
            }
        }
    }

    #[test]
    fn records_chat_and_each_gift_once_under_its_name() {
        let line = |tag: Value, content: Value| {
            json!({
                "oriUri": "2060425",
                "payload": {
                    "seqId": "s1",
                    "uid": "1",
                    "grade": "5",
                    "tag": tag,
                    "content": B64.encode(content.to_string())
                }
            })
        };
        let prices = br#"{"code":0,"data":[{"typeid":1,"name":"Flower","vm_exchange_rate":200}]}"#;
        let protocol = BigoDanmuProtocol {
            gift_prices: Arc::new(gift_prices::parse(prices).unwrap()),
            ..BigoDanmuProtocol::default()
        };
        let decode = |frame| protocol.normal_text_to_message(&frame, "7000");

        let chat = decode(line(json!("1"), json!({"n": "Alice", "m": "hello"}))).unwrap();
        assert_eq!(chat.username, "Alice");
        assert_eq!(chat.content, "hello");

        let gift = |room: &str, send_times: &str| {
            json!({
                "seqId": "s2",
                "oriUri": "760969",
                "payload": {
                    "room_id": room,
                    "from_uid": "2",
                    "nick_name": "Bob",
                    "vgift_typeid": "1",
                    "vgift_name": "Flower",
                    "vgift_count": "99",
                    "send_times": send_times
                }
            })
        };
        let flowers = decode(gift("7000", "1")).unwrap();
        assert_eq!(flowers.message_type, crate::danmaku::DanmuType::Gift);
        assert_eq!(flowers.user_id, "2");
        assert_eq!(flowers.username, "Bob");
        assert_eq!(
            flowers.gift_value,
            Some(GiftValue::new(2, Coin::BigoDiamond))
        );
        let metadata = flowers.metadata.unwrap();
        assert_eq!(metadata["gift_name"], "Flower");
        assert_eq!(metadata["gift_count"], 99);

        // The same gift's chat line, a gift to the other host of a PK and the
        // content of a mystery box.
        assert!(decode(line(json!(6), json!({"n": "Bob", "m": "1", "c": "99"}))).is_none());
        assert!(decode(gift("8000", "1")).is_none());
        assert!(decode(gift("7000", "0")).is_none());
    }

    #[test]
    fn factory_protocol_state_is_connection_local() {
        let base = BigoDanmuProtocol::default();
        let mut first = base.create_protocol();
        let mut second = base.create_protocol();

        let first_extras = HashMap::from([("stream_password".to_string(), "first".to_string())]);
        let second_extras = HashMap::from([("stream_password".to_string(), "second".to_string())]);
        first.configure_connection(None, Some(&first_extras));
        second.configure_connection(None, Some(&second_extras));

        first.session = Some(GuestSession {
            device_id: "device-first".to_string(),
            user_id: "user-first".to_string(),
            uid_token: "token-first".to_string(),
        });
        second.session = Some(GuestSession {
            device_id: "device-second".to_string(),
            user_id: "user-second".to_string(),
            uid_token: "token-second".to_string(),
        });
        first.phase = BigoConnectionPhase::Joined;

        assert_eq!(first.room_password.as_deref(), Some("first"));
        assert_eq!(second.room_password.as_deref(), Some("second"));
        assert_eq!(
            first.session.as_ref().map(|s| s.user_id.as_str()),
            Some("user-first")
        );
        assert_eq!(
            second.session.as_ref().map(|s| s.user_id.as_str()),
            Some("user-second")
        );
        assert_eq!(first.phase, BigoConnectionPhase::Joined);
        assert_eq!(second.phase, BigoConnectionPhase::AwaitingChallenge);
        assert!(base.session.is_none());
        assert!(base.room_password.is_none());
    }

    #[tokio::test]
    async fn handshake_advances_state_and_returns_outbound_frames() {
        let mut protocol = BigoDanmuProtocol {
            session: Some(GuestSession {
                device_id: "device".to_string(),
                user_id: "user".to_string(),
                uid_token: "token".to_string(),
            }),
            ..BigoDanmuProtocol::default()
        };

        let challenge = BigoDanmuProtocol::pack(EID_CHALLENGE, &json!({"challenge": "abcdefgh"}));
        let (_, challenge_outbound) = protocol
            .decode_message(&challenge, "room-1")
            .await
            .expect("challenge decode")
            .into_parts();
        assert_eq!(challenge_outbound.len(), 2);
        assert_eq!(protocol.phase, BigoConnectionPhase::AwaitingLogin);

        let login = BigoDanmuProtocol::pack(EID_LOGIN_RES, &json!({"res": "200"}));
        let (_, login_outbound) = protocol
            .decode_message(&login, "room-1")
            .await
            .expect("login decode")
            .into_parts();
        assert_eq!(login_outbound.len(), 1);
        assert_eq!(protocol.phase, BigoConnectionPhase::AwaitingEnter);

        let enter = BigoDanmuProtocol::pack(EID_ENTER_RES, &json!({"resCode": "200"}));
        let output = protocol
            .decode_message(&enter, "room-1")
            .await
            .expect("enter decode");
        assert!(output.into_parts().0.is_empty());
        assert_eq!(protocol.phase, BigoConnectionPhase::Joined);
    }

    #[tokio::test]
    async fn rejected_login_and_enter_are_connection_errors() {
        let mut protocol = BigoDanmuProtocol::default();

        let login = BigoDanmuProtocol::pack(EID_LOGIN_RES, &json!({"res": "403"}));
        let login_error = protocol
            .decode_message(&login, "room-1")
            .await
            .expect_err("rejected login must fail the connection");
        assert!(
            matches!(login_error, DanmakuError::Connection(message) if message.contains("login rejected"))
        );

        let enter = BigoDanmuProtocol::pack(EID_ENTER_RES, &json!({"resCode": "401"}));
        let enter_error = protocol
            .decode_message(&enter, "room-1")
            .await
            .expect_err("rejected room entry must fail the connection");
        assert!(
            matches!(enter_error, DanmakuError::Connection(message) if message.contains("enter room rejected"))
        );
    }

    /// Live integration: guest login → enter studio roomId → receive frames.
    /// Run with:
    ///   cargo test -p platforms-parser bigo::danmu::tests::test_live_connection -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn test_live_connection() {
        use crate::danmaku::websocket::WebSocketDanmuProvider;
        use crate::danmaku::{ConnectionConfig, DanmuProvider};
        use crate::extractor::default::default_client;
        use crate::extractor::platform_extractor::PlatformExtractor;
        use crate::extractor::platforms::bigo::Bigo;

        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .try_init();

        // Resolve studio roomId from a live room (not siteId).
        let extractor = Bigo::new(
            "https://www.bigo.tv/221338632".to_string(),
            default_client(),
            None,
            None,
        );
        let media = extractor.extract().await.expect("extract for room_id");
        assert!(media.is_live, "need a live room for danmu enter");
        let room_id = media
            .extras
            .as_ref()
            .and_then(|e| e.get("room_id"))
            .cloned()
            .expect("room_id extras");
        println!("connecting danmu room_id={room_id}");

        let provider = WebSocketDanmuProvider::with_factory(BigoDanmuProtocol::default());
        let mut items = provider
            .connect(&room_id, ConnectionConfig::default())
            .await
            .expect("danmu connect failed");

        let mut message_count = 0u32;
        let mut control_count = 0u32;
        let timeout = tokio::time::Duration::from_secs(25);

        let result = tokio::time::timeout(timeout, async {
            loop {
                match items.recv().await {
                    Some(item) => match item {
                        crate::danmaku::DanmuItem::Message(danmu) => {
                            println!(
                                "[{}] {}: {}",
                                danmu.timestamp.strftime("%H:%M:%S"),
                                danmu.username,
                                danmu.content
                            );
                            message_count += 1;
                        }
                        crate::danmaku::DanmuItem::Control(control) => {
                            println!("[control] {control:?}");
                            control_count += 1;
                        }
                        crate::danmaku::DanmuItem::Established => println!("[established]"),
                    },
                    None => {
                        println!("stream closed by provider");
                        break;
                    }
                }
                // Quiet rooms may have zero chat; connection staying open is success.
                if message_count >= 3 {
                    break;
                }
            }
        })
        .await;

        match result {
            Ok(_) => println!("danmu loop finished"),
            Err(_) => println!("danmu wait timed out after {timeout:?} (may be a quiet room)"),
        }
        println!("messages={message_count} controls={control_count}");
        // Connect succeeded if we did not panic above. Chat volume is not guaranteed
        // (quiet rooms can stay open with zero messages).
    }
}
