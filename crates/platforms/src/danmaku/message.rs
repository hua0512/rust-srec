//! Danmu message types.
//!
//! Core message structures for representing chat messages from streaming platforms.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::GiftValue;

/// Type of danmu message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DanmuType {
    /// Regular chat message
    #[default]
    Chat,
    /// Gift/donation
    Gift,
    /// Super chat (paid highlighted message)
    SuperChat,
    /// System message
    System,
    /// User join notification
    UserJoin,
    /// User follow notification
    Follow,
    /// Subscription notification
    Subscription,
    /// Other platform-specific message type
    Other,
}

/// Where a chat message is shown on the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChatPosition {
    /// Moves from right to left
    #[default]
    Scroll,
    /// Fixed at the bottom
    Bottom,
    /// Fixed at the top
    Top,
}

/// A single danmu message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanmuMessage {
    /// Unique message ID (platform-specific)
    pub id: String,
    /// User ID of the sender
    pub user_id: String,
    /// Display name of the sender
    pub username: String,
    /// Text of the message. Empty for gifts, which are described by the
    /// `gift_name` and `gift_count` metadata.
    pub content: String,
    /// Color of the message (hex string, optional)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Where the platform shows a chat message
    #[serde(default)]
    pub position: ChatPosition,
    /// What one of the gifts, or the super chat, costs. `None` when the platform
    /// does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gift_value: Option<GiftValue>,
    /// Timestamp when the message was sent
    pub timestamp: Timestamp,
    /// Type of message
    pub message_type: DanmuType,
    /// Platform-specific metadata (optional)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<HashMap<String, serde_json::Value>>,
}

impl DanmuMessage {
    /// Create a new chat message.
    pub fn chat(
        id: impl Into<String>,
        user_id: impl Into<String>,
        username: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            user_id: user_id.into(),
            username: username.into(),
            content: content.into(),
            color: None,
            position: ChatPosition::default(),
            gift_value: None,
            timestamp: Timestamp::now(),
            message_type: DanmuType::Chat,
            metadata: None,
        }
    }

    /// Create a new gift message.
    pub fn gift(
        id: impl Into<String>,
        user_id: impl Into<String>,
        username: impl Into<String>,
        gift_name: impl Into<String>,
        gift_count: u32,
    ) -> Self {
        let mut metadata = HashMap::new();
        metadata.insert("gift_name".to_string(), serde_json::json!(gift_name.into()));
        metadata.insert("gift_count".to_string(), serde_json::json!(gift_count));

        Self {
            id: id.into(),
            user_id: user_id.into(),
            username: username.into(),
            content: String::new(),
            color: None,
            position: ChatPosition::default(),
            gift_value: None,
            timestamp: Timestamp::now(),
            message_type: DanmuType::Gift,
            metadata: Some(metadata),
        }
    }

    /// Create a new super chat message.
    pub fn super_chat(
        id: impl Into<String>,
        user_id: impl Into<String>,
        username: impl Into<String>,
        content: impl Into<String>,
        price: u64,
    ) -> Self {
        let mut metadata = HashMap::new();
        metadata.insert("price".to_string(), serde_json::json!(price));

        Self {
            id: id.into(),
            user_id: user_id.into(),
            username: username.into(),
            content: content.into(),
            color: None,
            position: ChatPosition::default(),
            gift_value: None,
            timestamp: Timestamp::now(),
            message_type: DanmuType::SuperChat,
            metadata: Some(metadata),
        }
    }

    /// Set how many seconds a super chat stays pinned.
    pub fn with_super_chat_keep_time(mut self, keep_time: u64) -> Self {
        if self.message_type == DanmuType::SuperChat {
            self.metadata
                .get_or_insert_with(HashMap::new)
                .insert("keep_time".to_string(), serde_json::json!(keep_time));
        }
        self
    }

    /// The colour as `0xRRGGBB`, from a `RRGGBB` or `#RRGGBB` hex string.
    /// Missing or malformed colours are `None`.
    pub fn rgb_color(&self) -> Option<u32> {
        let raw = self.color.as_deref()?.trim();
        let hex = raw.strip_prefix('#').unwrap_or(raw);
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()
    }

    /// Set the color of the message.
    pub fn with_color(mut self, color: impl Into<String>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Set where the message is shown.
    pub fn with_position(mut self, position: ChatPosition) -> Self {
        self.position = position;
        self
    }

    /// Set what one of the gifts, or the super chat, costs.
    pub fn with_gift_value(mut self, value: GiftValue) -> Self {
        self.gift_value = Some(value);
        self
    }

    /// Add metadata to the message.
    pub fn with_metadata(mut self, key: impl Into<String>, value: serde_json::Value) -> Self {
        self.metadata
            .get_or_insert_with(HashMap::new)
            .insert(key.into(), value);
        self
    }

    /// Set the timestamp.
    pub fn with_timestamp(mut self, timestamp: Timestamp) -> Self {
        self.timestamp = timestamp;
        self
    }
}
