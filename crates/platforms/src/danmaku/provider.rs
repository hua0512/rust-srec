//! Danmu provider trait and connection types.
//!
//! Defines the interface for platform-specific danmu providers.

use async_trait::async_trait;
use std::collections::HashMap;
use tokio::sync::mpsc;

use crate::danmaku::error::Result;
use crate::danmaku::event::DanmuItem;
use crate::danmaku::history::DanmuHistory;
use crate::danmaku::proxy::DanmuProxy;

/// Connection handle for an active danmu stream.
#[derive(Debug)]
pub struct DanmuConnection {
    /// Unique connection ID
    pub id: String,
    /// Platform identifier
    pub platform: String,
    /// Streamer URL or room ID
    pub room_id: String,
}

impl DanmuConnection {
    /// Create a new connection handle.
    pub fn new(
        id: impl Into<String>,
        platform: impl Into<String>,
        room_id: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            platform: platform.into(),
            room_id: room_id.into(),
        }
    }
}

/// An established danmu stream: the connection handle plus the item channel.
///
/// A stream is one connection. Providers never reconnect by themselves: `items`
/// closes when the connection fails or is lost, and the caller should then
/// [`DanmuProvider::disconnect`] `connection` and decide whether and when to
/// connect again. [`DanmuItem::Established`] tells it that the connection works.
#[derive(Debug)]
pub struct DanmuStream {
    pub connection: DanmuConnection,
    pub items: mpsc::Receiver<DanmuItem>,
}

/// Configuration for establishing a danmu connection.
///
/// Reconnect with a clone of the same configuration, so that messages the
/// server sends again are recognised.
#[derive(Debug, Clone, Default)]
pub struct ConnectionConfig {
    /// Authentication cookies
    pub cookies: Option<String>,
    /// Platform-specific extras (e.g., presenter_uid for huya, id_str for douyin)
    pub extras: Option<HashMap<String, String>>,
    /// Proxy for the connection and any requests made to set it up. Without
    /// one the connection is direct.
    pub proxy: Option<DanmuProxy>,
    /// What earlier connections of the same recording received.
    pub history: DanmuHistory,
}

impl ConnectionConfig {
    /// Create a new connection config with just cookies.
    pub fn with_cookies(cookies: Option<String>) -> Self {
        Self {
            cookies,
            ..Self::default()
        }
    }

    /// Set extras.
    pub fn with_extras(mut self, extras: HashMap<String, String>) -> Self {
        self.extras = Some(extras);
        self
    }

    /// Set the proxy.
    pub fn with_proxy(mut self, proxy: Option<DanmuProxy>) -> Self {
        self.proxy = proxy;
        self
    }
}

/// Trait for platform-specific danmu providers.
#[async_trait]
pub trait DanmuProvider: Send + Sync {
    /// Get the platform name this provider handles.
    fn platform(&self) -> &str;

    /// Connect to the danmu stream for a room.
    ///
    /// Ownership of the item channel passes to the caller, so decoded items are
    /// awaited directly instead of polled through the provider. Call
    /// [`Self::disconnect`] with the returned `connection` to release the
    /// provider-side transport tasks.
    async fn connect(&self, room_id: &str, config: ConnectionConfig) -> Result<DanmuStream>;

    /// Disconnect from the danmu stream.
    async fn disconnect(&self, connection: &DanmuConnection) -> Result<()>;

    /// Check if the provider supports the given URL.
    fn supports_url(&self, url: &str) -> bool;

    /// Extract room ID from a streamer URL.
    fn extract_room_id(&self, url: &str) -> Option<String>;
}
