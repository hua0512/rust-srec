use std::sync::Arc;

use tokio::sync::mpsc;

use crate::danmaku::{ConnectionConfig, DanmuItem, DanmuProvider, Result};

/// A chat room and the settings to connect to it with.
///
/// It holds the account's cookies, so it deliberately does not implement
/// `Debug`.
#[derive(Clone)]
pub struct DanmuRoom {
    pub provider: Arc<dyn DanmuProvider>,
    pub room_id: String,
    pub config: ConnectionConfig,
}

impl DanmuRoom {
    /// The platform the room is on.
    pub fn platform(&self) -> &str {
        self.provider.platform()
    }

    /// Opens a new connection to the room; see [`DanmuProvider::connect`].
    pub async fn connect(&self) -> Result<mpsc::Receiver<DanmuItem>> {
        self.provider
            .connect(&self.room_id, self.config.clone())
            .await
    }
}
