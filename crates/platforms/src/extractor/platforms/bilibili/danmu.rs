//! Bilibili (哔哩哔哩) danmu provider.
//!
//! Implements danmu collection for Bilibili live streaming using the generic
//! WebSocket provider with binary protocol and Brotli/Zlib compression.

mod command;
mod packet;

use std::time::Duration;

use bytes::Bytes;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_tungstenite::tungstenite::http::HeaderMap;
use tokio_tungstenite::tungstenite::protocol::Message;
use tracing::debug;

use crate::danmaku::websocket::ws_headers_origin_referer_ua;
use crate::danmaku::websocket::{
    ConnectionInputs, DanmuProtocol, DanmuProtocolFactory, DanmuProtocolOutput,
};
use crate::danmaku::{DanmakuError, DanmuItem, Result};
use crate::extractor::default::DEFAULT_UA;

use super::URL_REGEX;
use super::cookie_utils::{extract_cookie_value, strip_refresh_token};
use super::utils::generate_fake_buvid3;
use super::wbi::{encode_wbi, get_wbi_keys};
use crate::extractor::utils::{capture_group_1_owned, merge_cookie_headers};
use packet::{DecodedPacket, HEARTBEAT, build_packet, decode_packets, op};

/// Default WebSocket URL
const DEFAULT_WS_URL: &str = "wss://broadcastlv.chat.bilibili.com/sub";

/// Heartbeat interval in seconds
const HEARTBEAT_INTERVAL_SECS: u64 = 30;

/// Room init API response
#[derive(Debug, Deserialize)]
struct RoomInitResponse {
    code: i32,
    data: Option<RoomInitData>,
}

#[derive(Debug, Deserialize)]
struct RoomInitData {
    room_id: u64,
}

/// Authentication data sent to WebSocket
#[derive(Debug, Serialize)]
struct AuthData {
    uid: u64,
    roomid: u64,
    protover: u8,
    platform: &'static str,
    #[serde(rename = "type")]
    auth_type: u8,
    key: String,
    /// The `buvid3` cookie. Without it the server stops sending most messages a
    /// few seconds after the connection opens.
    buvid: String,
}

/// Bilibili chat.
pub(crate) struct BilibiliDanmu;

/// Bilibili Danmu Protocol Implementation
pub(crate) struct BilibiliDanmuProtocol {
    client: Client,
    /// The account's cookies, if any, and always a `buvid3`.
    cookies: String,
    /// Cached `(requested_room_id, real_room_id, token)` resolved in `websocket_url`
    /// and consumed by `handshake_messages` to avoid duplicate HTTP + WBI calls.
    resolved_session: Option<(String, u64, String)>,
}

impl BilibiliDanmuProtocol {
    fn new(connection: ConnectionInputs) -> Self {
        let guest = format!("buvid3={}", generate_fake_buvid3());
        Self {
            client: connection.client,
            cookies: merge_cookie_headers(Some(&guest), connection.cookies.as_deref())
                .unwrap_or(guest),
            resolved_session: None,
        }
    }

    /// Get real room ID from short ID.
    async fn get_real_room_id(&self, short_id: &str) -> Result<u64> {
        let url = format!(
            "https://api.live.bilibili.com/room/v1/Room/room_init?id={}",
            short_id
        );

        let resp: RoomInitResponse = self
            .client
            .get(&url)
            .header(reqwest::header::USER_AGENT, DEFAULT_UA)
            .header(reqwest::header::REFERER, "https://live.bilibili.com")
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| DanmakuError::connection(format!("Failed to get room info: {}", e)))?
            .json()
            .await
            .map_err(|e| DanmakuError::protocol(format!("Failed to parse room info: {}", e)))?;

        if resp.code != 0 {
            return Err(DanmakuError::protocol(
                "Room init API returned error".to_string(),
            ));
        }

        resp.data
            .map(|d| d.room_id)
            .ok_or_else(|| DanmakuError::protocol("No room data in response".to_string()))
    }

    /// Get danmaku connection info (WebSocket URL and token).
    async fn get_danmu_info(&self, room_id: u64) -> Result<(String, String)> {
        // Build params
        let params = vec![
            ("id", room_id.to_string()),
            ("type", "0".to_string()),
            ("web_location", "444.8".to_string()),
        ];

        // Sign with WBI
        let keys = get_wbi_keys(&self.client)
            .await
            .map_err(|e| DanmakuError::protocol(format!("Failed to get WBI keys: {}", e)))?;

        let query_string = encode_wbi(params, keys)
            .map_err(|e| DanmakuError::protocol(format!("Failed to encode WBI: {}", e)))?;

        let url = format!(
            "https://api.live.bilibili.com/xlive/web-room/v1/index/getDanmuInfo?{}",
            query_string
        );

        debug!("getDanmuInfo URL: {}", url);

        let response = self
            .client
            .get(&url)
            .header(reqwest::header::USER_AGENT, DEFAULT_UA)
            .header(reqwest::header::REFERER, "https://live.bilibili.com")
            .header(reqwest::header::COOKIE, strip_refresh_token(&self.cookies))
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| DanmakuError::connection(format!("Failed to get danmu info: {}", e)))?
            .text()
            .await
            .map_err(|e| DanmakuError::protocol(format!("Failed to read response: {}", e)))?;

        // Parse JSON response
        let json: Value = serde_json::from_str(&response)
            .map_err(|e| DanmakuError::protocol(format!("Invalid JSON: {}", e)))?;

        // Check if API returned an error
        let code = json.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        if code != 0 {
            let msg = json
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            // The server closes connections that sign in without a token.
            return Err(DanmakuError::connection(format!(
                "Bilibili refused the chat connection info: code {code}: {msg}"
            )));
        }

        // Parse successful response
        let data = json
            .get("data")
            .ok_or_else(|| DanmakuError::protocol("Missing data field in response".to_string()))?;

        let token = data
            .get("token")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let ws_url = data
            .get("host_list")
            .and_then(|v| v.as_array())
            .and_then(|list| list.first())
            .and_then(|host| {
                let h = host.get("host")?.as_str()?;
                let p = host.get("wss_port")?.as_u64()?;
                Some(format!("wss://{}:{}/sub", h, p))
            })
            .unwrap_or_else(|| DEFAULT_WS_URL.to_string());

        debug!("Got token and WebSocket URL: {}", ws_url);
        Ok((ws_url, token))
    }

    /// Build authentication packet.
    fn build_auth_packet(&self, room_id: u64, token: &str) -> Bytes {
        // A non-zero `uid` needs a token obtained with the cookies of a signed-in
        // account, otherwise the server may reset the connection.
        let uid = extract_cookie_value(&self.cookies, "SESSDATA")
            .and_then(|_| extract_cookie_value(&self.cookies, "DedeUserID"))
            .and_then(|uid| uid.parse().ok())
            .unwrap_or(0);
        let buvid = extract_cookie_value(&self.cookies, "buvid3").unwrap_or_default();
        let auth_data = AuthData {
            uid,
            roomid: room_id,
            protover: 3, // Request Brotli compression
            platform: "web",
            auth_type: 2,
            key: token.to_string(),
            buvid,
        };

        // `AuthData` is fully serializable; in the unlikely event of serialization failure,
        // send an empty payload rather than panic.
        let json_data = serde_json::to_vec(&auth_data).unwrap_or_default();
        Bytes::from(build_packet(&json_data, op::AUTH))
    }

    /// Decode packets, handling compression.
    fn decode_packets(data: &Bytes, allow_compressed: bool) -> Result<Vec<DecodedPacket>> {
        decode_packets(data, allow_compressed)
    }

    /// Append items from a notification (op=5); V2 gifts can contain a batch.
    fn parse_notification(body: &[u8], items: &mut Vec<DanmuItem>) {
        command::parse_notification(body, items);
    }

    #[cfg(test)]
    fn parse_danmu_msg(json: &Value) -> Option<crate::danmaku::DanmuMessage> {
        command::parse_danmu_msg(json)
    }
}

impl DanmuProtocolFactory for BilibiliDanmu {
    type Protocol = BilibiliDanmuProtocol;

    fn platform(&self) -> &str {
        "bilibili"
    }

    fn supports_url(&self, url: &str) -> bool {
        URL_REGEX.is_match(url)
    }

    fn room_id_extras(&self) -> &'static [&'static str] {
        &[]
    }

    fn extract_room_id(&self, url: &str) -> Option<String> {
        capture_group_1_owned(&URL_REGEX, url)
    }

    fn create_protocol(&self, connection: ConnectionInputs) -> Self::Protocol {
        BilibiliDanmuProtocol::new(connection)
    }
}

impl DanmuProtocol for BilibiliDanmuProtocol {
    async fn websocket_url(&mut self, room_id: &str) -> Result<String> {
        let real_room_id = self.get_real_room_id(room_id).await?;
        let (ws_url, token) = self.get_danmu_info(real_room_id).await?;
        self.resolved_session = Some((room_id.to_owned(), real_room_id, token));

        Ok(ws_url)
    }

    fn headers(&self, _room_id: &str) -> HeaderMap {
        ws_headers_origin_referer_ua(
            "https://live.bilibili.com",
            "https://live.bilibili.com",
            DEFAULT_UA,
        )
    }

    async fn handshake_messages(&mut self, room_id: &str) -> Result<Vec<Message>> {
        let (real_room_id, token) = match self.resolved_session.take() {
            Some((cached_room, real_id, tok)) if cached_room == room_id => (real_id, tok),
            _ => {
                let real_id = self.get_real_room_id(room_id).await?;
                let (_ws_url, tok) = self.get_danmu_info(real_id).await?;
                (real_id, tok)
            }
        };

        let auth_packet = self.build_auth_packet(real_room_id, &token);

        Ok(vec![Message::Binary(auth_packet)])
    }

    fn heartbeat_message(&self) -> Option<Message> {
        Some(Message::Binary(Bytes::from_static(HEARTBEAT)))
    }

    fn heartbeat_interval(&self) -> Duration {
        Duration::from_secs(HEARTBEAT_INTERVAL_SECS)
    }

    async fn decode_message(
        &mut self,
        message: &Message,
        _room_id: &str,
    ) -> Result<DanmuProtocolOutput> {
        match message {
            Message::Binary(data) => {
                let packets = Self::decode_packets(data, true)?;
                let mut items = Vec::new();

                for packet in packets {
                    match packet.operation {
                        op::NOTIFICATION => {
                            Self::parse_notification(&packet.body, &mut items);
                        }
                        op::AUTH_REPLY => {
                            debug!("Bilibili auth reply received");
                        }
                        _ => {}
                    }
                }

                Ok(items.into())
            }
            _ => Ok(DanmuProtocolOutput::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use byteorder::{BigEndian, ByteOrder};
    use prost::Message as ProstMessage;

    use super::command::SendGiftV2;
    use super::packet::ver;
    use crate::danmaku::{
        ChatPosition, Coin, ConnectionConfig, DanmuControlEvent, DanmuMessage, GiftValue,
    };

    use super::*;

    fn parse_single_notification(body: &[u8]) -> Option<DanmuItem> {
        let mut items = Vec::new();
        BilibiliDanmuProtocol::parse_notification(body, &mut items);
        assert!(items.len() <= 1);
        items.pop()
    }

    // Independently encoded wire fixture: two gifts, a uid above JS's safe
    // integer range, second/millisecond timestamps, and unknown fields in
    // both the envelope and first gift. Keep literal to detect schema drift.
    const GIFT_V2_PB: &str = "CIGAgICAgIAQEghHaWZ0VXNlclIbEgZSb2NrZXQYBShkQgRnb2xkUIDiz6oGmAZ7UhwSBkZsb3dlchgCKMgBQgZzaWx2ZXJQ+9CV/7wxWAGiBgd1bmtub3du";

    fn gift_v2_body(pb: &str) -> Vec<u8> {
        // cmd first exercises the fast command filter as well as dispatch.
        format!(r#"{{"cmd":"SEND_GIFT_V2","data":{{"pb":"{pb}"}}}}"#).into_bytes()
    }

    fn gift_v2_fixture() -> SendGiftV2 {
        SendGiftV2::decode(STANDARD.decode(GIFT_V2_PB).unwrap().as_slice()).unwrap()
    }

    fn parse_gift_v2_batch(batch: &SendGiftV2) -> Vec<DanmuItem> {
        let body = gift_v2_body(&STANDARD.encode(batch.encode_to_vec()));
        let mut items = Vec::new();
        BilibiliDanmuProtocol::parse_notification(&body, &mut items);
        items
    }

    #[test]
    #[ignore = "manual decoder microbenchmark; run with --release --ignored --nocapture"]
    fn benchmark_send_gift_v2_notifications() {
        use std::hint::black_box;
        use std::time::Instant;

        for gift_count in [1, 8, 32] {
            let mut batch = gift_v2_fixture();
            batch.gift_list = vec![batch.gift_list[0].clone(); gift_count];
            let body = serde_json::to_vec(&serde_json::json!({
                "cmd": "SEND_GIFT_V2",
                "danmu": {"area": 0},
                "data": {"dmscore": 476, "pb": STANDARD.encode(batch.encode_to_vec())}
            }))
            .unwrap();
            let iterations = 100_000 / gift_count;
            let mut samples = Vec::new();
            for _ in 0..5 {
                let start = Instant::now();
                for _ in 0..iterations {
                    let mut items = Vec::new();
                    BilibiliDanmuProtocol::parse_notification(black_box(&body), &mut items);
                    black_box(items);
                }
                samples.push(start.elapsed().as_nanos() / iterations as u128);
            }
            samples.sort_unstable();
            eprintln!(
                "{gift_count} gifts/notification: median {} ns/notification",
                samples[2]
            );
        }
    }

    /// The fixtures carry times from years ago.
    fn assert_just_arrived(message: &DanmuMessage) {
        let age = jiff::Timestamp::now().duration_since(message.timestamp);
        assert!(age < jiff::SignedDuration::from_hours(1), "{age}");
    }

    fn assert_v2_gifts(items: &[DanmuItem]) {
        assert_eq!(items.len(), 2);
        let (gold, silver) = (Coin::BilibiliGold, Coin::BilibiliSilver);
        for (item, name, count, price, coin) in [
            (&items[0], "Rocket", 5, 100, gold),
            (&items[1], "Flower", 2, 200, silver),
        ] {
            let DanmuItem::Message(msg) = item else {
                panic!("expected gift message");
            };
            assert_eq!(msg.message_type, crate::danmaku::DanmuType::Gift);
            assert_eq!(msg.user_id, "9007199254740993");
            assert_eq!(msg.username, "GiftUser");
            assert_just_arrived(msg);
            let meta = msg.metadata.as_ref().unwrap();
            assert_eq!(meta["gift_name"], name);
            assert_eq!(meta["gift_count"], count);
            assert_eq!(msg.gift_value, Some(GiftValue::new(price, coin)));
        }
    }

    #[tokio::test]
    async fn test_send_gift_v2_decodes_batches_in_raw_and_compressed_frames() {
        use std::io::Write;

        let notification = build_packet(&gift_v2_body(GIFT_V2_PB), op::NOTIFICATION);
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&notification).unwrap();
        let mut compressed = build_packet(&encoder.finish().unwrap(), op::NOTIFICATION);
        BigEndian::write_u16(&mut compressed[6..8], ver::ZLIB);
        let mut protocol = BilibiliDanmuProtocol::new(ConnectionInputs::default());
        for frame in [notification, compressed] {
            let output = protocol
                .decode_message(&Message::Binary(frame.into()), "1")
                .await
                .unwrap();
            let (items, outbound) = output.into_parts();
            assert!(outbound.is_empty());
            assert_v2_gifts(&items);
        }
    }

    #[test]
    fn test_send_gift_v2_accepts_reordered_json_and_both_commands() {
        for body in [
            format!(r#"{{"data":{{"pb":"{GIFT_V2_PB}"}},"cmd":"SEND_GIFT_V2:1"}}"#),
            format!(r#"{{"data":{{"pb":"{GIFT_V2_PB}"}},"cmd":"SEND_GIFT"}}"#),
            format!(r#"{{"cmd":"SEND_GIFT","data":{{"pb":"{GIFT_V2_PB}"}}}}"#),
        ] {
            let mut items = Vec::new();
            BilibiliDanmuProtocol::parse_notification(body.as_bytes(), &mut items);
            assert_v2_gifts(&items);
        }
    }

    #[test]
    fn test_send_gift_v2_accepts_escaped_strings_and_duplicate_payload_fields() {
        let escaped_pb = GIFT_V2_PB.replacen('C', r"\u0043", 1);
        for body in [
            format!(r#"{{"cmd":"SEND_GIFT_V2","data":{{"pb":"{escaped_pb}"}}}}"#),
            format!(r#"{{"cmd":"SEND_GIFT_\u00562","data":{{"pb":"{GIFT_V2_PB}"}}}}"#),
            format!(r#"{{"cmd":"SEND_GIFT_V2","data":{{"pb":null,"pb":"{GIFT_V2_PB}"}}}}"#),
            format!(r#"{{"cmd":"SEND_GIFT_V2","data":null,"data":{{"pb":"{GIFT_V2_PB}"}}}}"#),
        ] {
            let mut items = Vec::new();
            BilibiliDanmuProtocol::parse_notification(body.as_bytes(), &mut items);
            assert_v2_gifts(&items);
        }
    }

    #[test]
    fn test_send_gift_v2_prefix_does_not_override_last_command_or_accept_invalid_json() {
        let body = format!(
            r#"{{"cmd":"SEND_GIFT_V2","data":{{"pb":"{GIFT_V2_PB}","title":"Changed"}},"cmd":"ROOM_CHANGE"}}"#
        );
        let item = parse_single_notification(body.as_bytes()).expect("room change");
        assert!(matches!(
            item,
            DanmuItem::Control(DanmuControlEvent::RoomInfoChanged { title: Some(title), .. })
                if title == "Changed"
        ));

        let mut malformed = gift_v2_body(GIFT_V2_PB);
        malformed.extend_from_slice(b" trailing garbage");
        assert!(parse_single_notification(&malformed).is_none());
    }

    #[test]
    fn test_send_gift_v2_preserves_anonymous_sender_and_skips_unknown_fields() {
        // Independent wire fixture with uid=0, sender_uinfo.anon, and unknown
        // varint/fixed64/length-delimited/fixed32 fields in the batch and gift.
        // Mirrors the anonymous-sender case in BililiveRecorder commit a27640a.
        let pb = "CAASDOWMv+WQjeeUqOaIt1I6EgZGbG93ZXIYAihkQgRnb2xkUMTo6sUGwAz///////////8ByQzvzauJZ0UjAdIMA/8AgN0M776t3lgBelcIABIQCgzljL/lkI3nlKjmiLcgAUpBCAESCWFub25fdGVzdBoCdjEiLEFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE9KAHgEgHpEgAAAAAAAAAA8hIA/RIAAAAA";
        let item = parse_single_notification(&gift_v2_body(pb)).expect("anonymous gift");
        let DanmuItem::Message(msg) = item else {
            panic!("expected gift");
        };
        assert_eq!(msg.message_type, crate::danmaku::DanmuType::Gift);
        assert_eq!(msg.user_id, "0");
        assert_eq!(msg.username, "匿名用户");
        assert_eq!(
            msg.gift_value,
            Some(GiftValue::new(100, Coin::BilibiliGold))
        );
        let meta = msg.metadata.unwrap();
        assert_eq!(meta["gift_name"], "Flower");
        assert_eq!(meta["gift_count"], 2);
    }

    #[test]
    fn test_send_gift_v2_records_sender_identity_as_delivered() {
        for (uid, uname) in [(0, "匿名用户"), (-1, "TestUser"), (42, "")] {
            let mut batch = gift_v2_fixture();
            batch.uid = uid;
            batch.uname = uname.to_string();
            let items = parse_gift_v2_batch(&batch);
            assert_eq!(items.len(), 2);
            for item in items {
                let DanmuItem::Message(msg) = item else {
                    panic!("expected gift");
                };
                assert_eq!(msg.user_id, uid.to_string());
                assert_eq!(msg.username, uname);
            }
        }
    }

    #[tokio::test]
    async fn test_send_gift_v2_malformed_payloads_do_not_drop_following_notifications() {
        let mut protocol = BilibiliDanmuProtocol::new(ConnectionInputs::default());
        for data in [
            serde_json::json!({}),
            serde_json::json!({"pb": null}),
            serde_json::json!({"pb": 42}),
            serde_json::json!({"pb": ""}),
            serde_json::json!({"pb": "!invalid!"}),
            // Truncated varint, truncated nested message, wrong wire type.
            serde_json::json!({"pb": STANDARD.encode([0x08, 0x80])}),
            serde_json::json!({"pb": STANDARD.encode([0x52, 0x05, 0x12])}),
            serde_json::json!({"pb": STANDARD.encode([0x0a, 0x00])}),
        ] {
            let body =
                serde_json::to_vec(&serde_json::json!({"cmd": "SEND_GIFT_V2", "data": data}))
                    .unwrap();
            let mut frame = build_packet(&body, op::NOTIFICATION);
            frame.extend(build_packet(&gift_v2_body(GIFT_V2_PB), op::NOTIFICATION));
            let output = protocol
                .decode_message(&Message::Binary(frame.into()), "1")
                .await
                .unwrap();
            let (items, outbound) = output.into_parts();
            assert!(outbound.is_empty());
            assert_v2_gifts(&items);
        }
    }

    #[test]
    fn test_send_gift_v2_disabled_and_empty_batches_emit_nothing() {
        let mut batch = gift_v2_fixture();
        batch.switch = false;
        assert!(parse_gift_v2_batch(&batch).is_empty());
        batch.switch = true;
        batch.gift_list.clear();
        assert!(parse_gift_v2_batch(&batch).is_empty());
        assert!(parse_gift_v2_batch(&SendGiftV2::default()).is_empty());
    }

    #[test]
    fn test_send_gift_v2_invalid_gifts_do_not_hide_valid_siblings() {
        let fixture = gift_v2_fixture();
        for (count, price, coin_type, name) in [
            (-1, 100, "gold", "Rocket"),
            (i64::MAX, 100, "gold", "Rocket"),
            (0, 100, "gold", "Rocket"),
            (5, -1, "gold", "Rocket"),
            (5, 100, "unknown", "Rocket"),
            (5, 100, "gold", ""),
        ] {
            let mut batch = fixture.clone();
            batch.gift_list[0].num = count;
            batch.gift_list[0].price = price;
            batch.gift_list[0].coin_type = coin_type.to_string();
            batch.gift_list[0].gift_name = name.to_string();
            let items = parse_gift_v2_batch(&batch);
            assert_eq!(items.len(), 1);
            let DanmuItem::Message(msg) = &items[0] else {
                panic!("expected gift");
            };
            let meta = msg.metadata.as_ref().unwrap();
            assert_eq!(meta["gift_name"], "Flower");
            assert_eq!(meta["gift_count"], 2);
        }
    }

    #[test]
    fn decode_packets_rejects_malformed_framing_nested_compression_and_bombs() {
        use crate::danmaku::websocket::MAX_DECOMPRESSED_FRAME_BYTES;
        use std::io::Write;

        for (frame_len, packet_len, header_len) in [
            (16_usize, 0_u32, 16_u16),
            (16, 15, 16),
            (16, 17, 16),
            (20, 20, 8),
            (20, 20, 24),
        ] {
            let mut packet = vec![0_u8; frame_len];
            BigEndian::write_u32(&mut packet[0..4], packet_len);
            BigEndian::write_u16(&mut packet[4..6], header_len);
            assert!(
                BilibiliDanmuProtocol::decode_packets(&Bytes::from(packet), true)
                    .unwrap()
                    .is_empty(),
                "frame_len={frame_len} packet_len={packet_len} header_len={header_len}"
            );
        }

        // Nested Zlib-inside-Zlib compressed frame must be rejected.
        let inner_raw = build_packet(b"{}", op::NOTIFICATION);
        let mut inner_enc =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        inner_enc.write_all(&inner_raw).unwrap();
        let mut inner_zlib_pkt = build_packet(&inner_enc.finish().unwrap(), op::NOTIFICATION);
        BigEndian::write_u16(&mut inner_zlib_pkt[6..8], ver::ZLIB);

        let mut outer_enc =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        outer_enc.write_all(&inner_zlib_pkt).unwrap();
        let mut nested_pkt = build_packet(&outer_enc.finish().unwrap(), op::NOTIFICATION);
        BigEndian::write_u16(&mut nested_pkt[6..8], ver::ZLIB);

        let err = BilibiliDanmuProtocol::decode_packets(&Bytes::from(nested_pkt), true)
            .expect_err("nested compressed packets must fail");
        assert!(matches!(err, DanmakuError::Protocol(_)), "{err:?}");

        // Oversized compressed payloads exceeding MAX_DECOMPRESSED_FRAME_BYTES must error.
        let oversized = vec![0_u8; MAX_DECOMPRESSED_FRAME_BYTES + 1024];
        let mut zlib_bomb_enc =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        zlib_bomb_enc.write_all(&oversized).unwrap();
        let mut zlib_bomb_pkt = build_packet(&zlib_bomb_enc.finish().unwrap(), op::NOTIFICATION);
        BigEndian::write_u16(&mut zlib_bomb_pkt[6..8], ver::ZLIB);
        assert!(BilibiliDanmuProtocol::decode_packets(&Bytes::from(zlib_bomb_pkt), true).is_err());
    }

    #[test]
    fn test_auth_packet_uses_identity_from_cookies() {
        let auth = |cookies: Option<&str>| -> Value {
            let protocol = BilibiliDanmuProtocol::new(ConnectionInputs {
                cookies: cookies.map(str::to_owned),
                ..ConnectionInputs::default()
            });
            let packet = protocol.build_auth_packet(123, "token");
            serde_json::from_slice(&packet[16..]).unwrap()
        };

        let account = auth(Some("buvid3=B3; DedeUserID=42; SESSDATA=abc"));
        assert_eq!(account["uid"], 42);
        assert_eq!(account["roomid"], 123);
        assert_eq!(account["buvid"], "B3");

        // Without a session the account cannot be named, and without a buvid3
        // the server drops most messages.
        for cookies in [None, Some("DedeUserID=42; buvid3=")] {
            let guest = auth(cookies);
            assert_eq!(guest["uid"], 0);
            assert_ne!(guest["buvid"], "");
        }
    }

    #[test]
    fn test_parse_danmu_msg() {
        let json = serde_json::json!({
            "cmd": "DANMU_MSG",
            "info": [
                [0, 1, 25, 16777215, 0, 0, 0, "", 0, 0, 0, "", 0, "{}", "{}", {"extra": "{}"}],
                "Hello World",
                [12345, "TestUser", 0, 0, 0, 0, 0, ""]
            ]
        });

        let danmu = BilibiliDanmuProtocol::parse_danmu_msg(&json);
        assert!(danmu.is_some());

        let msg = danmu.unwrap();
        assert_eq!(msg.content, "Hello World");
        assert_eq!(msg.username, "TestUser");
        assert_eq!(msg.user_id, "12345");
        assert_eq!(msg.position, ChatPosition::Scroll);
    }

    #[test]
    fn a_sender_hidden_from_guests_is_identified_by_the_hash() {
        let json = serde_json::json!({
            "cmd": "DANMU_MSG",
            "info": [
                [0, 4, 25, 16777215, 0, 0, 0, "06fa3f8f", 0, 0, 0, "", 0, "{}", "{}", {"extra": "{}"}],
                "Hello World",
                [0, "T***", 0, 0, 0, 0, 0, ""]
            ]
        });

        let msg = BilibiliDanmuProtocol::parse_danmu_msg(&json).unwrap();
        assert_eq!(msg.user_id, "6fa3f8f");
        assert_eq!(msg.metadata.unwrap()["user_hash"], "6fa3f8f");
        assert_eq!(msg.position, ChatPosition::Bottom);
    }

    #[test]
    fn a_guard_purchase_is_recorded_once_with_the_price_paid() {
        let purchase = |command: &str, level: u64, source: u64| {
            let body = serde_json::to_vec(&serde_json::json!({
                "cmd": command,
                "data": {
                    "sender_uinfo": {"uid": 42, "base": {"name": "Captain"}},
                    "guard_info": {"guard_level": level, "role_name": "舰长", "op_type": 1},
                    "pay_info": {"price": 138_000, "num": 2, "unit": "月"},
                    "option": {"source": source}
                }
            }))
            .unwrap();
            parse_single_notification(&body)
        };

        let Some(DanmuItem::Message(msg)) = purchase("USER_TOAST_MSG_V2", 3, 0) else {
            panic!("expected a guard purchase");
        };
        assert_eq!(msg.message_type, crate::danmaku::DanmuType::Gift);
        assert_eq!(msg.user_id, "42");
        assert_eq!(msg.username, "Captain");
        assert_eq!(
            msg.gift_value,
            Some(GiftValue::new(138_000, Coin::BilibiliGold))
        );
        let meta = msg.metadata.unwrap();
        assert_eq!(meta["gift_name"], "舰长");
        assert_eq!(meta["gift_count"], 2);
        assert_eq!(meta["guard_level"], 3);

        // The copy for the animation, and the other commands of the purchase.
        assert!(purchase("USER_TOAST_MSG_V2", 3, 2).is_none());
        assert!(purchase("USER_TOAST_MSG", 3, 0).is_none());
        assert!(purchase("GUARD_BUY", 3, 0).is_none());
    }

    #[test]
    fn test_parse_send_gift_emits_gift_message() {
        let json = serde_json::json!({
            "cmd": "SEND_GIFT",
            "data": {
                "uname": "GiftUser",
                "uid": 42,
                "giftName": "Rocket",
                "num": 5,
                "price": 100,
                "coin_type": "silver",
                "timestamp": 1700000000123_i64
            }
        });

        let body = serde_json::to_vec(&json).unwrap();
        let item = parse_single_notification(&body).expect("should parse SEND_GIFT");

        match item {
            DanmuItem::Message(msg) => {
                assert_eq!(msg.message_type, crate::danmaku::DanmuType::Gift);
                assert_eq!(msg.user_id, "42");
                assert_eq!(msg.username, "GiftUser");
                assert_just_arrived(&msg);
                let meta = msg.metadata.expect("gift metadata");
                assert_eq!(meta["gift_name"], "Rocket");
                assert_eq!(meta["gift_count"], 5);
                assert_eq!(
                    msg.gift_value,
                    Some(GiftValue::new(100, Coin::BilibiliSilver))
                );
            }
            other => panic!("Unexpected item: {other:?}"),
        }
    }

    #[test]
    fn test_parse_super_chat_emits_super_chat_message() {
        let json = serde_json::json!({
            "cmd": "SUPER_CHAT_MESSAGE",
            "data": {
                "uid": 99,
                "price": 30,
                "time": 60,
                "ts": 1700000000456_i64,
                "message": "Hello",
                "user_info": {
                    "uname": "SCUser"
                }
            }
        });

        let body = serde_json::to_vec(&json).unwrap();
        let item = parse_single_notification(&body).expect("should parse SUPER_CHAT_MESSAGE");

        match item {
            DanmuItem::Message(msg) => {
                assert_eq!(msg.message_type, crate::danmaku::DanmuType::SuperChat);
                assert_eq!(
                    msg.gift_value,
                    Some(GiftValue::new(30_000, Coin::BilibiliGold))
                );
                assert_eq!(msg.user_id, "99");
                assert_eq!(msg.username, "SCUser");
                assert_eq!(msg.content, "Hello");
                assert_just_arrived(&msg);
                let meta = msg.metadata.expect("super chat metadata");
                assert_eq!(meta.get("price").unwrap(), 30);
                assert_eq!(meta.get("keep_time").unwrap(), 60);
            }
            other => panic!("Unexpected item: {other:?}"),
        }
    }

    #[test]
    fn test_parse_room_change_emits_control() {
        let json = serde_json::json!({
            "cmd": "ROOM_CHANGE",
            "data": {
                "title": "New Stream Title",
                "area_name": "Some Area",
                "parent_area_name": "Some Parent"
            }
        });

        let body = serde_json::to_vec(&json).unwrap();
        let item = parse_single_notification(&body).expect("should parse ROOM_CHANGE");

        match item {
            DanmuItem::Control(DanmuControlEvent::RoomInfoChanged {
                title,
                category,
                parent_category,
            }) => {
                assert_eq!(title.as_deref(), Some("New Stream Title"));
                assert_eq!(category.as_deref(), Some("Some Area"));
                assert_eq!(parent_category.as_deref(), Some("Some Parent"));
            }
            other => panic!("Unexpected item: {other:?}"),
        }
    }

    #[test]
    fn test_parse_room_lock_emits_stream_closed() {
        let json = serde_json::json!({
            "cmd": "ROOM_LOCK",
            "data": {
                "message": "room locked"
            }
        });

        let body = serde_json::to_vec(&json).unwrap();
        let item = parse_single_notification(&body).expect("should parse ROOM_LOCK");

        match item {
            DanmuItem::Control(DanmuControlEvent::StreamClosed { message, action }) => {
                assert_eq!(message.as_deref(), Some("room locked"));
                assert_eq!(action, None);
            }
            other => panic!("Unexpected item: {other:?}"),
        }
    }

    #[test]
    fn test_parse_cut_off_emits_stream_closed() {
        let json = serde_json::json!({
            "cmd": "CUT_OFF",
            "data": {
                "msg": "cut off"
            }
        });

        let body = serde_json::to_vec(&json).unwrap();
        let item = parse_single_notification(&body).expect("should parse CUT_OFF");

        match item {
            DanmuItem::Control(DanmuControlEvent::StreamClosed { message, action }) => {
                assert_eq!(message.as_deref(), Some("cut off"));
                assert_eq!(action, None);
            }
            other => panic!("Unexpected item: {other:?}"),
        }
    }

    /// Real integration test - connects to an actual Bilibili live room
    /// Run with: cargo test --package platforms-parser bilibili::danmu::tests::test_real_connection -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn test_real_connection() {
        use crate::danmaku::DanmuProvider;
        use crate::danmaku::websocket::WebSocketDanmuProvider;
        use crate::extractor::default::default_client;

        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .try_init()
            .ok();

        let provider = WebSocketDanmuProvider::new(BilibiliDanmu, default_client());
        let room_id = "1721766859";

        println!("Connecting to Bilibili room: {}", room_id);
        let mut items = match provider.connect(room_id, ConnectionConfig::default()).await {
            Ok(items) => items,
            Err(e) => {
                eprintln!("Failed to connect: {}", e);
                return;
            }
        };

        // Receive messages for 60 seconds
        let start = std::time::Instant::now();
        let mut message_count = 0;

        while start.elapsed() < Duration::from_secs(60) {
            match tokio::time::timeout(Duration::from_millis(500), items.recv()).await {
                Ok(Some(item)) => match item {
                    crate::danmaku::DanmuItem::Message(msg) => {
                        println!("[{:?}] {}: {}", msg.message_type, msg.username, msg.content);
                        message_count += 1;
                    }
                    crate::danmaku::DanmuItem::Control(control) => {
                        println!("[control] {:?}", control);
                    }
                    crate::danmaku::DanmuItem::Established => println!("[established]"),
                },
                Ok(None) => {
                    println!("Stream closed by provider");
                    break;
                }
                Err(_) => {
                    // No message within the window; keep waiting until the 60s
                    // budget is spent.
                }
            }
        }

        println!("Received {} messages", message_count);
    }
}
