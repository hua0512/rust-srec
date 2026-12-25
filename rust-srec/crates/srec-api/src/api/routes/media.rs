//! Media routes.

mod h264;

use std::fmt::Write as _;
use std::path::PathBuf;

use axum::Router;
use axum::extract::{FromRef, Request, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_SECURITY_POLICY, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use srec_processors::hevc_playback::HevcConverter;
use tower_http::services::ServeFile;

pub use self::h264::{
    __path_get_h264_playlist, __path_get_h264_segment, get_h264_playlist, get_h264_segment,
};
use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::{ApiPath, ApiQuery};
use crate::api::server::AppState;

#[derive(Clone)]
pub struct MediaRouteState {
    auth_service: Option<std::sync::Arc<crate::api::auth_service::AuthService>>,
    session_repository: std::sync::Arc<dyn crate::database::repositories::SessionRepository>,
    hevc_converter: HevcConverter,
}

impl FromRef<AppState> for MediaRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            auth_service: state.auth_service.clone(),
            session_repository: state.session_repository.clone(),
            hevc_converter: state.hevc_converter.clone(),
        }
    }
}

impl MediaRouteState {
    /// Check that the caller may read media, and find the file of output `id`.
    ///
    /// Returns the path as stored and the one to open.
    async fn authorized_file(
        &self,
        headers: &HeaderMap,
        token: Option<&str>,
        id: &str,
    ) -> ApiResult<(String, PathBuf)> {
        crate::api::auth_request::authorize_request(
            self.auth_service.as_ref(),
            headers,
            token,
            crate::api::auth_request::AccessPolicy::Read,
        )
        .await?;

        let media = self.session_repository.get_media_output(id).await?;
        let path = normalize_media_path(&media.file_path);
        let exists = tokio::fs::try_exists(&path)
            .await
            .map_err(|error| ApiError::from(crate::Error::io_path("try_exists", &path, error)))?;
        if !exists {
            return Err(ApiError::not_found(format!("Media file not found: {id}")));
        }
        Ok((media.file_path, path))
    }
}

/// Create the media router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/{id}/content", get(get_media_content))
        .route("/{id}/h264/playlist.m3u8", get(get_h264_playlist))
        .route("/{id}/h264/segments/{index}", get(get_h264_segment))
}

#[derive(serde::Deserialize)]
pub struct MediaContentQuery {
    pub token: Option<String>,
    /// `1` or `true` asks for the file to be saved rather than displayed.
    pub download: Option<String>,
}

impl MediaContentQuery {
    fn wants_attachment(&self) -> bool {
        self.download.as_deref().is_some_and(|value| {
            value.eq_ignore_ascii_case("1") || value.eq_ignore_ascii_case("true")
        })
    }
}

/// Build a `Content-Disposition: attachment` value naming the media output's own file.
///
/// Both forms are emitted: the quoted ASCII `filename` for clients that read only that
/// one, and the RFC 5987 `filename*` carrying the original UTF-8 name. A stored path may
/// use either separator regardless of the host, so the last component is taken from both;
/// anything that could terminate the quoted form or smuggle a header (quotes, backslashes,
/// control characters) is dropped, and a name left empty falls back to the output id.
pub(super) fn attachment_disposition(file_path: &str, id: &str) -> String {
    let base = file_path.rsplit(['/', '\\']).next().unwrap_or_default();
    let sanitized: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '\\' | '/'))
        .collect();
    let name = if sanitized.trim().is_empty() {
        id
    } else {
        sanitized.trim()
    };

    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();

    format!(
        "attachment; filename=\"{ascii}\"; filename*=UTF-8''{}",
        percent_encode_attr_char(name)
    )
}

/// Percent-encode `value` down to RFC 5987 `attr-char`, the only bytes an `ext-value` may
/// carry unescaped.
fn percent_encode_attr_char(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
            encoded.push(*byte as char);
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

pub(crate) use crate::utils::fs::normalize_media_path;

#[utoipa::path(
    get,
    path = "/api/media/{id}/content",
    tag = "media",
    params(
        ("id" = String, Path, description = "Media output ID"),
        ("download" = Option<String>, Query, description = "Set to `1` or `true` to receive the file as an attachment")
    ),
    responses(
        (status = 200, description = "Media file content"),
        (status = 404, description = "Media not found", body = crate::api::error::ApiErrorResponse),
        (status = 401, description = "Unauthorized", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_media_content(
    State(state): State<MediaRouteState>,
    ApiPath(id): ApiPath<String>,
    ApiQuery(query): ApiQuery<MediaContentQuery>,
    req: Request,
) -> ApiResult<Response> {
    let (file_path, path) = state
        .authorized_file(req.headers(), query.token.as_deref(), &id)
        .await?;
    let wants_attachment = query.wants_attachment();

    match ServeFile::new(path).try_call(req).await {
        Ok(response) => {
            let mut response = response.into_response();
            // The type is guessed from the extension and the file is served on
            // the API origin, which the bundled deployment shares with the web
            // UI. A recorded XML, SVG or HTML file must not be sniffed into a
            // page there, and if opened directly gets no scripts and an opaque
            // origin. Players, images and `fetch` are unaffected.
            let headers = response.headers_mut();
            headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
            if wants_attachment
                && let Ok(value) = HeaderValue::from_str(&attachment_disposition(&file_path, &id))
            {
                response.headers_mut().insert(CONTENT_DISPOSITION, value);
            }
            Ok(response)
        }
        Err(error) => Err(ApiError::from(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_disposition_strips_characters_that_would_break_the_header() {
        assert_eq!(
            attachment_disposition("/output/r\"ec\tord\ning.mp4", "abc"),
            "attachment; filename=\"recording.mp4\"; filename*=UTF-8''recording.mp4"
        );
    }
}
