//! One bounded credential operation owns selection, repair and typed failover.

mod management;
mod pool;
mod repair;
mod state;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
#[cfg(test)]
use std::collections::HashSet;
use std::sync::{Arc, Weak};
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

use parking_lot::Mutex;
#[cfg(test)]
use platforms_parser::extractor::error::ExtractorError;
use serde::Serialize;
use tokio::sync::Mutex as AsyncMutex;

#[cfg(test)]
use self::state::{AttemptStep, USE_RECORD_WINDOW};
use self::state::{Cursor, Rest, UnavailableEntry};
pub use self::state::{Exclusions, next_renewal_at};
#[cfg(test)]
use super::{
    AccountStatus, CredentialError, CredentialIdentity, CredentialProfile, CredentialSelection,
    CredentialValidity, HealthReason, OperationDeadline, PoolStrategy, ProfileError,
    RefreshedCredentials, ResolvedCredentialPolicy, UnavailableReason,
};
use super::{
    CredentialBinding, CredentialMaterial, CredentialProfileHealth, CredentialProfileSummary,
    CredentialProviderRegistry, CredentialUsage,
};
use crate::proxies::ResolvedRoute;
#[cfg(test)]
use crate::proxies::RouteKey;
#[cfg(test)]
use crate::{Error, Result};
use srec_core::domain::streamer::CheckAccount;
use srec_sqlite::repositories::CredentialProfileRepository;

#[derive(Clone)]
pub struct CredentialSnapshot {
    pub binding: CredentialBinding,
    pub material: CredentialMaterial,
    /// The route every request using this snapshot takes: extraction,
    /// downloads, danmu and playback. Platforms may tie what they hand out to
    /// the address that asked for it.
    pub route: ResolvedRoute,
    /// Whether `material.cookies` should be attached to media requests
    /// (downloads and the playback proxy).
    pub forward_cookies_to_media: bool,
}

impl CredentialSnapshot {
    fn usage(&self) -> Option<CredentialUsage> {
        match self.binding.identity {
            super::CredentialIdentity::Profile { .. } => self.binding.policy.selection.usage(),
            super::CredentialIdentity::Anonymous => None,
        }
    }

    pub fn extraction_authentication(
        &self,
        platform: &str,
        extras: Option<serde_json::Value>,
    ) -> (Option<String>, Option<serde_json::Value>) {
        if self.uses_extraction_credentials() {
            (
                Some(self.material.cookies.clone()),
                crate::credentials::managed_authentication_extras(platform, extras, &self.material),
            )
        } else {
            (
                None,
                crate::credentials::guest_authentication_extras(platform, extras, &self.material),
            )
        }
    }

    /// How the account figured in an extraction with this snapshot.
    pub fn extraction_account(&self) -> CheckAccount {
        let selection = &self.binding.policy.selection;
        if selection.profile_ids().is_empty() {
            CheckAccount::None
        } else if selection.usage().is_some_and(|usage| !usage.extraction) {
            CheckAccount::Unused
        } else if matches!(self.binding.identity, super::CredentialIdentity::Anonymous) {
            CheckAccount::Unavailable
        } else {
            CheckAccount::Used
        }
    }

    pub(super) fn uses_extraction_credentials(&self) -> bool {
        self.usage().is_none_or(|usage| usage.extraction)
    }

    /// Cookie header value for media requests (downloads and playback proxy),
    /// combining any extractor-supplied media cookie updates with the
    /// account's cookies only when this provider forwards them to media hosts.
    pub fn media_cookies<'a>(&'a self, updates: impl IntoIterator<Item = &'a str>) -> String {
        self.scoped_cookies(
            self.usage()
                .map(|usage| usage.media && self.forward_cookies_to_media),
            self.forward_cookies_to_media,
            updates,
        )
    }

    pub fn recording_danmu_cookies<'a>(
        &'a self,
        updates: impl IntoIterator<Item = &'a str>,
    ) -> String {
        self.scoped_cookies(
            self.usage().map(|usage| usage.danmu),
            self.forward_cookies_to_media,
            updates,
        )
    }

    /// Whether chat runs without an account although usage explicitly gives it
    /// one. Whether the platform's chat uses accounts at all is up to the
    /// caller.
    pub fn danmu_signed_out(&self) -> bool {
        let selection = &self.binding.policy.selection;
        matches!(self.binding.identity, super::CredentialIdentity::Anonymous)
            && !selection.profile_ids().is_empty()
            && selection.usage().is_some_and(|usage| usage.danmu)
    }

    pub fn playback_danmu_cookies(&self) -> Option<String> {
        self.usage()
            .is_none_or(|usage| usage.danmu)
            .then(|| self.material.cookies.clone())
    }

    fn scoped_cookies<'a>(
        &'a self,
        allowed: Option<bool>,
        legacy_allowed: bool,
        updates: impl IntoIterator<Item = &'a str>,
    ) -> String {
        match allowed {
            Some(false) if self.uses_extraction_credentials() => {
                // Authenticated extraction can echo account cookies in media
                // headers. Anonymous extraction only contributes guest cookies.
                let account_names: std::collections::HashSet<_> = self
                    .material
                    .cookies
                    .split(';')
                    .filter_map(cookie_name)
                    .collect();
                let updates = updates
                    .into_iter()
                    .flat_map(|header| header.split(';'))
                    .filter(|cookie| {
                        cookie_name(cookie).is_some_and(|name| !account_names.contains(name))
                    });
                crate::credentials::merge_cookie_updates("", updates)
            }
            _ => {
                let base = if allowed.unwrap_or(legacy_allowed) {
                    self.material.cookies.as_str()
                } else {
                    ""
                };
                crate::credentials::merge_cookie_updates(base, updates)
            }
        }
    }
}

fn cookie_name(cookie: &str) -> Option<&str> {
    cookie.split_once('=').map(|(name, _)| name.trim())
}

impl std::fmt::Debug for CredentialSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CredentialSnapshot")
            .field("binding", &self.binding)
            .field("material", &"[redacted]")
            .field("route", &self.route.kind())
            .field("forward_cookies_to_media", &self.forward_cookies_to_media)
            .finish()
    }
}

pub struct Extracted<T> {
    pub value: T,
    pub session_cookies: Option<String>,
    /// A positive offline/content result says nothing about account validity.
    pub preserve_health: bool,
}

pub struct CredentialExecution<T> {
    pub value: T,
    pub snapshot: CredentialSnapshot,
}

#[derive(Debug, Serialize)]
pub struct ProfileActionResult {
    pub supported: bool,
    pub profile: CredentialProfileSummary,
    pub health: Option<CredentialProfileHealth>,
}

pub struct CredentialExecutionService {
    repository: Arc<CredentialProfileRepository>,
    providers: Arc<CredentialProviderRegistry>,
    cursors: Mutex<HashMap<String, Cursor>>,
    locks: dashmap::DashMap<String, Weak<AsyncMutex<()>>>,
    unavailable: Mutex<HashMap<String, UnavailableEntry>>,
    /// Per-policy timestamp of the last `CredentialEvent::Unavailable` alert,
    /// tracked independently of `unavailable` so anonymous fallbacks never
    /// reset the 600-second notification throttle.
    unavailable_notified: Mutex<HashMap<String, Instant>>,
    /// When this process last wrote each account's last use.
    used: Mutex<HashMap<String, Instant>>,
    /// Accounts resting after a rejection their provider may lift by itself.
    resting: Mutex<HashMap<String, Rest>>,
}

impl CredentialExecutionService {
    pub fn new(
        repository: Arc<CredentialProfileRepository>,
        providers: Arc<CredentialProviderRegistry>,
    ) -> Self {
        Self {
            repository,
            providers,
            cursors: Mutex::new(HashMap::new()),
            locks: dashmap::DashMap::new(),
            unavailable: Mutex::new(HashMap::new()),
            unavailable_notified: Mutex::new(HashMap::new()),
            used: Mutex::new(HashMap::new()),
            resting: Mutex::new(HashMap::new()),
        }
    }

    pub fn repository(&self) -> &Arc<CredentialProfileRepository> {
        &self.repository
    }
}
