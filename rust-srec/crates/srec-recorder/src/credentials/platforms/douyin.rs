//! Douyin account provider: cookies only, with no provider calls.

use async_trait::async_trait;
use platforms_parser::extractor::utils::parse_cookie_header;

use crate::credentials::CredentialMaterial;
use crate::credentials::provider::{CredentialProvider, ProviderCapabilities};

/// The cookie Douyin gives every browser, signed in or not.
const DEVICE_COOKIE: &str = "ttwid";

pub struct DouyinProvider;

#[async_trait]
impl CredentialProvider for DouyinProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities::default()
    }

    fn guest_authentication(
        &self,
        material: &CredentialMaterial,
    ) -> serde_json::Map<String, serde_json::Value> {
        parse_cookie_header(&material.cookies)
            .into_iter()
            .filter(|(name, value)| name == DEVICE_COOKIE && !value.is_empty())
            .map(|(name, value)| (name, value.into()))
            .collect()
    }
}
