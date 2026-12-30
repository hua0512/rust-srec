//! Douyu (斗鱼) danmu provider.
//!
//! Implements danmu collection for the Douyu streaming platform using the generic
//! WebSocket provider with STT (Serialized Text Transport) protocol for message encoding/decoding.
//!
//! Gifts reach guests, as `dgb` for one recipient or `bdgb` for several, never
//! as both. Not recorded:
//!
//! - `audiosocial_all_seats_gift`, which repeats gifts that also arrive as `dgb`.
//! - Noble titles (`anbc`, `rnewbc`) and diamond fan memberships (`dfobc`,
//!   `dfrbc`), which also announce purchases made in other rooms.

use bytes::Bytes;
use reqwest::Client;
use std::time::Duration;
use tokio_tungstenite::tungstenite::protocol::Message;
use tracing::debug;

use crate::danmaku::websocket::ws_headers_origin_referer_ua;
use crate::danmaku::websocket::{
    ConnectionInputs, DanmuProtocol, DanmuProtocolFactory, DanmuProtocolOutput,
};
use crate::danmaku::{
    Coin, DanmakuError, DanmuHistory, DanmuItem, DanmuMessage, GiftValue, Result,
};
use crate::extractor::default::DEFAULT_UA;
use crate::extractor::platforms::douyu::stt;
use crate::extractor::utils::capture_group_1_owned;
use tokio_tungstenite::tungstenite::http::HeaderMap;

use super::URL_REGEX;
use super::danmu_models::{
    DouyuChatMessage, DouyuGiftMessage, DouyuMessageType, create_join_group_message,
    create_login_message,
};
use super::gift_prices::GiftPrices;
use super::stt::{SttMap, create_packet, parse_packets, stt_decode, stt_message_type};

/// Douyu WebSocket server URL
const DOUYU_WS_URL: &str = "wss://danmuproxy.douyu.com:8502/";

/// Heartbeat interval in seconds (Douyu requires heartbeat every 45 seconds)
const HEARTBEAT_INTERVAL_SECS: u64 = 45;

/// Default group ID for joining the main danmu group
const DEFAULT_GROUP_ID: i32 = -9999;

/// Douyu chat.
#[derive(Default)]
pub(crate) struct DouyuDanmu {
    /// Gift prices looked up by every connection.
    gift_prices: GiftPrices,
}

/// Douyu Danmu Protocol Implementation
pub(crate) struct DouyuDanmuProtocol {
    client: Client,
    history: DanmuHistory,
    gift_prices: GiftPrices,
}

impl DouyuDanmuProtocol {
    fn new(connection: ConnectionInputs, gift_prices: GiftPrices) -> Self {
        Self {
            client: connection.client,
            history: connection.history,
            gift_prices,
        }
    }

    /// Parse chat messages from STT payload.
    fn parse_chat_message(map: &SttMap<'_>) -> Option<DanmuMessage> {
        let chat = DouyuChatMessage::from_map(map)?;

        let mut danmu = DanmuMessage::chat(&chat.id, &chat.uid, &chat.nickname, &chat.content)
            .with_timestamp(jiff::Timestamp::now());

        if let Some(color) = chat.color {
            danmu = danmu.with_color(color);
        }

        // Add metadata
        danmu = danmu
            .with_metadata("level", serde_json::json!(chat.level))
            .with_metadata("room_id", serde_json::json!(chat.room_id));

        if let Some(badge_name) = chat.badge_name {
            danmu = danmu.with_metadata("badge_name", serde_json::json!(badge_name));
        }
        if let Some(badge_level) = chat.badge_level {
            danmu = danmu.with_metadata("badge_level", serde_json::json!(badge_level));
        }
        if let Some(platform) = chat.platform {
            danmu = danmu.with_metadata("platform", serde_json::json!(platform));
        }
        if let Some(noble_level) = chat.noble_level {
            danmu = danmu.with_metadata("noble_level", serde_json::json!(noble_level));
        }

        Some(danmu)
    }

    /// Parse gift messages from STT payload.
    ///
    /// Each message of a combo repeats its running total, and Douyu leaves some
    /// of them out for everyone. Recording what the total grew by counts those
    /// too, which adding up the batches would not.
    async fn parse_gift_message(&self, map: &SttMap<'_>) -> Option<DanmuMessage> {
        let gift = DouyuGiftMessage::from_map(map)?;
        let sender = gift.uid.parse().unwrap_or_default();
        let count = gift
            .recipients
            .iter()
            .map(|recipient| {
                self.history.advance_restarting_combo(
                    sender,
                    gift.combo_kind(recipient),
                    recipient.combo_total,
                )
            })
            .fold(0, u32::saturating_add);
        if count == 0 {
            return None;
        }

        // Backpack items can be free, and Douyu does not say which are: the
        // price lookup gives free ones a price too.
        let price = match gift.backpack_id {
            Some(_) => None,
            None => self.gift_prices.price(&self.client, gift.gift_id).await,
        };
        let danmu = DanmuMessage::gift(
            gift.gift_id.to_string(),
            gift.uid,
            gift.nickname,
            gift.gift_name,
            count,
        );
        Some(match price {
            Some(price) => danmu.with_gift_value(GiftValue::new(price, Coin::DouyuFinCent)),
            None => danmu,
        })
    }
}

impl DanmuProtocolFactory for DouyuDanmu {
    type Protocol = DouyuDanmuProtocol;

    fn platform(&self) -> &str {
        "douyu"
    }

    /// Logs in with the room id alone, as a guest.
    fn uses_account(&self) -> bool {
        false
    }

    fn supports_url(&self, url: &str) -> bool {
        URL_REGEX.is_match(url)
    }

    fn room_id_extras(&self) -> &'static [&'static str] {
        &["rid"]
    }

    fn extract_room_id(&self, url: &str) -> Option<String> {
        capture_group_1_owned(&URL_REGEX, url)
    }

    fn create_protocol(&self, connection: ConnectionInputs) -> Self::Protocol {
        DouyuDanmuProtocol::new(connection, self.gift_prices.clone())
    }
}

impl DanmuProtocol for DouyuDanmuProtocol {
    async fn websocket_url(&mut self, _room_id: &str) -> Result<String> {
        Ok(DOUYU_WS_URL.to_string())
    }

    fn headers(&self, _room_id: &str) -> HeaderMap {
        ws_headers_origin_referer_ua("https://www.douyu.com", "https://www.douyu.com", DEFAULT_UA)
    }

    async fn handshake_messages(&mut self, room_id: &str) -> Result<Vec<Message>> {
        // Create login and join group messages
        let login_msg = create_login_message(room_id);
        let join_group_msg = create_join_group_message(room_id, DEFAULT_GROUP_ID);

        debug!("Douyu login message: {}", login_msg);
        debug!("Douyu join group message: {}", join_group_msg);

        // Create binary packets
        let login_packet = create_packet(&login_msg);
        let join_group_packet = create_packet(&join_group_msg);

        Ok(vec![
            Message::Binary(login_packet),
            Message::Binary(join_group_packet),
        ])
    }

    fn heartbeat_message(&self) -> Option<Message> {
        Some(Message::Binary(Bytes::from(stt::HEARTBEAT)))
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
                let packets = parse_packets(data);
                let mut items = Vec::new();

                for payload in packets {
                    // Only chat and gifts are decoded; every other type is
                    // dispatched on its `type` field alone, so uenter,
                    // ranklist and the like never build a map.
                    let msg_type = stt_message_type(&payload)
                        .map(DouyuMessageType::from_str)
                        .unwrap_or(DouyuMessageType::Unknown);

                    match msg_type {
                        DouyuMessageType::ChatMsg => {
                            let map = stt_decode(&payload);
                            if let Some(danmu) = Self::parse_chat_message(&map) {
                                items.push(DanmuItem::Message(danmu));
                            }
                        }
                        DouyuMessageType::Gift => {
                            let map = stt_decode(&payload);
                            if let Some(danmu) = self.parse_gift_message(&map).await {
                                items.push(DanmuItem::Message(danmu));
                            }
                        }
                        DouyuMessageType::LoginRes => {
                            debug!("Douyu login response received");
                        }
                        DouyuMessageType::KeepAlive => {
                            debug!("Douyu keepalive received");
                        }
                        // DouyuMessageType::UserEnter => {
                        //     // Optionally handle user enter events
                        //     debug!("User entered room: {:?}", map.get("nn"));
                        // }
                        _ => {
                            // Ignore other message types
                        }
                    }
                }

                Ok(items.into())
            }
            Message::Text(text) => {
                debug!("Received text message: {}", text);
                Ok(DanmuProtocolOutput::default())
            }
            Message::Ping(_) => {
                debug!("Received ping");
                Ok(DanmuProtocolOutput::default())
            }
            Message::Pong(_) => {
                debug!("Received pong");
                Ok(DanmuProtocolOutput::default())
            }
            Message::Close(frame) => {
                debug!("Received close frame: {:?}", frame);
                Err(DanmakuError::connection("Connection closed by server"))
            }
            _ => Ok(DanmuProtocolOutput::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::gift_prices;
    use super::*;

    #[test]
    fn test_parse_chat_message() {
        use super::super::stt::stt_decode;

        let payload = "type@=chatmsg/rid@=123456/uid@=user123/nn@=TestUser/txt@=Hello World!/level@=10/cid@=msg001/col@=0/";
        let map = stt_decode(payload);

        let danmu = DouyuDanmuProtocol::parse_chat_message(&map).unwrap();

        assert_eq!(danmu.id, "msg001");
        assert_eq!(danmu.user_id, "user123");
        assert_eq!(danmu.username, "TestUser");
        assert_eq!(danmu.content, "Hello World!");
    }

    #[tokio::test]
    async fn records_every_gift_of_a_combo_with_its_price() {
        let mut protocol =
            DouyuDanmuProtocol::new(ConnectionInputs::default(), GiftPrices::default());
        for (gift_id, price) in [
            (101, r#"{"price":600,"priceType":"YUCHI"}"#),
            (102, r#"{"price":100,"priceType":"YUWAN"}"#),
        ] {
            let body = format!(
                r#"{{"error":0,"data":{{"giftList":[{{"id":{gift_id},"priceInfo":{price}}}]}}}}"#
            );
            let price = gift_prices::parse(body.as_bytes()).unwrap();
            protocol.gift_prices.insert(gift_id, price);
        }
        assert_eq!(
            gift_prices::parse(br#"{"data":{},"error":0}"#).unwrap(),
            None,
            "a gift Douyu does not know"
        );
        let card = Some(GiftValue::new(600, Coin::DouyuFinCent));

        // (sender, gift and item ids, batch, recipient, combo total), new
        // gifts, price of one
        let cases = [
            (("1", "gfid@=101", 1, 50, 1), 1, card),
            (("1", "gfid@=101", 1, 50, 2), 1, card),
            // Douyu left out the messages for 3 and 4.
            (("1", "gfid@=101", 1, 50, 5), 3, card),
            // Combos of another sender and to another recipient are separate.
            (("2", "gfid@=101", 1, 50, 1), 1, card),
            (("1", "gfid@=101", 1, 51, 3), 3, card),
            (("1", "gfid@=101", 1, 50, 6), 1, card),
            // The same gift again, as a new combo.
            (("1", "gfid@=101", 1, 50, 1), 1, card),
            (("1", "gfid@=101", 1, 50, 1), 1, card),
            // Batches count as one combo per size.
            (("1", "gfid@=101", 20, 50, 20), 20, card),
            (("1", "gfid@=101", 20, 50, 40), 20, card),
            // Bought with a currency that is free.
            (("1", "gfid@=102", 1, 50, 1), 1, None),
            // From the backpack, once with and once without a gift id.
            (("1", "gfid@=101/pid@=7", 1, 50, 1), 1, None),
            (("1", "gfid@=0/pid@=8", 1, 50, 1), 1, None),
            (("1", "gfid@=0/pid@=9", 1, 50, 1), 1, None),
        ]
        .map(|((uid, ids, batch, recipient, total), count, value)| {
            let fields =
                format!("type@=dgb/{ids}/gfcnt@={batch}/receive_uid@={recipient}/hits@={total}");
            (uid, fields, count, value)
        });
        // One message for several recipients, each with their number of batches.
        let to_several = [
            ("gfid@=101/pid@=0", 10, [(60, 1), (61, 1)], 20, card),
            ("gfid@=101/pid@=0", 10, [(60, 2), (61, 3)], 30, card),
            ("gfid@=7/pid@=7", 1, [(60, 1), (61, 1)], 2, None),
        ]
        .map(|(ids, batch, recipients, count, value)| {
            let list: String = recipients
                .iter()
                .map(|(uid, batches)| {
                    stt::stt_escape(&format!("uid@={uid}/nn@=a@Sb/bcnt@={batches}/")) + "/"
                })
                .collect();
            let list = stt::stt_escape(&list);
            let fields = format!("type@=bdgb/{ids}/gfcnt@={batch}/rlist@={list}");
            ("3", fields, count, value)
        });

        for (uid, fields, count, value) in cases.into_iter().chain(to_several) {
            let payload = format!("{fields}/rid@=5/uid@={uid}/nn@=Ann/gfn@=Card/");
            let (items, _) = protocol
                .decode_message(&Message::Binary(create_packet(&payload)), "5")
                .await
                .unwrap()
                .into_parts();
            let [DanmuItem::Message(gift)] = items.as_slice() else {
                panic!("{payload}: expected one gift");
            };
            let metadata = gift.metadata.as_ref().unwrap();
            assert_eq!(metadata["gift_name"], "Card", "{payload}");
            assert_eq!(metadata["gift_count"], count, "{payload}");
            assert_eq!(gift.gift_value, value, "{payload}");
            assert_eq!((&*gift.user_id, &*gift.username), (uid, "Ann"));
        }
    }

    /// Real integration test - connects to an actual Douyu live room
    /// Run with:
    ///   cargo test -p platforms-parser douyu::danmu::tests::test_real_connection --features tls-native-fallback -- --ignored --nocapture
    #[tokio::test]
    #[ignore] // Requires network access and a live room
    async fn test_real_connection() {
        use crate::danmaku::websocket::WebSocketDanmuProvider;
        use crate::danmaku::{ConnectionConfig, DanmuProvider};
        use crate::extractor::default::default_client;

        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .try_init()
            .ok();

        let provider = WebSocketDanmuProvider::new(DouyuDanmu::default(), default_client());
        let room_id = "178432";

        let mut items = provider
            .connect(room_id, ConnectionConfig::default())
            .await
            .expect("Failed to connect");

        // Receive messages
        let mut message_count = 0;
        let max_messages = 20;
        let timeout = tokio::time::Duration::from_secs(60);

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
                            println!("[control] {:?}", control);
                        }
                        crate::danmaku::DanmuItem::Established => println!("[established]"),
                    },
                    None => {
                        println!("Stream closed by provider");
                        break;
                    }
                }

                if message_count >= max_messages {
                    println!("Received {} messages, stopping", max_messages);
                    break;
                }
            }
        })
        .await;

        match result {
            Ok(_) => println!("Test completed successfully"),
            Err(_) => println!("Test timed out after {:?}", timeout),
        }

        println!("Total messages received: {}", message_count);
    }
}
