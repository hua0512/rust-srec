//! Danmu for the fake platform's rooms: a provider registered with the danmu
//! registry that hands each backend connection to a room an in-process
//! channel, which the test feeds with [`FakeDanmu::chat`].
//!
//! The provider claims only the page URLs of rooms with a live [`FakeDanmu`],
//! so a room without one records no danmu, as on a platform without chat.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Once};

use platforms_parser::danmaku::registry::register_provider;
use platforms_parser::danmaku::{
    ConnectionConfig, DanmakuError, DanmuConnection, DanmuControlEvent, DanmuItem, DanmuMessage,
    DanmuProvider, DanmuStream, Result as DanmakuResult,
};
use tokio::sync::mpsc;

use super::fake_platform::FakeRoom;
use super::{WAIT, eventually};

/// The feeds of the rooms with a [`FakeDanmu`], by page URL. The provider is
/// registered once per process, so it finds a test's room here.
static FEEDS: LazyLock<Mutex<HashMap<String, Arc<Feed>>>> = LazyLock::new(Mutex::default);

fn feed(url: &str) -> Option<Arc<Feed>> {
    FEEDS
        .lock()
        .expect("danmu feed table lock")
        .get(url)
        .cloned()
}

fn register() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| register_provider(Arc::new(FakeDanmuProvider)));
}

#[derive(Default)]
struct Feed {
    state: Mutex<FeedState>,
    messages: AtomicUsize,
}

#[derive(Default)]
struct FeedState {
    /// The item channel of the newest connection.
    sender: Option<mpsc::Sender<DanmuItem>>,
    connections: usize,
    disconnects: usize,
}

struct FakeDanmuProvider;

#[async_trait::async_trait]
impl DanmuProvider for FakeDanmuProvider {
    fn platform(&self) -> &str {
        "fake"
    }

    async fn connect(
        &self,
        room_id: &str,
        _config: ConnectionConfig,
    ) -> DanmakuResult<DanmuStream> {
        let feed = feed(room_id)
            .ok_or_else(|| DanmakuError::connection(format!("no fake danmu feed for {room_id}")))?;
        let (sender, items) = mpsc::channel(64);
        let attempt = {
            let mut state = feed.state.lock().expect("danmu feed lock");
            state.sender = Some(sender);
            state.connections += 1;
            state.connections
        };
        let connection = DanmuConnection::new(format!("fake-{attempt}"), "fake", room_id);
        Ok(DanmuStream { connection, items })
    }

    async fn disconnect(&self, connection: &DanmuConnection) -> DanmakuResult<()> {
        if let Some(feed) = feed(&connection.room_id) {
            feed.state.lock().expect("danmu feed lock").disconnects += 1;
        }
        Ok(())
    }

    fn supports_url(&self, url: &str) -> bool {
        feed(url).is_some()
    }

    /// The page URL itself, the key of the room's feed.
    fn extract_room_id(&self, url: &str) -> Option<String> {
        Some(url.to_owned())
    }
}

/// The danmu feed of one [`FakeRoom`]. The room has danmu while this lives.
pub struct FakeDanmu {
    url: String,
    feed: Arc<Feed>,
}

impl FakeDanmu {
    /// Give `room` a danmu feed.
    pub fn of(room: &FakeRoom) -> Self {
        register();
        let url = room.url().to_owned();
        let feed = FEEDS
            .lock()
            .expect("danmu feed table lock")
            .entry(url.clone())
            .or_default()
            .clone();
        Self { url, feed }
    }

    /// How many times the backend has connected to the feed.
    pub fn connections(&self) -> usize {
        self.feed.state.lock().expect("danmu feed lock").connections
    }

    /// How many times the backend has released a connection to the feed.
    pub fn disconnects(&self) -> usize {
        self.feed.state.lock().expect("danmu feed lock").disconnects
    }

    /// Wait until the backend has connected `count` times.
    pub async fn wait_for_connection(&self, count: usize) {
        eventually(
            WAIT,
            &format!("danmu connection {count} to {}", self.url),
            || async { (self.connections() >= count).then_some(()) },
        )
        .await;
    }

    /// End the newest connection, as a dropped socket does.
    #[track_caller]
    pub fn drop_connection(&self) {
        let mut state = self.feed.state.lock().expect("danmu feed lock");
        state.sender.take().expect("no danmu connection is open");
    }

    /// Report the newest connection as working, as a provider does once it
    /// has held for a while.
    #[track_caller]
    pub fn establish(&self) {
        self.send(DanmuItem::Established);
    }

    /// Send a chat message from `user` on the newest connection.
    #[track_caller]
    pub fn chat(&self, user: &str, content: &str) {
        let id = self.feed.messages.fetch_add(1, Ordering::SeqCst);
        let message = DanmuMessage::chat(format!("message-{id}"), user, user, content);
        self.send(DanmuItem::Message(message));
    }

    /// Send a mid-stream room title change on the newest connection.
    #[track_caller]
    pub fn change_title(&self, title: &str) {
        self.send(DanmuItem::Control(DanmuControlEvent::RoomInfoChanged {
            title: Some(title.to_owned()),
            category: None,
            parent_category: None,
        }));
    }

    /// Send the platform's signal that the stream was closed on the newest
    /// connection, as a platform's chat does when the broadcast ends.
    #[track_caller]
    pub fn close_stream(&self) {
        self.send(DanmuItem::Control(DanmuControlEvent::StreamClosed {
            message: None,
            action: None,
        }));
    }

    #[track_caller]
    fn send(&self, item: DanmuItem) {
        let state = self.feed.state.lock().expect("danmu feed lock");
        let sender = state.sender.as_ref().expect("no danmu connection is open");
        sender
            .try_send(item)
            .expect("the backend is reading the danmu connection");
    }
}

impl Drop for FakeDanmu {
    fn drop(&mut self) {
        FEEDS
            .lock()
            .expect("danmu feed table lock")
            .remove(&self.url);
    }
}
