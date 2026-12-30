//! Twitch danmu (chat) provider.
//!
//! Implements danmu collection for the Twitch streaming platform using IRC over WebSocket.

use std::borrow::Cow;
use std::time::Duration;

use bytes::Bytes;
use rustc_hash::FxHashMap;
use tokio_tungstenite::tungstenite::protocol::Message;
use tracing::debug;

use crate::danmaku::websocket::{
    ConnectionInputs, DanmuProtocol, DanmuProtocolFactory, DanmuProtocolOutput,
};
use crate::danmaku::{Coin, DanmuItem, DanmuMessage, GiftValue, Result};

use super::URL_REGEX;
use crate::extractor::utils::capture_group_1;

/// Twitch WebSocket IRC server URL
const TWITCH_WS_URL: &str = "wss://irc-ws.chat.twitch.tv:443";

/// Twitch only sends its own IRC `PING` about every 5 minutes, so a quiet
/// channel is otherwise silent. Its answers to these show the connection works.
const HEARTBEAT_INTERVAL_SECS: u64 = 60;

/// Prices of one month in the US, US$5.99, US$9.99 and US$24.99, in Bits at the
/// US$1.40 for 100 that [`Coin::TwitchBit`] is valued at. Subscriptions are sold
/// for money at prices that depend on the country, and the chat does not say
/// what was paid. Bits let them be added to the cheers of the same viewer.
const TIER_1_BITS: u64 = 428;
const TIER_2_BITS: u64 = 714;
const TIER_3_BITS: u64 = 1785;

/// Twitch chat.
pub(crate) struct TwitchDanmu;

/// Twitch Danmu Protocol Implementation using WebSocket IRC
pub(crate) struct TwitchDanmuProtocol;

impl TwitchDanmuProtocol {
    /// Generate random anonymous username
    fn generate_anonymous_nick() -> String {
        let random_num: u32 = rand::random::<u32>() % 100000;
        format!("justinfan{}", random_num)
    }

    /// Unescape IRCv3 tag value escapes (`\:`, `\s`, `\\`, `\r`, `\n`).
    fn unescape_irc_tag(val: &str) -> Cow<'_, str> {
        if !val.contains('\\') {
            return Cow::Borrowed(val);
        }
        let mut out = String::with_capacity(val.len());
        let mut chars = val.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some(':') => out.push(';'),
                    Some('s') => out.push(' '),
                    Some('\\') => out.push('\\'),
                    Some('r') => out.push('\r'),
                    Some('n') => out.push('\n'),
                    Some(other) => out.push(other),
                    None => break,
                }
            } else {
                out.push(ch);
            }
        }
        Cow::Owned(out)
    }

    /// The messages of an IRC line: what a viewer typed, and the Bits or
    /// subscription that came with it, as a gift.
    fn parse_irc_message(line: &str) -> Vec<DanmuMessage> {
        let Some(line) = IrcLine::parse(line) else {
            return Vec::new();
        };
        let chat = line.text.filter(|text| !text.is_empty()).map(|text| {
            let mut chat = DanmuMessage::chat(&line.id, &line.user_id, &line.username, text);
            if let Some(color) = line.tag("color") {
                chat = chat.with_color(color);
            }
            if let Some(badges) = line.tag("badges") {
                chat = chat.with_metadata("badges", serde_json::json!(badges));
            }
            chat
        });
        let gift = match line.command {
            "PRIVMSG" => line.bits(),
            _ => line.subscription(),
        };
        chat.into_iter().chain(gift).collect()
    }
}

/// A `PRIVMSG`, which is a chat message, or a `USERNOTICE`, which is an event in
/// the chat such as a subscription. Announcements and what viewers write when
/// they share a resubscription or watch streak are the text of a `USERNOTICE`.
struct IrcLine<'a> {
    tags: FxHashMap<&'a str, &'a str>,
    command: &'a str,
    text: Option<&'a str>,
    id: String,
    user_id: String,
    username: String,
}

impl<'a> IrcLine<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let mut tags: FxHashMap<&str, &str> = FxHashMap::default();
        let remaining = if let Some(rest) = line.strip_prefix('@') {
            let (tag_str, rem) = rest.split_once(' ')?;
            tags.extend(tag_str.split(';').filter_map(|tag| tag.split_once('=')));
            rem.trim_start_matches(' ')
        } else {
            line
        };

        let (prefix, remaining) = if let Some(rest) = remaining.strip_prefix(':') {
            let (pfx, rem) = rest.split_once(' ')?;
            (Some(pfx), rem.trim_start_matches(' '))
        } else {
            (None, remaining)
        };

        let (command, remaining) = remaining.split_once(' ')?;
        // The server sends a `USERNOTICE`, so its prefix does not name the user.
        let login = match command {
            "PRIVMSG" => prefix.and_then(|prefix| prefix.split('!').next()),
            "USERNOTICE" => tags.get("login").copied(),
            _ => return None,
        }
        .filter(|login| !login.is_empty())
        .unwrap_or("unknown");

        let text = remaining
            .trim_start_matches(' ')
            .split_once(' ')
            .map(|(_channel, text)| {
                let text = text.trim_start_matches(' ');
                text.strip_prefix(':').unwrap_or(text).trim()
            });

        let mut line = Self {
            tags,
            command,
            text,
            id: String::new(),
            user_id: String::new(),
            username: String::new(),
        };
        line.id = line
            .tag("id")
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        line.user_id = line.tag("user-id").unwrap_or_else(|| login.to_string());
        line.username = line
            .tag("display-name")
            .unwrap_or_else(|| login.to_string());
        Some(line)
    }

    /// The unescaped value of a tag that is present and not empty.
    fn tag(&self, name: &str) -> Option<String> {
        self.tags
            .get(name)
            .filter(|value| !value.is_empty())
            .map(|value| TwitchDanmuProtocol::unescape_irc_tag(value).into_owned())
    }

    fn count(&self, name: &str) -> Option<u32> {
        self.tags.get(name)?.parse().ok().filter(|&count| count > 0)
    }

    /// The Bits of a chat message that cheers.
    fn bits(&self) -> Option<DanmuMessage> {
        let bits = self.count("bits")?;
        Some(
            self.gift("bits", "Bits", bits)
                .with_gift_value(GiftValue::new(1, Coin::TwitchBit)),
        )
    }

    /// The months of a subscription that somebody bought or gave away.
    ///
    /// Several gifts at once come as a `submysterygift` with their number and a
    /// `subgift` for each recipient, so only the latter count. In a shared chat,
    /// subscriptions to the other channels come as `sharedchatnotice`.
    fn subscription(&self) -> Option<DanmuMessage> {
        let (kind, months) = match *self.tags.get("msg-id")? {
            // The gift itself has already been counted.
            "sub" | "resub" if self.tags.get("msg-param-was-gifted") == Some(&"true") => {
                return None;
            }
            // Several months bought at once are announced one by one.
            "sub" | "resub" => ("Sub", 1),
            "subgift" => ("Gift Sub", self.count("msg-param-gift-months").unwrap_or(1)),
            _ => return None,
        };
        let (plan, bits) = match *self.tags.get("msg-param-sub-plan")? {
            "Prime" => ("Prime", None),
            "1000" => ("Tier 1", Some(TIER_1_BITS)),
            "2000" => ("Tier 2", Some(TIER_2_BITS)),
            "3000" => ("Tier 3", Some(TIER_3_BITS)),
            _ => return None,
        };
        let gift = self.gift("sub", &format!("{kind} ({plan})"), months);
        // Twitch adds free subscriptions of its own to some gifts, sent by its
        // account.
        let from_twitch = self.tags.get("login") == Some(&"twitch");
        Some(match bits.filter(|_| !from_twitch) {
            Some(bits) => gift.with_gift_value(GiftValue::new(bits, Coin::TwitchBit)),
            None => gift,
        })
    }

    fn gift(&self, suffix: &str, name: &str, count: u32) -> DanmuMessage {
        let id = format!("{}-{suffix}", self.id);
        DanmuMessage::gift(id, &self.user_id, &self.username, name, count)
    }
}

impl DanmuProtocolFactory for TwitchDanmu {
    type Protocol = TwitchDanmuProtocol;

    fn platform(&self) -> &str {
        "twitch"
    }

    /// Joins as `justinfan…`, the guest name that may read any chat.
    fn uses_account(&self) -> bool {
        false
    }

    fn supports_url(&self, url: &str) -> bool {
        URL_REGEX.is_match(url)
    }

    fn room_id_extras(&self) -> &'static [&'static str] {
        &[]
    }

    fn extract_room_id(&self, url: &str) -> Option<String> {
        capture_group_1(&URL_REGEX, url).map(str::to_lowercase)
    }

    fn create_protocol(&self, _connection: ConnectionInputs) -> Self::Protocol {
        TwitchDanmuProtocol
    }
}

impl DanmuProtocol for TwitchDanmuProtocol {
    async fn websocket_url(&mut self, _room_id: &str) -> Result<String> {
        Ok(TWITCH_WS_URL.to_string())
    }

    async fn handshake_messages(&mut self, room_id: &str) -> Result<Vec<Message>> {
        let mut messages = Vec::new();

        // Request Twitch capabilities for tags and commands
        messages.push(Message::Text(
            "CAP REQ :twitch.tv/tags twitch.tv/commands".into(),
        ));

        messages.push(Message::Text("PASS oauth:".into()));
        let nick = Self::generate_anonymous_nick();
        messages.push(Message::Text(format!("NICK {}", nick).into()));

        // Join channel
        let channel = if room_id.starts_with('#') {
            room_id.to_string()
        } else {
            format!("#{}", room_id.to_lowercase())
        };
        messages.push(Message::Text(format!("JOIN {}", channel).into()));

        Ok(messages)
    }

    fn heartbeat_message(&self) -> Option<Message> {
        Some(Message::Ping(Bytes::new()))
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
            Message::Text(text) => Ok(Self::decode_text(text)),
            Message::Binary(data) => {
                // Twitch IRC uses text, but handle binary just in case
                if let Ok(text) = std::str::from_utf8(data) {
                    Ok(Self::decode_text(text))
                } else {
                    Ok(DanmuProtocolOutput::default())
                }
            }
            Message::Ping(data) => Ok(DanmuProtocolOutput::outbound(vec![Message::Pong(
                data.clone(),
            )])),
            _ => Ok(DanmuProtocolOutput::default()),
        }
    }
}

impl TwitchDanmuProtocol {
    fn decode_text(text: &str) -> DanmuProtocolOutput {
        let mut items = Vec::new();
        let mut outbound = Vec::new();

        // Handle each line (Twitch may send multiple messages in one frame)
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }

            // Handle PING - respond with PONG
            if trimmed.starts_with("PING") {
                let pong_data = trimmed.strip_prefix("PING ").unwrap_or(":tmi.twitch.tv");
                let pong = format!("PONG {}", pong_data);
                debug!("Sending PONG: {}", pong);
                outbound.push(Message::Text(pong.into()));
                continue;
            }

            items.extend(
                Self::parse_irc_message(trimmed)
                    .into_iter()
                    .map(DanmuItem::Message),
            );
        }

        DanmuProtocolOutput::new(items, outbound)
    }
}

#[cfg(test)]
mod tests {
    use crate::danmaku::{ConnectionConfig, DanmuType};

    use super::*;

    #[test]
    fn test_parse_irc_message() {
        let line = "@badge-info=;badges=broadcaster/1;color=#FF0000;display-name=TestUser;emotes=;id=abc123;mod=0;room-id=12345;subscriber=0;tmi-sent-ts=1234567890;turbo=0;user-id=67890;user-type= :testuser!testuser@testuser.tmi.twitch.tv PRIVMSG #channel :Hello world!";

        let messages = TwitchDanmuProtocol::parse_irc_message(line);
        let [msg] = messages.as_slice() else {
            panic!("expected one message, got {messages:?}");
        };
        assert_eq!(msg.username, "TestUser");
        assert_eq!(msg.user_id, "67890");
        assert_eq!(msg.content, "Hello world!");
        assert_eq!(msg.message_type, DanmuType::Chat);
    }

    #[tokio::test]
    async fn ping_returns_pong_as_outbound_protocol_frame() {
        let mut protocol = TwitchDanmuProtocol;
        let output = protocol
            .decode_message(&Message::Text("PING :tmi.twitch.tv".into()), "channel")
            .await
            .expect("decode ping");
        let (items, outbound) = output.into_parts();

        assert!(items.is_empty());
        assert_eq!(outbound.len(), 1);
        assert_eq!(outbound[0], Message::Text("PONG :tmi.twitch.tv".into()));
    }

    #[test]
    fn a_cheer_is_recorded_as_its_message_and_a_gift_of_bits() {
        let line = "@badge-info=;badges=bits/100;bits=100;color=#FF0000;display-name=Cheerer;emotes=;id=abc123;mod=0;room-id=12345;subscriber=0;tmi-sent-ts=1234567890;turbo=0;user-id=67890;user-type= :cheerer!cheerer@cheerer.tmi.twitch.tv PRIVMSG #channel :cheer100 Great stream!";

        let (items, _) = TwitchDanmuProtocol::decode_text(line).into_parts();
        let [DanmuItem::Message(chat), DanmuItem::Message(gift)] = items.as_slice() else {
            panic!("expected a message and a gift, got {items:?}");
        };
        assert_eq!(chat.message_type, DanmuType::Chat);
        assert_eq!(chat.content, "cheer100 Great stream!");
        assert_eq!(gift.message_type, DanmuType::Gift);
        for message in [chat, gift] {
            assert_eq!(message.user_id, "67890");
            assert_eq!(message.username, "Cheerer");
        }
        let metadata = gift.metadata.as_ref().unwrap();
        assert_eq!(metadata["gift_name"], "Bits");
        assert_eq!(metadata["gift_count"], 100);
        assert_eq!(gift.gift_value, Some(GiftValue::new(1, Coin::TwitchBit)));
    }

    #[test]
    fn irc_parser_unescapes_ircv3_tags_and_rejects_non_privmsg() {
        let escaped = r"@display-name=Alice\sBob\:Jr\\III;id=msg-1;user-id=42 :alice!alice@alice.tmi.twitch.tv PRIVMSG #chan :hello :there";
        let msg = TwitchDanmuProtocol::parse_irc_message(escaped).remove(0);
        assert_eq!(msg.username, r"Alice Bob;Jr\III");
        assert_eq!(msg.user_id, "42");
        assert_eq!(msg.id, "msg-1");
        assert_eq!(msg.content, "hello :there");

        // A NOTICE whose trailing text mentions "PRIVMSG" must not be parsed as chat.
        let notice = ":tmi.twitch.tv NOTICE #chan :Do not spoof PRIVMSG #chan :fake";
        assert!(TwitchDanmuProtocol::parse_irc_message(notice).is_empty());
    }

    /// Name, count and the Bits that one is worth.
    type Gift = (String, u64, Option<u64>);

    /// The text and the gift of a `USERNOTICE` line.
    fn notice(tags: &str, text: &str) -> (Option<String>, Option<Gift>) {
        let line = format!(
            "@color=#FF0000;display-name=Viewer;id=n1;login=viewer;user-id=42;{tags} :tmi.twitch.tv USERNOTICE #chan{text}"
        );
        let (mut chat, mut gift) = (None, None);
        for message in TwitchDanmuProtocol::parse_irc_message(&line) {
            assert_eq!(message.user_id, "42");
            assert_eq!(message.username, "Viewer");
            if message.message_type == DanmuType::Chat {
                chat = Some(message.content);
            } else {
                let metadata = message.metadata.unwrap();
                gift = Some((
                    metadata["gift_name"].as_str().unwrap().to_owned(),
                    metadata["gift_count"].as_u64().unwrap(),
                    message.gift_value.map(|value| value.coins),
                ));
            }
        }
        (chat, gift)
    }

    #[test]
    fn subscriptions_are_gifts_and_what_viewers_write_with_them_is_chat() {
        let gift = |name: &str, count, bits| Some((name.to_owned(), count, bits));
        for (tags, text, expected_chat, expected_gift) in [
            (
                "msg-id=resub;msg-param-multimonth-duration=6;msg-param-sub-plan=1000;msg-param-was-gifted=false",
                " :Great stream",
                Some("Great stream"),
                gift("Sub (Tier 1)", 1, Some(TIER_1_BITS)),
            ),
            (
                "msg-id=sub;msg-param-sub-plan=Prime;msg-param-was-gifted=false",
                "",
                None,
                gift("Sub (Prime)", 1, None),
            ),
            (
                "msg-id=resub;msg-param-sub-plan=1000;msg-param-was-gifted=true",
                " :thanks for the gift",
                Some("thanks for the gift"),
                None,
            ),
            (
                "msg-id=subgift;msg-param-gift-months=3;msg-param-sub-plan=3000",
                "",
                None,
                gift("Gift Sub (Tier 3)", 3, Some(TIER_3_BITS)),
            ),
            // Repeats the `subgift` of every recipient.
            (
                "msg-id=submysterygift;msg-param-mass-gift-count=5;msg-param-sub-plan=1000",
                "",
                None,
                None,
            ),
            // For another channel of a shared chat.
            (
                "msg-id=sharedchatnotice;msg-param-gift-months=1;msg-param-sub-plan=1000;source-msg-id=subgift",
                "",
                None,
                None,
            ),
            (
                "msg-id=announcement",
                " :Hello all",
                Some("Hello all"),
                None,
            ),
        ] {
            assert_eq!(
                notice(tags, text),
                (expected_chat.map(str::to_owned), expected_gift),
                "{tags}"
            );
        }
    }

    #[test]
    fn subscriptions_that_twitch_adds_to_a_gift_have_no_price() {
        let line = "@display-name=Twitch;id=n1;login=twitch;msg-id=subgift;msg-param-gift-months=1;msg-param-sub-plan=1000;user-id=12826 :tmi.twitch.tv USERNOTICE #chan";
        let messages = TwitchDanmuProtocol::parse_irc_message(line);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].message_type, DanmuType::Gift);
        assert_eq!(messages[0].gift_value, None);
    }

    /// Real integration test - connects to an actual Twitch channel
    /// Run with: cargo test --package platforms-parser twitch::danmu::tests::test_real_connection -- --ignored --nocapture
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

        let provider = WebSocketDanmuProvider::new(TwitchDanmu, default_client());
        let channel = "dota2ti";
        println!("Connecting to Twitch channel: {}", channel);
        let mut items = provider
            .connect(channel, ConnectionConfig::default())
            .await
            .expect("Failed to connect");
        println!("Connected to Twitch channel #{}", channel);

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
                    // No message within the window; keep waiting until the
                    // 60s budget is spent.
                }
            }
        }

        println!("Received {} messages", message_count);
    }
}
