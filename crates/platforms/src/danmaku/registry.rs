//! Registry of available danmu providers.

use std::sync::{Arc, LazyLock};

use parking_lot::RwLock;
use reqwest::Client;

use crate::danmaku::provider::{ConnectionConfig, DanmuProvider};
use crate::danmaku::websocket::{DanmuProtocolFactory, WebSocketDanmuProvider};
use crate::danmaku::{DanmakuError, DanmuRoom, Result};
use crate::extractor::create_client;
use crate::extractor::platforms::bigo::danmu::BigoDanmu;
use crate::extractor::platforms::bilibili::danmu::BilibiliDanmu;
use crate::extractor::platforms::douyin::danmu::DouyinDanmu;
use crate::extractor::platforms::douyu::danmu::DouyuDanmu;
use crate::extractor::platforms::huya::danmu::HuyaDanmu;
use crate::extractor::platforms::redbook::danmu::RedBookDanmu;
use crate::extractor::platforms::soop::danmu::SoopDanmu;
use crate::extractor::platforms::tiktok::danmu::TikTokDanmu;
use crate::extractor::platforms::twitcasting::danmu::TwitcastingDanmu;
use crate::extractor::platforms::twitch::danmu::TwitchDanmu;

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

    /// The providers of every supported platform, shared by the whole process.
    ///
    /// Providers keep no state of a connection, so any registry with the
    /// default providers resolves the same rooms.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<ProviderRegistry> = LazyLock::new(ProviderRegistry::with_defaults);
        &BUILTIN
    }

    /// Create a registry with default providers.
    pub fn with_defaults() -> Self {
        let client = create_client(None);
        let mut registry = Self::new();
        registry.add(HuyaDanmu, &client);
        registry.add(BilibiliDanmu, &client);
        registry.add(DouyuDanmu::default(), &client);
        registry.add(DouyinDanmu, &client);
        registry.add(TwitchDanmu, &client);
        registry.add(TwitcastingDanmu, &client);
        registry.add(SoopDanmu, &client);
        registry.add(BigoDanmu, &client);
        registry.add(TikTokDanmu, &client);
        registry.add(RedBookDanmu, &client);
        registry
    }

    fn add(&mut self, platform: impl DanmuProtocolFactory, client: &Client) {
        self.register(Arc::new(WebSocketDanmuProvider::new(
            platform,
            client.clone(),
        )));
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

    /// Finds the chat room of the stream page `url`, to connect to with
    /// `config`. Its `extras` are what the extractor returned for the page.
    ///
    /// # Errors
    ///
    /// Returns an error when no provider supports `url` or its room is not
    /// known.
    pub fn resolve(&self, url: &str, config: ConnectionConfig) -> Result<DanmuRoom> {
        let provider = self
            .get_by_url(url)
            .ok_or_else(|| DanmakuError::connection(format!("No danmu provider for URL: {url}")))?;
        let room_id = provider
            .room_id(url, config.extras.as_ref())
            .ok_or_else(|| {
                DanmakuError::connection(format!("Could not extract room ID from URL: {url}"))
            })?;
        Ok(DanmuRoom {
            provider,
            room_id,
            config,
        })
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

    use reqwest::header::COOKIE;

    use super::*;
    use crate::danmaku::websocket::{ConnectionInputs, DanmuProtocol};

    #[test]
    fn the_extractors_room_id_takes_precedence_over_the_url() {
        let url = "https://www.bigo.tv/221338632";
        let room_id = |extras| {
            let config = ConnectionConfig {
                extras,
                ..ConnectionConfig::default()
            };
            let room = ProviderRegistry::builtin().resolve(url, config);
            room.expect("a room on Bigo").room_id
        };
        let extras = HashMap::from([("room_id".to_owned(), "7000".to_owned())]);
        assert_eq!(room_id(Some(extras)), "7000");
        for without_id in [None, Some(HashMap::new())] {
            assert_eq!(room_id(without_id), "221338632");
        }
    }

    /// A platform that needs the cookies here and leaves them out records as a
    /// guest without an error. Bilibili signs in with a message sent after the
    /// upgrade; the others without the cookies always read chat as a guest.
    #[test]
    fn the_upgrade_header_has_the_accounts_cookies_only_where_chat_uses_it() {
        #[track_caller]
        fn check(factory: impl DanmuProtocolFactory, in_header: bool, uses_account: bool) {
            assert_eq!(
                factory.uses_account(),
                uses_account,
                "{}",
                factory.platform()
            );
            let protocol = factory.create_protocol(ConnectionInputs {
                cookies: Some("session=1".to_owned()),
                ..ConnectionInputs::default()
            });
            let headers = protocol.headers("room");
            let sent = headers.get(COOKIE);
            assert!(sent.is_none_or(|cookies| cookies == "session=1"));
            assert_eq!(sent.is_some(), in_header, "{}", factory.platform());
        }

        check(HuyaDanmu, true, true);
        check(DouyinDanmu, true, true);
        check(TwitcastingDanmu, true, true);
        check(SoopDanmu, true, true);
        check(TikTokDanmu, true, true);
        check(BilibiliDanmu, false, true);
        check(DouyuDanmu::default(), false, false);
        check(TwitchDanmu, false, false);
        check(BigoDanmu, false, false);
        check(RedBookDanmu, false, false);
    }
}
