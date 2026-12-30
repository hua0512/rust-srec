//! Platform account providers.
//!
//! A provider holds everything platform-specific about accounts: which
//! material a profile accepts, what the extractor receives from it, and the
//! provider calls that check, refresh or sign in an account. Platforms
//! without a dedicated provider use [`CookieProvider`]: cookies only, with no
//! provider calls.
//!
//! Provider calls receive the HTTP client for the account's network path, so
//! a check or refresh leaves through the same proxy as the account's
//! recordings.

use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;
use platforms_parser::danmaku::ProviderRegistry;
use reqwest::Client;
use serde::Serialize;

pub use super::RefreshedCredentials;
use super::platforms::{
    BigoProvider, BilibiliProvider, DouyinProvider, DouyuProvider, SoopProvider, TwitchProvider,
    WeiboProvider,
};
use super::{CredentialError, CredentialMaterial, CredentialUsage};

/// What accounts on a platform support. Profile validation, the extractor
/// handoff and the account UI all follow these.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ProviderCapabilities {
    /// Profiles may hold a refresh token.
    pub refresh_token: bool,
    /// Profiles may hold an access token.
    pub access_token: bool,
    /// An access token alone authenticates, without cookies.
    pub token_only: bool,
    /// Profiles may hold a username and password for automatic sign-in.
    pub reauth_login: bool,
    /// Accounts can be added by scanning a QR code.
    pub qr_login: bool,
    /// The provider can check whether an account still works.
    pub check: bool,
    /// The provider can repair a rejected account without the user.
    pub refresh: bool,
}

/// The outcome of checking an account with its provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountStatus {
    Valid,
    /// Rejected, but a refresh may recover it without the user.
    Repairable,
    /// Rejected; only signing in again recovers it.
    Revoked,
    /// The account holds nothing the provider can check, so requests using it
    /// are no different from anonymous ones.
    Unverifiable,
}

/// A started QR login: the code to show and the handle to poll it with.
pub struct QrLoginStart {
    pub url: String,
    pub auth_code: String,
    /// Provider lifetime of the code in seconds, when it states one.
    pub expires_in: Option<u64>,
}

impl std::fmt::Debug for QrLoginStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QrLoginStart")
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub enum QrLoginPoll {
    Waiting { scanned: bool },
    Expired,
    Completed(CredentialMaterial),
}

#[async_trait]
pub trait CredentialProvider: Send + Sync {
    fn capabilities(&self) -> ProviderCapabilities;

    /// Whether the client given to the provider calls follows redirects. A
    /// provider that needs each redirect's `Set-Cookie` follows them itself
    /// and returns `false`.
    fn follows_redirects(&self) -> bool {
        true
    }

    /// Whether the platform's checks work without an account. Then no
    /// account problem stops a check: when no selected account can be used,
    /// the check runs without one, as for a pool that falls back to no
    /// account, and an account check that fails without a verdict leaves
    /// the account unchecked. Accounts are still marked invalid and
    /// notified as usual.
    fn accounts_optional(&self) -> bool {
        false
    }

    /// Whether the account's cookies are forwarded to media requests
    /// (downloads and the playback proxy). Platforms whose media CDNs
    /// authorise via signed stream URLs return `false` so account cookies
    /// stay on extraction and account APIs.
    fn forward_cookies_to_media(&self) -> bool {
        true
    }

    /// What the account's cookies are sent to while no usage is set. Media
    /// left out here never gets them. [`default_usage`] also leaves out chat
    /// that has no use for them.
    fn default_usage(&self) -> CredentialUsage {
        let forwarded = self.forward_cookies_to_media();
        CredentialUsage {
            extraction: true,
            media: forwarded,
            danmu: forwarded,
        }
    }

    /// Extractor settings the account supplies besides its cookies.
    fn extractor_authentication(
        &self,
        _material: &CredentialMaterial,
    ) -> serde_json::Map<String, serde_json::Value> {
        serde_json::Map::new()
    }

    /// Extractor settings taken from the account for checks that run without
    /// it: what identifies the browser it came from, never its login.
    fn guest_authentication(
        &self,
        _material: &CredentialMaterial,
    ) -> serde_json::Map<String, serde_json::Value> {
        serde_json::Map::new()
    }

    /// Checks the account with the provider. Only called when
    /// [`ProviderCapabilities::check`] is set.
    async fn check(
        &self,
        _client: &Client,
        _material: &CredentialMaterial,
    ) -> Result<AccountStatus, CredentialError> {
        Ok(AccountStatus::Unverifiable)
    }

    /// Whether [`refresh`](Self::refresh) can renew this account. Only
    /// consulted when [`ProviderCapabilities::refresh`] is set; accounts it
    /// rejects are offered no refresh.
    fn refreshable(&self, _material: &CredentialMaterial) -> bool {
        true
    }

    /// Age after which a refreshable account is refreshed before it is used,
    /// for platforms whose sessions lapse on a schedule without the extractor
    /// noticing. The age counts from the account's last refresh, or from the
    /// last change to its profile when it has not been refreshed since.
    fn renew_after(&self) -> Option<std::time::Duration> {
        None
    }

    /// How long an account rests when the platform turns it away, for
    /// platforms whose login wall also meets working accounts for a while.
    /// Consulted once the account has been refreshed in the same operation
    /// (or cannot be): a refresh that finds the login gone has already asked
    /// for a new one. `None` asks for a new login instead of resting.
    fn rejection_rest(&self) -> Option<std::time::Duration> {
        None
    }

    /// Repairs a rejected account. Only called when
    /// [`ProviderCapabilities::refresh`] is set.
    async fn refresh(
        &self,
        _client: &Client,
        _material: &CredentialMaterial,
    ) -> Result<RefreshedCredentials, CredentialError> {
        Err(unsupported())
    }

    /// Only called when [`ProviderCapabilities::qr_login`] is set.
    async fn start_qr_login(&self, _client: &Client) -> Result<QrLoginStart, CredentialError> {
        Err(unsupported())
    }

    async fn poll_qr_login(
        &self,
        _client: &Client,
        _auth_code: &str,
    ) -> Result<QrLoginPoll, CredentialError> {
        Err(unsupported())
    }
}

fn unsupported() -> CredentialError {
    CredentialError::Internal("operation not supported by this provider".into())
}

/// Accounts are cookies passed to the extractor as they are.
pub struct CookieProvider;

#[async_trait]
impl CredentialProvider for CookieProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities::default()
    }
}

/// Providers registered at runtime, by lowercase platform name.
static REGISTERED: RwLock<Vec<(String, &'static dyn CredentialProvider)>> = RwLock::new(Vec::new());

/// `register_provider_for_process` refused a platform that already has a
/// registered provider.
#[doc(hidden)]
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("a credential provider for {0:?} is already registered")]
pub struct DuplicateProvider(pub String);

/// Use `provider` for accounts on `platform` (any case) instead of its
/// built-in provider, everywhere in this process: profile validation, QR
/// login, checks and refreshes. For the end-to-end suite, which registers its
/// fake platform's provider; a registration lasts for the process and cannot
/// be replaced. Unit tests replace providers per registry instead
/// (`CredentialProviderRegistry::register_provider`).
#[doc(hidden)]
pub fn register_provider_for_process(
    platform: &str,
    provider: Arc<dyn CredentialProvider>,
) -> Result<(), DuplicateProvider> {
    let platform = platform.to_ascii_lowercase();
    let mut registered = REGISTERED.write();
    if registered.iter().any(|(name, _)| *name == platform) {
        return Err(DuplicateProvider(platform));
    }
    let capabilities = provider.capabilities();
    let accounts_optional = provider.accounts_optional();
    // Lookups hand out `&'static` providers, so a registration is never freed.
    let provider: &'static Arc<dyn CredentialProvider> = Box::leak(Box::new(provider));
    srec_core::domain::credential::register_platform_account_policy(
        &platform,
        srec_core::domain::credential::PlatformAccountPolicy {
            token_only: capabilities.token_only,
            reauth_login: capabilities.reauth_login,
            accounts_optional,
        },
    );
    registered.push((platform, provider.as_ref()));
    Ok(())
}

/// The provider `register_provider_for_process` registered for `platform`, if any.
pub(super) fn registered(platform: &str) -> Option<&'static dyn CredentialProvider> {
    REGISTERED
        .read()
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(platform))
        .map(|(_, provider)| *provider)
}

/// What an account on `platform` is used for while no usage is set. Turning on
/// an operation left out here changes nothing.
pub fn default_usage(platform: &str) -> CredentialUsage {
    let mut usage = provider(platform).default_usage();
    // Streamlink's sites have the chat of their own platforms, if any.
    usage.danmu &= srec_core::domain::is_streamlink_platform(platform)
        || ProviderRegistry::builtin()
            .get_by_platform(platform)
            .is_some_and(|chat| chat.uses_account());
    usage
}

/// The provider for accounts on `platform` (a platform name, any case).
pub fn provider(platform: &str) -> &'static dyn CredentialProvider {
    if let Some(provider) = registered(platform) {
        provider
    } else if platform.eq_ignore_ascii_case("bigo") {
        &BigoProvider
    } else if platform.eq_ignore_ascii_case("bilibili") {
        &BilibiliProvider
    } else if platform.eq_ignore_ascii_case("douyin") {
        &DouyinProvider
    } else if platform.eq_ignore_ascii_case("douyu") {
        &DouyuProvider
    } else if platform.eq_ignore_ascii_case("soop") {
        &SoopProvider
    } else if platform.eq_ignore_ascii_case("twitch") {
        &TwitchProvider
    } else if platform.eq_ignore_ascii_case("weibo") {
        &WeiboProvider
    } else {
        &CookieProvider
    }
}
