//! Which danmu provider and room a stream page's chat comes from.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use platforms_parser::danmaku::{
    ConnectionConfig, DanmakuError, DanmuProvider, DanmuProxy, ProviderRegistry,
};

static BUILTIN_PROVIDERS: LazyLock<ProviderRegistry> =
    LazyLock::new(ProviderRegistry::with_defaults);

/// The built-in danmu providers, which production `DanmuService`s also use,
/// for resolving rooms and answering capability questions without a service
/// at hand. Providers keep no state between connections, so this registry
/// resolves the same rooms, and room keys, as a service's.
pub fn builtin_providers() -> &'static ProviderRegistry {
    &BUILTIN_PROVIDERS
}

/// Whether danmu can be collected for the stream page `url`: the same provider
/// lookup [`resolve_room`] fails on before collection starts.
pub fn has_provider_for_url(url: &str) -> bool {
    builtin_providers().get_by_url(url).is_some()
}

/// Whether the platform stored as `platform_name` (case-insensitive) has a
/// danmu provider.
pub fn has_provider_for_platform(platform_name: &str) -> bool {
    builtin_providers().get_by_platform(platform_name).is_some()
}

/// A provider and the room and settings to connect it with.
pub struct DanmuRoom {
    pub provider: Arc<dyn DanmuProvider>,
    pub room_id: String,
    pub config: ConnectionConfig,
}

/// Resolve the danmu room of the stream page `url`.
///
/// Several platforms join chat by an id the page URL does not carry, so the
/// extractor's `extras` take precedence over the URL where the platform
/// provides one.
pub fn resolve_room(
    providers: &ProviderRegistry,
    url: &str,
    cookies: Option<String>,
    extras: Option<HashMap<String, String>>,
    proxy: Option<DanmuProxy>,
) -> Result<DanmuRoom, DanmakuError> {
    let provider = providers
        .get_by_url(url)
        .ok_or_else(|| DanmakuError::connection(format!("No danmu provider for URL: {url}")))?;
    let extra = |keys: &[&str]| {
        let extras = extras.as_ref()?;
        keys.iter().find_map(|key| extras.get(*key)).cloned()
    };
    let room_id = match provider.platform() {
        "huya" => extra(&["presenter_uid"]),
        "douyin" => extra(&["id_str"]),
        "douyu" => extra(&["rid"]),
        // The chat path uses the bj id; chat host and FTK arrive in the extras.
        "soop" => extra(&["bjid", "channel_id"]),
        // Bigo enters by studio room id, not the site id in the URL.
        "bigo" => extra(&["room_id"]),
        // TikTok joins by numeric webcast room id; the URL carries only the
        // @handle, which the provider can resolve itself.
        "tiktok" => extra(&["room_id"]),
        _ => None,
    }
    .or_else(|| provider.extract_room_id(url))
    .ok_or_else(|| {
        DanmakuError::connection(format!("Could not extract room ID from URL: {url}"))
    })?;
    let mut config = ConnectionConfig::with_cookies(cookies).with_proxy(proxy);
    if let Some(extras) = extras {
        config = config.with_extras(extras);
    }
    Ok(DanmuRoom {
        provider,
        room_id,
        config,
    })
}
