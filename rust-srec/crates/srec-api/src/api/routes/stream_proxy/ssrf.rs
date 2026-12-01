//! Outbound target validation, DNS-rebinding defense, and HTTP client construction.
//!
//! Delegates core IP/DNS/client primitives to [`srec_core::utils::ssrf`] and
//! maps failures onto [`ApiError`].

use crate::api::error::{ApiError, ApiResult};
use crate::proxies::ProxyTarget;

#[cfg(test)]
pub(super) use srec_core::utils::ssrf::resolve_public_addresses;

pub(in crate::api::routes) fn stream_proxy_client(
    allow_private_targets: bool,
    upstream_proxy: &ProxyTarget,
) -> ApiResult<reqwest::Client> {
    srec_core::utils::ssrf::outbound_http_client(allow_private_targets, upstream_proxy).map_err(
        |err| match err {
            srec_core::CoreError::Validation(msg) => ApiError::bad_request(msg),
            _ => ApiError::internal("Stream proxy HTTP client is unavailable"),
        },
    )
}

pub(in crate::api::routes) async fn validate_target_url(
    target: &url::Url,
    allow_private_targets: bool,
) -> ApiResult<()> {
    srec_core::utils::ssrf::validate_outbound_url(target, allow_private_targets)
        .await
        .map_err(|err| match err {
            srec_core::CoreError::Validation(msg) => ApiError::bad_request(msg),
            other => ApiError::bad_request(other.to_string()),
        })
}
