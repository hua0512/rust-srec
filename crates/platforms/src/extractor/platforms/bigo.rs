pub mod account;
mod batch_status;
mod builder;
pub(crate) mod danmu;
mod gift_prices;
mod metadata;
mod models;
pub mod native;

pub(crate) use batch_status::BATCH_PROBE;
pub use builder::{Bigo, URL_REGEX, site_id_from_url};
pub use metadata::metadata_uid;

use crate::extractor::error::{ExtractorError, parse_retry_after};

/// Checks a BIGO `ta.bigo.tv` HTTP response for WAF throttling before decoding
/// the body.
///
/// Alongside HTTP 429 (handled by [`ExtractorError::check_response`]), BIGO's
/// `ta.bigo.tv` endpoints answer HTTP 412 when IP rate-limiting rejects a
/// request.
pub(super) fn check_response(
    response: reqwest::Response,
) -> Result<reqwest::Response, ExtractorError> {
    if response.status() == reqwest::StatusCode::PRECONDITION_FAILED {
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| parse_retry_after(value, jiff::Timestamp::now()));
        return Err(ExtractorError::RateLimited {
            code: Some("412".to_owned()),
            retry_after,
        });
    }
    ExtractorError::check_response(response)
}
