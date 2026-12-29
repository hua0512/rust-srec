//! Credential management module.
//!
//! Pure credential types, selection policies, site normalization, and
//! authentication-field isolation live in [`srec_core::domain::credential`].
//! This module provides platform providers, execution/repair services,
//! admission control, QR login sessions, and notification events.

mod admission;
mod blocks;
mod connection;
mod error;
mod execution;
pub mod login_sessions;
mod provider;
mod resolution;
mod service;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

// Platform-specific implementations
pub mod platforms;

#[cfg(any(test, feature = "test-support"))]
pub use admission::override_platform_rate_limit;
pub use admission::{OperationDeadline, PlatformAdmission};
pub use blocks::{CredentialBlock, CredentialBlockChange, CredentialBlocks};
pub(crate) use connection::{provider_client, provider_client_for};
pub use error::CredentialError;
pub use execution::{
    CredentialExecution, CredentialExecutionService, CredentialSnapshot, Exclusions, Extracted,
    ProfileActionResult, next_renewal_at,
};
pub use platforms::douyin::{DOUYIN_USE_ACCOUNT_COOKIES, douyin_use_account_cookies};
pub use provider::{
    AccountStatus, CookieProvider, CredentialProvider, ProviderCapabilities, QrLoginPoll,
    QrLoginStart, provider,
};
#[doc(hidden)]
pub use provider::{DuplicateProvider, register_provider_for_process};
pub use resolution::managed_authentication_extras;
pub use service::CredentialProviderRegistry;
pub use srec_core::domain::credential::{
    ATTENTION_REFRESH_FAILURES, AUTHENTICATION_FIELDS, AttentionReason, CredentialAttention,
    CredentialBinding, CredentialEvent, CredentialIdentity, CredentialMaterial, CredentialOwner,
    CredentialProfile, CredentialProfileHealth, CredentialProfileSummary, CredentialScope,
    CredentialSelection, CredentialUnavailable, CredentialValidity, HealthReason, MAX_SITES,
    PoolStrategy, ProfileError, ProfileReferences, RecordingReference, RefreshedCredentials,
    ResolvedCredentialPolicy, SelectionReference, StreamerSite, UnavailableReason, covering_sites,
    isolate_platform_authentication_extras, login_fields, merge_cookie_updates, normalize_site,
    normalize_sites, site_host,
};
pub use srec_core::domain::credential::{
    NESTED_EXTRAS, platform_reauth_extra, remove_authentication_fields, resolve_authentication,
};
