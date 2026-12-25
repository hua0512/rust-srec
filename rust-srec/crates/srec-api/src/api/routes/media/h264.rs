//! Recordings with HEVC video, converted to H.264 for browsers that cannot
//! play HEVC.

use axum::body::Body;
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};

use super::MediaRouteState;
use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::{ApiPath, ApiQuery};

#[derive(serde::Deserialize)]
pub struct H264Query {
    token: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/media/{id}/h264/playlist.m3u8",
    tag = "media",
    params(("id" = String, Path, description = "Media output ID")),
    responses(
        (status = 200, description = "HLS playlist whose segments are converted to H.264 when requested. A `token` query parameter is repeated in their URIs", content_type = "application/vnd.apple.mpegurl"),
        (status = 401, description = "Unauthorized", body = crate::api::error::ApiErrorResponse),
        (status = 404, description = "Media not found", body = crate::api::error::ApiErrorResponse),
        (status = 422, description = "The recording has no HEVC video (`MEDIA_NOT_HEVC`)", body = crate::api::error::ApiErrorResponse),
        (status = 500, description = "The recording cannot be read (`HEVC_CONVERSION_FAILED`)", body = crate::api::error::ApiErrorResponse),
        (status = 501, description = "FFmpeg is missing, too old or lacks a codec (`HEVC_CONVERSION_UNAVAILABLE`, with a `ConversionUnavailable` in `details`)", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_h264_playlist(
    State(state): State<MediaRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(query): ApiQuery<H264Query>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let (_, path) = state
        .authorized_file(&headers, query.token.as_deref(), &id)
        .await?;
    let recording = state.hevc_converter.recording(&path).await?;
    let credential = query
        .token
        .map(|token| {
            let encoded: String = url::form_urlencoded::byte_serialize(token.as_bytes()).collect();
            format!("?token={encoded}")
        })
        .unwrap_or_default();
    let playlist = recording.playlist(|index| format!("segments/{index}{credential}"));
    Ok((response_headers("application/vnd.apple.mpegurl"), playlist).into_response())
}

#[utoipa::path(
    get,
    path = "/api/media/{id}/h264/segments/{index}",
    tag = "media",
    params(
        ("id" = String, Path, description = "Media output ID"),
        ("index" = u32, Path, description = "Position in the playlist, from 0")
    ),
    responses(
        (status = 200, description = "Segment with H.264 video", content_type = "video/mp2t"),
        (status = 401, description = "Unauthorized", body = crate::api::error::ApiErrorResponse),
        (status = 404, description = "Media or segment not found", body = crate::api::error::ApiErrorResponse),
        (status = 422, description = "The recording has no HEVC video (`MEDIA_NOT_HEVC`)", body = crate::api::error::ApiErrorResponse),
        (status = 500, description = "FFmpeg failed (`HEVC_CONVERSION_FAILED`)", body = crate::api::error::ApiErrorResponse),
        (status = 501, description = "FFmpeg is missing, too old or lacks a codec (`HEVC_CONVERSION_UNAVAILABLE`)", body = crate::api::error::ApiErrorResponse),
        (status = 503, description = "Too many conversions are running (`HEVC_CONVERSION_BUSY`)", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_h264_segment(
    State(state): State<MediaRouteState>,
    ApiPath((id, index)): ApiPath<(String, String)>,
    ApiQuery(query): ApiQuery<H264Query>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let (_, path) = state
        .authorized_file(&headers, query.token.as_deref(), &id)
        .await?;
    // A path that does not parse is refused before the credential is checked,
    // so this comes after it.
    let index = index
        .parse()
        .map_err(|_| ApiError::not_found("The recording has no such segment"))?;
    let recording = state.hevc_converter.recording(&path).await?;
    let segment = state.hevc_converter.segment(&recording, index).await?;
    Ok((response_headers("video/mp2t"), Body::from_stream(segment)).into_response())
}

fn response_headers(content_type: &'static str) -> [(HeaderName, HeaderValue); 3] {
    [
        (CONTENT_TYPE, HeaderValue::from_static(content_type)),
        (CACHE_CONTROL, HeaderValue::from_static("private, no-store")),
        (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
    ]
}
