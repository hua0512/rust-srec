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

/// Resolve the danmu room of the stream page `url`, whose extraction returned
/// `extras`.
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
    let room_id = provider.room_id(url, extras.as_ref()).ok_or_else(|| {
        DanmakuError::connection(format!("Could not extract room ID from URL: {url}"))
    })?;
    Ok(DanmuRoom {
        provider,
        room_id,
        config: ConnectionConfig {
            cookies,
            extras,
            proxy,
            ..ConnectionConfig::default()
        },
    })
}
