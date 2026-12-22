//! Test doubles shared by the `danmu` module's tests.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use platforms_parser::danmaku::{
    ConnectionConfig, DanmakuError, DanmuItem, DanmuProvider, DanmuProxy, Result as DanmakuResult,
};
use tokio::sync::mpsc;

/// A `DanmuProvider` that hands out pre-built item channels.
///
/// Each `connect` takes the next queued receiver; once the queue is empty
/// `connect` fails. Dropping a queued channel's sender simulates a lost
/// connection, and the sender is closed once the connection was released.
pub struct FakeProvider {
    platform: String,
    streams: Mutex<VecDeque<mpsc::Receiver<DanmuItem>>>,
    connects: AtomicUsize,
    cookies: Mutex<Vec<Option<String>>>,
    proxies: Mutex<Vec<Option<DanmuProxy>>>,
}

impl FakeProvider {
    pub fn new(streams: Vec<mpsc::Receiver<DanmuItem>>) -> Self {
        Self {
            platform: "fake".to_string(),
            streams: Mutex::new(streams.into()),
            connects: AtomicUsize::new(0),
            cookies: Mutex::new(Vec::new()),
            proxies: Mutex::new(Vec::new()),
        }
    }

    /// A URL this provider claims, for tests that go through `ProviderRegistry`.
    pub const URL: &'static str = "https://fake.test/room-1";

    pub fn connects(&self) -> usize {
        self.connects.load(Ordering::SeqCst)
    }

    /// The cookies each `connect` received, in order.
    pub fn connected_cookies(&self) -> Vec<Option<String>> {
        self.cookies
            .lock()
            .expect("fake provider mutex poisoned")
            .clone()
    }

    /// The proxy each `connect` received, in order.
    pub fn connected_proxies(&self) -> Vec<Option<DanmuProxy>> {
        self.proxies
            .lock()
            .expect("fake provider mutex poisoned")
            .clone()
    }
}

#[async_trait]
impl DanmuProvider for FakeProvider {
    fn platform(&self) -> &str {
        &self.platform
    }

    async fn connect(
        &self,
        _room_id: &str,
        config: ConnectionConfig,
    ) -> DanmakuResult<mpsc::Receiver<DanmuItem>> {
        self.connects.fetch_add(1, Ordering::SeqCst);
        self.cookies
            .lock()
            .expect("fake provider mutex poisoned")
            .push(config.cookies);
        self.proxies
            .lock()
            .expect("fake provider mutex poisoned")
            .push(config.proxy);
        self.streams
            .lock()
            .expect("fake provider mutex poisoned")
            .pop_front()
            .ok_or_else(|| DanmakuError::connection("fake provider has no streams left"))
    }

    fn supports_url(&self, url: &str) -> bool {
        url.contains("fake.test")
    }

    fn room_id(&self, _url: &str, _extras: Option<&HashMap<String, String>>) -> Option<String> {
        Some("room-1".to_string())
    }
}

/// A unique path under the system temp dir, for danmu XML written by tests.
pub fn temp_xml_path(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "rust-srec-danmu-{label}-{}.xml",
        uuid::Uuid::new_v4()
    ))
}
