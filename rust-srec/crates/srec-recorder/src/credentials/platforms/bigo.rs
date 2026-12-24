//! Bigo account provider.
//!
//! Accounts are cookies pasted from a browser. Bigo's `getUserInfo` tells a
//! working login from a lapsed one, so the provider uses it reactively after a
//! login wall, when live notifications report the account signed out, or on a
//! manual refresh—never on a background schedule, since routine Bigo checks
//! and native captures send no account cookies and idle web requests would
//! expose the cookie unnecessarily across rotating proxies. There is no
//! separate check: a failed refresh keeps the current cookies, so an outage
//! of `getUserInfo` alone does not stop checks.

use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;
use tracing::instrument;

use crate::credentials::CredentialMaterial;
use crate::credentials::error::CredentialError;
use crate::credentials::provider::{
    CredentialProvider, ProviderCapabilities, RefreshedCredentials,
};

use platforms_parser::extractor::platforms::bigo::account::{self, AccountSession};

/// How long a Bigo account rests after a login wall.
const REJECTION_REST: Duration = Duration::from_secs(30 * 60);

pub struct BigoProvider;

#[async_trait]
impl CredentialProvider for BigoProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            refresh: true,
            ..ProviderCapabilities::default()
        }
    }

    /// Bigo room checks and native-stream captures work without an account;
    /// only HLS fallback on some rooms requires one.
    fn accounts_optional(&self) -> bool {
        true
    }

    /// Bigo media CDNs authenticate with signed URLs rather than account
    /// cookies.
    fn forward_cookies_to_media(&self) -> bool {
        false
    }

    /// Bigo answers with its login wall both for a lapsed login and, for a
    /// while, for a working account it has flagged as unusual traffic. A
    /// wall that the refresh before it found signed in is the second kind.
    fn rejection_rest(&self) -> Option<Duration> {
        Some(REJECTION_REST)
    }

    #[instrument(skip_all)]
    async fn refresh(
        &self,
        client: &Client,
        material: &CredentialMaterial,
    ) -> Result<RefreshedCredentials, CredentialError> {
        match account::user_info(client, &material.cookies).await? {
            AccountSession::SignedIn { cookies } => Ok(RefreshedCredentials {
                cookies,
                refresh_token: None,
                access_token: None,
                expires_at: None,
            }),
            AccountSession::SignedOut => {
                Err(CredentialError::InvalidCredentials("signed_out".into()))
            }
            AccountSession::Banned => {
                Err(CredentialError::InvalidCredentials("account_banned".into()))
            }
            AccountSession::Frozen => {
                Err(CredentialError::InvalidCredentials("account_frozen".into()))
            }
        }
    }
}
