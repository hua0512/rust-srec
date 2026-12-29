//! Douyin account provider.
//!
//! Douyin room lookups call the live room's `web/enter` endpoint, and the
//! web player's signed-in connection joins the room. Sending the account's
//! cookies on extraction requests marks the account as watching, so
//! extraction stays anonymous. The cookies are reserved for danmu collection,
//! where a signed-in session is needed for gift messages.

use async_trait::async_trait;
use serde_json::Value;

use crate::credentials::provider::{CredentialProvider, ProviderCapabilities};

/// The Douyin platform option that forwards account cookies to status checks,
/// stream extraction and recording. It is off unless a configuration layer
/// sets it to `true`.
pub const DOUYIN_USE_ACCOUNT_COOKIES: &str = "use_account_cookies";

/// Whether Douyin requests outside danmu collection use the account cookies.
pub fn douyin_use_account_cookies(platform: &str, extras: Option<&Value>) -> bool {
    platform.eq_ignore_ascii_case("douyin")
        && extras
            .and_then(|extras| extras.get(DOUYIN_USE_ACCOUNT_COOKIES))
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

pub struct DouyinProvider;

#[async_trait]
impl CredentialProvider for DouyinProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities::default()
    }

    /// Recording media requests would not add presence, but keeping account
    /// cookies off them matches extraction and limits exposure to the CDN.
    fn forward_cookies_to_media(&self) -> bool {
        false
    }

    /// Room enter/status and stream-resolution requests must not carry the
    /// account cookies or Douyin lists the account as viewing the room.
    fn forward_cookies_to_extraction(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{DOUYIN_USE_ACCOUNT_COOKIES, douyin_use_account_cookies};
    use crate::credentials::provider;

    #[test]
    fn douyin_cookies_are_only_for_danmu_by_default() {
        let douyin = provider::provider("douyin");
        assert!(!douyin.forward_cookies_to_extraction());
        assert!(!douyin.forward_cookies_to_media());

        let huya = provider::provider("huya");
        assert!(huya.forward_cookies_to_extraction());
        assert!(huya.forward_cookies_to_media());

        let registry =
            crate::credentials::CredentialProviderRegistry::new().with_platform_providers();
        assert!(!registry.provider("douyin").forward_cookies_to_extraction());
    }

    #[test]
    fn douyin_option_enables_account_cookies_for_recording() {
        let enabled = serde_json::json!({ DOUYIN_USE_ACCOUNT_COOKIES: true });
        let disabled = serde_json::json!({ DOUYIN_USE_ACCOUNT_COOKIES: false });

        assert!(!douyin_use_account_cookies("douyin", None));
        assert!(!douyin_use_account_cookies("douyin", Some(&disabled)));
        assert!(douyin_use_account_cookies("douyin", Some(&enabled)));
        assert!(douyin_use_account_cookies("Douyin", Some(&enabled)));
        assert!(!douyin_use_account_cookies("huya", Some(&enabled)));
    }
}
