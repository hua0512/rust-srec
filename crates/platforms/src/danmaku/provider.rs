//! The interface of platform-specific danmu providers.

use async_trait::async_trait;
use std::collections::HashMap;
use tokio::sync::mpsc;

use crate::danmaku::error::Result;
use crate::danmaku::event::DanmuItem;
use crate::danmaku::history::DanmuHistory;
use crate::danmaku::proxy::DanmuProxy;

/// Configuration for establishing a danmu connection.
///
/// Reconnect with a clone of the same configuration, so that messages the
/// server sends again are recognised. It holds the account's cookies, so it
/// deliberately does not implement `Debug`.
#[derive(Clone, Default)]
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

/// Trait for platform-specific danmu providers.
#[async_trait]
pub trait DanmuProvider: Send + Sync {
    /// Get the platform name this provider handles.
    fn platform(&self) -> &str;

    /// Check if the provider supports the given URL.
    fn supports_url(&self, url: &str) -> bool;

    /// The id to [`connect`](Self::connect) to for the stream page `url`.
    ///
    /// Several platforms join chat by an id the URL does not carry. The
    /// extractor puts it in the `extras` it returns for the page, which take
    /// precedence over the URL.
    fn room_id(&self, url: &str, extras: Option<&HashMap<String, String>>) -> Option<String>;

    /// Opens a connection to the chat of a room.
    ///
    /// The returned channel is one connection: providers never reconnect by
    /// themselves. It closes when the connection fails or is lost, and the
    /// caller decides whether and when to connect again. A connection that
    /// cannot be opened may be reported either way, as an error here or as a
    /// closed channel; [`DanmuItem::Established`] tells that one works.
    /// Dropping the channel disconnects.
    async fn connect(
        &self,
        room_id: &str,
        config: ConnectionConfig,
    ) -> Result<mpsc::Receiver<DanmuItem>>;

    /// Whether connections sign in with [`ConnectionConfig::cookies`]. Where
    /// they don't, chat is read as a guest whatever the cookies are.
    fn uses_account(&self) -> bool {
        true
    }
}
