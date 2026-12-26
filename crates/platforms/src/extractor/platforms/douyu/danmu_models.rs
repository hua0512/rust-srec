//! Douyu danmu message models.
//!
//! Defines message types and structures used in the Douyu danmu protocol.

use std::hash::{Hash, Hasher};
use std::str::FromStr;

use rustc_hash::{FxHashMap, FxHasher};

use super::stt::{SttMap, stt_decode, stt_encode, stt_unescape};

/// Message types used in the Douyu danmu protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DouyuMessageType {
    /// Login request message
    LoginReq,
    /// Login response message
    LoginRes,
    /// Join group request message
    JoinGroup,
    /// Heartbeat message (client -> server)
    Heartbeat,
    /// Keepalive message (server -> client)
    KeepAlive,
    /// Chat message
    ChatMsg,
    /// Gift message, to one recipient (`dgb`) or to several at once (`bdgb`)
    Gift,
    /// User enter room
    UserEnter,
    /// Unknown message type
    Unknown,
}

impl DouyuMessageType {
    /// Parse message type from STT type field.
    pub fn from_str(s: &str) -> Self {
        match s {
            "loginreq" => Self::LoginReq,
            "loginres" => Self::LoginRes,
            "joingroup" => Self::JoinGroup,
            "mrkl" => Self::Heartbeat,
            "keeplive" | "pingreq" => Self::KeepAlive,
            "chatmsg" => Self::ChatMsg,
            "dgb" | "bdgb" => Self::Gift,
            "uenter" => Self::UserEnter,
            _ => Self::Unknown,
        }
    }
}

/// Create a login request message.
///
/// # Arguments
/// * `room_id` - The room ID to join
///
/// # Returns
/// STT-encoded login request string
pub fn create_login_message(room_id: &str) -> String {
    let mut map = FxHashMap::default();
    map.insert("type", "loginreq");
    map.insert("roomid", room_id);
    stt_encode(&map)
}

/// Create a join group request message.
///
/// # Arguments
/// * `room_id` - The room ID
/// * `gid` - Group ID (usually -9999 for main group)
///
/// # Returns
/// STT-encoded join group request string
pub fn create_join_group_message(room_id: &str, gid: i32) -> String {
    let gid_str = gid.to_string();
    let mut map = FxHashMap::default();
    map.insert("type", "joingroup");
    map.insert("rid", room_id);
    map.insert("gid", &gid_str);

    stt_encode(&map)
}

/// Parsed chat message from Douyu.
#[derive(Debug, Clone)]
pub struct DouyuChatMessage {
    /// Message ID
    pub id: String,
    /// Sender's nickname
    pub nickname: String,
    /// Sender's user ID
    pub uid: String,
    /// Chat content
    pub content: String,
    /// User level
    pub level: u32,
    /// Room ID
    pub room_id: String,
    /// Badge name (fan card name)
    pub badge_name: Option<String>,
    /// Badge level
    pub badge_level: Option<u32>,
    /// Platform (e.g., "pc_web", "android", "ios")
    pub platform: Option<String>,
    /// Noble level (贵族等级)
    pub noble_level: Option<u32>,
    /// Color (hex string)
    pub color: Option<String>,
}

impl DouyuChatMessage {
    /// Parse a chat message from decoded STT map.
    pub fn from_map(map: &SttMap<'_>) -> Option<Self> {
        // Required fields
        let nickname = map.get("nn")?.to_string();
        let content = map.get("txt")?.to_string();

        // Optional fields with defaults
        let id = map.get("cid").map(|s| s.to_string()).unwrap_or_default();
        let uid = map.get("uid").map(|s| s.to_string()).unwrap_or_default();
        let room_id = map.get("rid").map(|s| s.to_string()).unwrap_or_default();
        let level = map.get("level").and_then(|s| s.parse().ok()).unwrap_or(0);

        let badge_name = map
            .get("bnn")
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty());
        let badge_level = map.get("bl").and_then(|s| s.parse().ok());
        let platform = map
            .get("plat")
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty());
        let noble_level = map.get("nl").and_then(|s| s.parse().ok());

        // Color is provided as an integer in the col field
        let color = map.get("col").and_then(|s| {
            s.parse::<u32>().ok().map(|c| {
                // Convert integer color to hex string
                // Douyu uses specific color codes like 1=red, 2=blue, etc.
                // or raw RGB values
                match c {
                    0 => "#FFFFFF".to_string(),               // White (default)
                    1 => "#FF0000".to_string(),               // Red
                    2 => "#1E90FF".to_string(),               // Blue
                    3 => "#00FF00".to_string(),               // Green
                    4 => "#FF7F00".to_string(),               // Orange
                    5 => "#FF00FF".to_string(),               // Purple
                    6 => "#00FFFF".to_string(),               // Cyan
                    _ if c > 0xFFFF => format!("#{:06X}", c), // RGB value
                    _ => "#FFFFFF".to_string(),
                }
            })
        });

        Some(Self {
            id,
            nickname,
            uid,
            content,
            level,
            room_id,
            badge_name,
            badge_level,
            platform,
            noble_level,
            color,
        })
    }
}

/// Parsed gift message from Douyu.
#[derive(Debug, Clone)]
pub struct DouyuGiftMessage {
    /// Sender's nickname
    pub nickname: String,
    /// Sender's user ID
    pub uid: String,
    /// Gift ID, zero for some backpack items
    pub gift_id: u64,
    /// Item ID when the gift came from the sender's backpack, which holds free
    /// items such as fan glow sticks
    pub backpack_id: Option<u64>,
    /// Gift name
    pub gift_name: String,
    /// Gifts sent to each recipient at once
    pub batch: u32,
    /// Who received the gift: the host, or people on the seats of a voice room
    pub recipients: Vec<DouyuGiftRecipient>,
}

/// One recipient of a gift. Each has a combo of their own.
#[derive(Debug, Clone, Copy)]
pub struct DouyuGiftRecipient {
    /// Recipient's user ID
    pub uid: u64,
    /// Gifts received since the combo began, including this batch: `hits`, or
    /// `bcnt` × `gfcnt` in a `bdgb`
    pub combo_total: u32,
}

impl DouyuGiftMessage {
    /// Parse a gift message from decoded STT map.
    pub fn from_map(map: &SttMap<'_>) -> Option<Self> {
        // Required fields
        let nickname = map.get("nn")?.to_string();
        let gift_name = map.get("gfn")?.to_string();

        // Optional fields with defaults
        let batch = number(map, "gfcnt").unwrap_or(1);
        let recipients = match map.get("rlist") {
            // A list of maps, escaped once more than a plain value.
            Some(list) => list
                .split('/')
                .filter(|recipient| !recipient.is_empty())
                .map(|recipient| {
                    let recipient = stt_unescape(recipient);
                    let recipient = stt_decode(&recipient);
                    let batches: u32 = number(&recipient, "bcnt").unwrap_or(1);
                    DouyuGiftRecipient {
                        uid: number(&recipient, "uid").unwrap_or_default(),
                        combo_total: batches.saturating_mul(batch),
                    }
                })
                .collect(),
            None => vec![DouyuGiftRecipient {
                uid: number(map, "receive_uid").unwrap_or_default(),
                combo_total: number(map, "hits").unwrap_or(batch),
            }],
        };

        Some(Self {
            nickname,
            uid: map.get("uid").map(|s| s.to_string()).unwrap_or_default(),
            gift_id: number(map, "gfid").unwrap_or_default(),
            backpack_id: number(map, "pid").filter(|id| *id != 0),
            gift_name,
            batch,
            recipients,
        })
    }

    /// Identifies the kind of combo a recipient is getting. Douyu gives combos
    /// no ID, and starts a new one when the sender changes any of these. The
    /// recipient counts because everyone on the seats of a voice room can get
    /// gifts.
    pub fn combo_kind(&self, recipient: &DouyuGiftRecipient) -> i64 {
        let mut hasher = FxHasher::default();
        // The gift ID of a backpack item depends on the message type.
        match self.backpack_id {
            Some(item) => (true, item).hash(&mut hasher),
            None => (false, self.gift_id).hash(&mut hasher),
        }
        (self.batch, recipient.uid).hash(&mut hasher);
        hasher.finish().cast_signed()
    }
}

fn number<T: FromStr>(map: &SttMap<'_>, key: &str) -> Option<T> {
    map.get(key)?.parse().ok()
}

/// Parse the message type from an STT-decoded map.
///
/// The protocol reads the type with `stt_message_type` before deciding
/// whether to decode at all; this map-based form remains for tests.
#[cfg(test)]
pub fn get_message_type(map: &SttMap<'_>) -> DouyuMessageType {
    map.get("type")
        .map(|s| DouyuMessageType::from_str(s))
        .unwrap_or(DouyuMessageType::Unknown)
}

/// Parse a raw STT payload and return the message type and decoded map.
#[cfg(test)]
pub fn parse_message(payload: &str) -> (DouyuMessageType, SttMap<'_>) {
    let map = super::stt::stt_decode(payload);
    let msg_type = get_message_type(&map);
    (msg_type, map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_chat_message() {
        let payload =
            "type@=chatmsg/rid@=123456/uid@=user123/nn@=TestUser/txt@=Hello World!/level@=10/";
        let (msg_type, map) = parse_message(payload);

        assert_eq!(msg_type, DouyuMessageType::ChatMsg);

        let chat = DouyuChatMessage::from_map(&map).unwrap();
        assert_eq!(chat.nickname, "TestUser");
        assert_eq!(chat.content, "Hello World!");
        assert_eq!(chat.uid, "user123");
        assert_eq!(chat.level, 10);
        assert_eq!(chat.room_id, "123456");
    }
}
