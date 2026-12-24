//! Converts a live stream on its way through the proxy, for players that cannot
//! decode it.

use axum::body::Body;
use axum::http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use futures::TryStreamExt;

use super::upstream::insert_cors_headers;
use super::{Conversion, StreamProxyState};
use crate::api::error::ApiResult;

/// Answer with `upstream`, an FLV stream, as H.264 FLV.
///
/// FFmpeg reads the body from this process and never learns the address, so
/// the target checks, cookies and headers of the relay keep applying.
pub(super) async fn convert_upstream(
    state: &StreamProxyState,
    headers_in: &HeaderMap,
    upstream: reqwest::Response,
    conversion: Conversion,
) -> ApiResult<Response> {
    let Conversion::H264 = conversion;
    // Addresses of live streams carry keys, and errors end up in the log.
    let body = upstream.bytes_stream().map_err(reqwest::Error::without_url);
    let converted = state.hevc_converter.live(body).await?;

    let mut headers = super::super::private_response_headers();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("video/x-flv"));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
    insert_cors_headers(state, headers_in, &mut headers);
    Ok((headers, Body::from_stream(converted)).into_response())
}
