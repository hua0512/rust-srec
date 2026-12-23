//! Registry of available danmu providers.

use std::sync::Arc;

use parking_lot::RwLock;

use crate::danmaku::provider::DanmuProvider;
use crate::danmaku::websocket::{DanmuProtocolFactory, WebSocketDanmuProvider};
use crate::extractor::platforms::bigo::danmu::BigoDanmuProtocol;
use crate::extractor::platforms::bilibili::danmu::BilibiliDanmuProtocol;
use crate::extractor::platforms::douyin::danmu::DouyinDanmuProtocol;
use crate::extractor::platforms::douyu::danmu::DouyuDanmuProtocol;
use crate::extractor::platforms::huya::danmu::HuyaDanmuProtocol;
use crate::extractor::platforms::soop::danmu::SoopDanmuProtocol;
use crate::extractor::platforms::tiktok::danmu::TikTokDanmuProtocol;
use crate::extractor::platforms::twitcasting::danmu::TwitcastingDanmuProtocol;
use crate::extractor::platforms::twitch::danmu::TwitchDanmuProtocol;

static REGISTERED: RwLock<Vec<Arc<dyn DanmuProvider>>> = RwLock::new(Vec::new());

/// Adds a provider for the rest of the process, for tests that need danmu from an offline
/// platform.
///
/// Every registry consults registered providers after its own, so a registered provider never
/// takes a URL or platform name from a built-in one.
#[doc(hidden)]
pub fn register_provider(provider: Arc<dyn DanmuProvider>) {
    REGISTERED.write().push(provider);
}

/// Registry of available danmu providers.
#[derive(Default)]
pub struct ProviderRegistry {
    providers: Vec<Arc<dyn DanmuProvider>>,
}

impl ProviderRegistry {
    /// Create a new empty registry.
    pub fn new() -> Self {
        Self {
            providers: Vec::new(),
        }
    }

    /// Create a registry with default providers.
    pub fn with_defaults() -> Self {
        let mut registry = Self::new();
        registry.add(HuyaDanmuProtocol::default());
        registry.add(BilibiliDanmuProtocol::default());
        registry.add(DouyuDanmuProtocol::default());
        registry.add(DouyinDanmuProtocol::default());
        registry.add(TwitchDanmuProtocol);
        registry.add(TwitcastingDanmuProtocol::default());
        registry.add(SoopDanmuProtocol::default());
        registry.add(BigoDanmuProtocol::default());
        registry.add(TikTokDanmuProtocol::default());
        registry
    }

    fn add(&mut self, platform: impl DanmuProtocolFactory) {
        self.register(Arc::new(WebSocketDanmuProvider::with_factory(platform)));
    }

    /// Register a provider.
    pub fn register(&mut self, provider: Arc<dyn DanmuProvider>) {
        self.providers.push(provider);
    }

    /// Get a provider for the given platform.
    pub fn get_by_platform(&self, platform: &str) -> Option<Arc<dyn DanmuProvider>> {
        self.find(|p| p.platform().eq_ignore_ascii_case(platform))
    }

    /// Get a provider that supports the given URL.
    pub fn get_by_url(&self, url: &str) -> Option<Arc<dyn DanmuProvider>> {
        self.find(|p| p.supports_url(url))
    }

    /// The first matching provider: this registry's own, then registered ones.
    fn find(
        &self,
        matches: impl Fn(&Arc<dyn DanmuProvider>) -> bool,
    ) -> Option<Arc<dyn DanmuProvider>> {
        if let Some(provider) = self.providers.iter().find(|p| matches(p)) {
            return Some(provider.clone());
        }
        REGISTERED.read().iter().find(|p| matches(p)).cloned()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn the_extractors_room_id_takes_precedence_over_the_url() {
        let url = "https://www.bigo.tv/221338632";
        let bigo = ProviderRegistry::with_defaults()
            .get_by_url(url)
            .expect("a provider for Bigo");
        let extras = HashMap::from([("room_id".to_owned(), "7000".to_owned())]);
        assert_eq!(bigo.room_id(url, Some(&extras)).as_deref(), Some("7000"));
        for without_id in [None, Some(&HashMap::new())] {
            assert_eq!(bigo.room_id(url, without_id).as_deref(), Some("221338632"));
        }
    }
}
