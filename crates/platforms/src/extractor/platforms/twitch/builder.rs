use std::sync::LazyLock;

use crate::extractor::error::ExtractorError;
use crate::extractor::hls_extractor::HlsExtractor;
use crate::extractor::platform_extractor::{Extractor, PlatformExtractor};
use crate::extractor::platforms::twitch::auth::resolve_oauth_token;
use crate::extractor::platforms::twitch::models::{
    PlaybackAccessToken, PlaybackAccessTokenResponse, TwitchResponse, ViewerAccessResponse,
};
use crate::extractor::utils::{capture_group_1_or_invalid_url, extras_get_str};
use crate::media::media_info::MediaInfo;
use crate::media::{StreamInfo, UnrecordableInfo, UnrecordableReason};
use async_trait::async_trait;
use jiff::Timestamp;
use rand::RngExt;
use regex::Regex;
use reqwest::Client;
use tracing::debug;

pub static URL_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https?://(?:www\.)?twitch\.tv/([^/?#]+)").unwrap());

/// The client ID of Twitch's web player, which GQL accepts without an account.
pub(super) const CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";

/// The endpoint for every Twitch GraphQL query.
pub(super) const GQL_URL: &str = "https://gql.twitch.tv/gql";

/// Holds a current picture of every live channel.
const PREVIEW_URL: &str = "https://static-cdn.jtvnw.net/previews-ttv";

/// Serves the playlists of live channels.
const USHER_URL: &str = "https://usher.ttvnw.net";

/// Whether Twitch lets the account (or a guest) watch a channel's stream.
const VIEWER_ACCESS_QUERY: &str =
    "query($login:String!){user(login:$login){stream{self{canWatch}}}}";

/// The preview picture of a live channel. Its address is the same for every
/// stream, and services such as Discord keep a copy per address, so the start of
/// the stream is added to it. They could show an earlier stream's picture otherwise.
fn preview_url(login: &str, live_start_time: Option<Timestamp>) -> String {
    let login = login.to_ascii_lowercase();
    let url = format!("{PREVIEW_URL}/live_user_{login}-1280x720.jpg");
    match live_start_time {
        Some(at) => format!("{url}?t={}", at.as_second()),
        None => url,
    }
}

pub struct Twitch {
    extractor: Extractor,
    gql_url: String,
    usher_url: String,
    /// Account OAuth token sent only on GraphQL API requests (`post_gql`),
    /// never stored in `extractor.platform_headers` or forwarded to CDN edges.
    oauth_token: Option<String>,
    /// Comma-separated `supported_codecs` usher parameter.
    supported_codecs: String,
}

impl std::fmt::Debug for Twitch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Twitch")
            .field("extractor", &self.extractor)
            .field("gql_url", &self.gql_url)
            .field("usher_url", &self.usher_url)
            .field(
                "oauth_token",
                &self.oauth_token.as_ref().map(|_| "[redacted]"),
            )
            .field("supported_codecs", &self.supported_codecs)
            .finish()
    }
}

/// Codecs usher can be offered. Twitch serves some qualities only in H.265 or
/// AV1, and only to a client that lists them; it may still serve H.264 for
/// renditions it re-encodes.
const KNOWN_CODECS: [&str; 3] = ["h264", "h265", "av1"];

/// The `supported_codecs` usher parameter from the platform option, given as
/// a list or a comma-separated string. Unknown names are dropped and an empty
/// selection falls back to H.264, which every recording path handles.
fn supported_codecs(extras: Option<&serde_json::Value>) -> String {
    let requested: Vec<String> = match extras.and_then(|extras| extras.get("supported_codecs")) {
        Some(serde_json::Value::Array(values)) => values
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect(),
        Some(serde_json::Value::String(value)) => value.split(',').map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    let mut codecs: Vec<&str> = Vec::new();
    for codec in requested {
        let codec = codec.trim().to_ascii_lowercase();
        if let Some(known) = KNOWN_CODECS.iter().find(|known| **known == codec)
            && !codecs.contains(known)
        {
            codecs.push(known);
        }
    }
    if codecs.is_empty() {
        codecs.push("h264");
    }
    codecs.join(",")
}

impl Twitch {
    const BASE_URL: &str = "https://www.twitch.tv";

    pub fn new(
        platform_url: String,
        client: Client,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Self {
        let mut extractor = Extractor::new("Twitch", platform_url, client);

        extractor.add_header_typed(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9");
        extractor.add_header_typed(reqwest::header::ACCEPT, "application/vnd.twitchtv.v5+json");
        extractor.set_referer_static(Self::BASE_URL);
        extractor.add_header_str("device-id", Self::get_device_id());
        extractor.add_header_str("Client-Id", CLIENT_ID);

        let supported_codecs = supported_codecs(extras.as_ref());
        let oauth_token = resolve_oauth_token(
            extras_get_str(extras.as_ref(), "oauth_token"),
            cookies.as_deref(),
        );

        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&cookies);
        }
        Self {
            extractor,
            gql_url: GQL_URL.to_owned(),
            usher_url: USHER_URL.to_owned(),
            oauth_token,
            supported_codecs,
        }
    }

    fn get_device_id() -> String {
        // random device id of 16 digits
        let device_id = format!(
            "{}",
            rand::rng().random_range(1000000000000000i64..9999999999999999i64)
        );
        device_id
    }

    pub fn extract_room_id(&self) -> Result<&str, ExtractorError> {
        capture_group_1_or_invalid_url(&URL_REGEX, &self.extractor.url)
    }

    #[doc(hidden)]
    pub fn configured_oauth_token(&self) -> Option<&str> {
        self.oauth_token.as_deref()
    }

    fn build_persisted_query_request(
        &self,
        operation_name: &str,
        sha256_hash: &str,
        variables: serde_json::Value,
    ) -> String {
        serde_json::to_string(&serde_json::json!({
            "operationName": operation_name,
            "extensions": {
                "persistedQuery": {
                    "version": 1,
                    "sha256Hash": sha256_hash,
                }
            },
            "variables": variables,
        }))
        .unwrap_or_else(|_| "{}".to_string())
    }

    async fn post_gql<T: for<'de> serde::Deserialize<'de>>(
        &self,
        body: String,
    ) -> Result<Vec<T>, ExtractorError> {
        let mut req = self.extractor.post(&self.gql_url).body(body);
        if let Some(token) = &self.oauth_token
            && let Ok(mut auth_value) =
                reqwest::header::HeaderValue::from_str(&format!("OAuth {token}"))
        {
            auth_value.set_sensitive(true);
            req = req.header(reqwest::header::AUTHORIZATION, auth_value);
        }
        let response = req.send().await?;
        // GQL rejects an invalid or revoked OAuth token with 401 instead of
        // falling back to anonymous access.
        if self.oauth_token.is_some() && response.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Err(ExtractorError::Authentication {
                code: "401".to_owned(),
            });
        }
        let response = ExtractorError::check_response(response)?;
        let body = response.text().await?;
        debug!(
            response_bytes = body.len(),
            "Received Twitch GraphQL response"
        );

        // Try to parse as array first, then as single object if that fails
        let responses: Vec<T> = match serde_json::from_str::<Vec<T>>(&body) {
            Ok(responses) => responses,
            Err(e) => {
                debug!(category = ?e.classify(), "Failed to parse Twitch response as array");
                // If parsing as array fails, try parsing as single object
                let single_response: T = serde_json::from_str(&body).inspect_err(|e2| {
                    debug!(category = ?e2.classify(), "Failed to parse Twitch response as single object");
                })?;
                vec![single_response]
            }
        };

        debug!(
            response_count = responses.len(),
            "Decoded Twitch GraphQL response"
        );
        Ok(responses)
    }

    pub async fn get_live_stream_info(&self) -> Result<MediaInfo, ExtractorError> {
        let room_id = self.extract_room_id()?;
        debug!("room_id: {}", room_id);
        let channel_shell_query = self.build_persisted_query_request(
            "ChannelShell",
            "fea4573a7bf2644f5b3f2cbbdcbee0d17312e48d2e55f080589d053aad353f11",
            serde_json::json!({
                "login": room_id,
            }),
        );
        let stream_metadata_query = self.build_persisted_query_request(
            "StreamMetadata",
            "b57f9b910f8cd1a4659d894fe7550ccc81ec9052c01e438b290fd66a040b9b93",
            serde_json::json!({
                "channelLogin": room_id,
                "previewImageURL": "",
                "includeIsDJ": true,
            }),
        );
        let queries_string = format!("[{channel_shell_query},{stream_metadata_query}]");

        debug!("Requesting Twitch channel metadata");

        let response = self.post_gql::<TwitchResponse>(queries_string).await?;

        let request_failed = || {
            let message = response
                .iter()
                .find_map(|r| r.errors.as_ref()?.first())
                .map_or("no data", |error| error.message.as_str());
            ExtractorError::ValidationError(format!("Twitch channel request failed: {message}"))
        };

        let mut valid_responses = response.iter().filter(|r| r.data.is_some());
        let channel_shell = valid_responses.next().ok_or_else(request_failed)?;

        // Try to get stream_metadata, if not available use channel_shell data.
        let stream_metadata = valid_responses.next().unwrap_or(channel_shell);

        let user_or_error = &channel_shell
            .data
            .as_ref()
            .and_then(|d| d.user_or_error.as_ref())
            .ok_or_else(request_failed)?;
        if user_or_error.typename == "UserDoesNotExist" {
            let reason = user_or_error.reason.as_deref().unwrap_or_default();
            debug!(reason, "Twitch reports the channel does not exist");
            return Err(
                if reason.starts_with("TOS_") || reason.eq_ignore_ascii_case("DMCA") {
                    ExtractorError::StreamerBanned
                } else {
                    ExtractorError::StreamerNotFound
                },
            );
        }

        // Try to get detailed user info from stream_metadata, fallback to user_or_error data
        let user_opt = stream_metadata.data.as_ref().and_then(|d| d.user.as_ref());

        // Determine if the stream is live
        let is_live = match user_opt {
            Some(user) => {
                user.stream.as_ref().and_then(|s| s.stream_type.as_deref()) == Some("live")
            }
            None => {
                // Fallback to user_or_error stream info
                user_or_error.stream.is_some()
            }
        };

        let artist = user_or_error.display_name.clone();

        // Get title from user's last_broadcast if available, otherwise use empty string
        let title = user_opt
            .and_then(|u| u.last_broadcast.as_ref())
            .and_then(|l| l.title.clone())
            .unwrap_or_default();

        // Get profile image URL, prefer from user_or_error
        let avatar_url = user_or_error.profile_image_url.clone();

        let stream = user_opt
            .and_then(|u| u.stream.as_ref())
            .or(user_or_error.stream.as_ref());

        let category = stream
            .and_then(|s| s.game.as_ref())
            .map(|g| vec![g.name.clone()]);

        let live_start_time = stream
            .and_then(|s| s.created_at.as_deref())
            .and_then(|s| s.parse().ok());

        let viewer_count = user_or_error.stream.as_ref().and_then(|s| s.viewers_count);

        let streams = if is_live {
            self.get_streams(room_id).await
        } else {
            Ok(None)
        };
        let refused = matches!(
            &streams,
            Err(ExtractorError::HttpError(error))
                if error.status() == Some(reqwest::StatusCode::FORBIDDEN)
        );
        let (streams, unrecordable) = if refused && self.is_viewer_refused(room_id).await {
            debug!("Twitch does not let this viewer watch the stream");
            let info = UnrecordableInfo::new(UnrecordableReason::PermissionRestricted, None);
            (Some(Vec::new()), Some(info))
        } else {
            (streams?, None)
        };

        let media_info = MediaInfo::builder(Self::BASE_URL, title, artist)
            .category_opt(category)
            .live_start_time_opt(live_start_time)
            .viewer_count_opt(viewer_count)
            .artist_url(avatar_url)
            .unrecordable_opt(unrecordable);
        Ok(match streams {
            Some(streams) => media_info
                .is_live(true)
                .cover_url(preview_url(room_id, live_start_time))
                .streams(streams)
                .headers(self.extractor.get_platform_headers_map())
                .build(),
            None => media_info.is_live(false).build(),
        })
    }

    /// The live playback token and its signature, or `None` when Twitch issues
    /// none because the channel is offline or does not exist.
    async fn playback_access_token(
        &self,
        rid: &str,
    ) -> Result<Option<PlaybackAccessToken>, ExtractorError> {
        let query = self.build_persisted_query_request(
            "PlaybackAccessToken",
            "ed230aa1e33e07eebb8928504583da78a5173989fadfb1ac94be06a04f3cdbe9",
            serde_json::json!({
                "isLive": true,
                "login": rid,
                "isVod": false,
                "vodID": "",
                "playerType": "site",
                "isClip": false,
                "clipID": "",
                "platform" : "site",
            }),
        );

        let response = self
            .post_gql::<PlaybackAccessTokenResponse>(query)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| {
                ExtractorError::ValidationError("Empty Twitch access token response".to_owned())
            })?;
        match response {
            PlaybackAccessTokenResponse {
                data: Some(data), ..
            } => Ok(data.stream_playback_access_token),
            PlaybackAccessTokenResponse { errors, .. } => {
                let message = errors
                    .into_iter()
                    .next()
                    .map_or_else(|| "no data".to_owned(), |error| error.message);
                Err(ExtractorError::ValidationError(format!(
                    "Twitch access token request failed: {message}"
                )))
            }
        }
    }

    /// Whether Twitch says that the account, or a guest, may not watch the live
    /// stream, for example because it is for subscribers only.
    ///
    /// Usher refuses playlists for other reasons too, so its status alone does
    /// not tell. A failed query counts as "not known to be refused".
    async fn is_viewer_refused(&self, login: &str) -> bool {
        let query = serde_json::json!({
            "query": VIEWER_ACCESS_QUERY,
            "variables": { "login": login },
        });
        match self
            .post_gql::<ViewerAccessResponse>(query.to_string())
            .await
        {
            Ok(responses) => responses
                .into_iter()
                .next()
                .and_then(|response| response.data?.user?.stream?.viewer?.can_watch)
                .is_some_and(|can_watch| !can_watch),
            Err(error) => {
                debug!(%error, "Could not ask Twitch who may watch the stream");
                false
            }
        }
    }

    /// The live variants, or `None` when the channel has no playable stream:
    /// no access token, or usher not yet (or no longer) serving a playlist,
    /// which lags the live status reported by GQL.
    pub async fn get_streams(&self, rid: &str) -> Result<Option<Vec<StreamInfo>>, ExtractorError> {
        let Some(token) = self.playback_access_token(rid).await? else {
            debug!("Twitch issued no playback token; treating the channel as offline");
            return Ok(None);
        };

        let m3u8_url = format!(
            "{}/api/v2/channel/hls/{}.m3u8",
            self.usher_url.trim_end_matches('/'),
            rid.to_ascii_lowercase()
        );
        let p = rand::rng().random_range(0..1_000_000u32).to_string();

        let result = self
            .extract_hls_stream_with_params(
                &self.extractor.client,
                Some(self.extractor.get_platform_headers().clone()),
                Some(&[
                    ("platform", "web"),
                    ("p", p.as_str()),
                    ("allow_source", "true"),
                    ("allow_audio_only", "true"),
                    ("playlist_include_framerate", "true"),
                    ("supported_codecs", self.supported_codecs.as_str()),
                    ("fast_bread", "true"),
                    ("token", token.value.as_str()),
                    ("sig", token.signature.as_str()),
                ]),
                &m3u8_url,
                None,
                None,
            )
            .await;

        match result {
            Ok(streams) => Ok(Some(streams)),
            Err(ExtractorError::HttpError(error))
                if error.status() == Some(reqwest::StatusCode::NOT_FOUND) =>
            {
                debug!("Twitch usher has no playlist for the channel; treating it as offline");
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}

impl HlsExtractor for Twitch {}

#[async_trait]
impl PlatformExtractor for Twitch {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        let media_info = self.get_live_stream_info().await?;
        Ok(media_info)
    }
}

#[cfg(test)]
mod tests {
    use tracing::Level;

    use crate::extractor::{
        default::default_client,
        error::ExtractorError,
        platforms::twitch::builder::Twitch,
        test_support::{serve_in_order, serve_once},
    };
    use crate::media::UnrecordableReason;

    const INVALID_TOKEN_BODY: &str = r#"{"error":"Unauthorized","status":401,"message":"The \"Authorization\" token is invalid."}"#;

    async fn post_against(
        oauth_token: Option<&str>,
        status: &'static str,
        body: &'static str,
    ) -> Result<Vec<serde_json::Value>, ExtractorError> {
        let extras = oauth_token.map(|token| serde_json::json!({ "oauth_token": token }));
        let mut twitch = Twitch::new(
            "https://www.twitch.tv/abby_".to_string(),
            default_client(),
            None,
            extras,
        );
        twitch.gql_url = serve_once(status, body).await;
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            twitch.post_gql::<serde_json::Value>("{}".to_owned()),
        )
        .await
        .expect("local GQL request timed out")
    }

    #[tokio::test]
    async fn rejected_oauth_token_is_an_authentication_failure() {
        let error = post_against(Some("revoked"), "401 Unauthorized", INVALID_TOKEN_BODY)
            .await
            .unwrap_err();

        assert!(
            matches!(&error, ExtractorError::Authentication { code } if code == "401"),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn browser_auth_token_cookie_authenticates_requests() {
        let mut twitch = Twitch::new(
            "https://www.twitch.tv/abby_".to_string(),
            default_client(),
            Some("unique_id=a; auth-token=revoked".to_owned()),
            None,
        );
        twitch.gql_url = serve_once("401 Unauthorized", INVALID_TOKEN_BODY).await;
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            twitch.post_gql::<serde_json::Value>("{}".to_owned()),
        )
        .await
        .expect("local GQL request timed out")
        .unwrap_err();

        assert!(
            matches!(error, ExtractorError::Authentication { .. }),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn anonymous_unauthorized_is_not_account_evidence() {
        let error = post_against(None, "401 Unauthorized", INVALID_TOKEN_BODY)
            .await
            .unwrap_err();

        assert!(matches!(error, ExtractorError::HttpError(_)), "{error:?}");
    }

    #[tokio::test]
    async fn gql_throttling_is_a_rate_limit() {
        let error = post_against(Some("valid"), "429 Too Many Requests", "{}")
            .await
            .unwrap_err();

        assert!(
            matches!(error, ExtractorError::RateLimited { .. }),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn oauth_token_is_excluded_from_platform_headers_and_debug_but_sent_on_gql() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (req_tx, req_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0_u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let raw = String::from_utf8_lossy(&buf[..n]).into_owned();
            let _ = req_tx.send(raw);
            let body = r#"[{"data":{}}]"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(resp.as_bytes()).await;
        });

        let mut twitch = Twitch::new(
            "https://www.twitch.tv/abby_".to_string(),
            default_client(),
            Some("auth-token=cookie_secret_tok".to_string()),
            Some(serde_json::json!({ "oauth_token": "extras_secret_tok" })),
        );
        twitch.gql_url = format!("http://{addr}/gql");

        let headers = twitch.extractor.get_platform_headers_map();
        assert!(
            !headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case("authorization")),
            "OAuth token must not leak into platform_headers / MediaInfo.headers: {headers:?}"
        );
        let dbg_str = format!("{twitch:?}");
        assert!(!dbg_str.contains("extras_secret_tok"), "{dbg_str}");
        assert!(!dbg_str.contains("cookie_secret_tok"), "{dbg_str}");

        twitch
            .post_gql::<serde_json::Value>("{}".to_owned())
            .await
            .unwrap();

        let raw_http = req_rx.await.unwrap();
        assert!(
            raw_http
                .lines()
                .any(|line| line.eq_ignore_ascii_case("authorization: OAuth extras_secret_tok")),
            "expected Authorization header on GQL request:\n{raw_http}"
        );
    }

    #[tokio::test]
    async fn failed_channel_request_reports_the_reason_from_twitch() {
        for body in [
            r#"[{"errors":[{"message":"service timeout"}],"data":null}]"#,
            r#"[{"data":{"userOrError":null},"errors":[{"message":"service timeout","path":["userOrError"]}]}]"#,
        ] {
            let (url, _) = serve_in_order(vec![("200 OK", body)]).await;
            let mut twitch = Twitch::new(
                "https://www.twitch.tv/abby_".to_string(),
                default_client(),
                None,
                None,
            );
            twitch.gql_url = url;
            let error = twitch.get_live_stream_info().await.unwrap_err();
            assert!(
                matches!(&error, ExtractorError::ValidationError(message) if message.contains("service timeout")),
                "{error:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_refused_playlist_is_restricted_only_if_twitch_says_so() {
        const METADATA: &str = r#"[
            {"data":{"userOrError":{"__typename":"User","id":"1","login":"abby_","displayName":"Abby","profileImageURL":"","stream":{"id":"2","type":"live","createdAt":"2026-01-02T03:04:05Z","game":null,"__typename":"Stream"}}}},
            {"data":{"user":{"__typename":"User","id":"1","profileImageURL":"","lastBroadcast":{"id":"2","title":"subs only","__typename":"Broadcast"},"stream":{"id":"2","type":"live","createdAt":"2026-01-02T03:04:05Z","game":null,"__typename":"Stream"}}}}
        ]"#;
        const TOKEN: &str =
            r#"{"data":{"streamPlaybackAccessToken":{"value":"{}","signature":"s"}}}"#;

        for (access, restricted) in [
            (
                r#"{"data":{"user":{"stream":{"self":{"canWatch":false}}}}}"#,
                true,
            ),
            (
                r#"{"data":{"user":{"stream":{"self":{"canWatch":true}}}}}"#,
                false,
            ),
            (
                r#"{"errors":[{"message":"service error"}],"data":null}"#,
                false,
            ),
        ] {
            let (url, _) = serve_in_order(vec![
                ("200 OK", METADATA),
                ("200 OK", TOKEN),
                ("403 Forbidden", "[]"),
                ("200 OK", access),
            ])
            .await;
            let mut twitch = Twitch::new(
                "https://www.twitch.tv/Abby_".to_string(),
                default_client(),
                None,
                None,
            );
            twitch.gql_url = url.clone();
            twitch.usher_url = url;
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                twitch.get_live_stream_info(),
            )
            .await
            .expect("local requests timed out");
            if restricted {
                let media = result.unwrap();
                assert!(media.is_live && media.streams.is_empty());
                assert_eq!(media.title, "subs only");
                assert_eq!(
                    media.cover_url.as_deref(),
                    Some(
                        "https://static-cdn.jtvnw.net/previews-ttv/live_user_abby_-1280x720.jpg?t=1767323045"
                    )
                );
                assert_eq!(
                    media.unrecordable.map(|info| info.reason),
                    Some(UnrecordableReason::PermissionRestricted)
                );
            } else {
                assert!(
                    matches!(&result, Err(ExtractorError::HttpError(error)) if error.status() == Some(reqwest::StatusCode::FORBIDDEN)),
                    "{access}: {result:?}"
                );
            }
        }
    }

    #[tokio::test]
    #[ignore]
    async fn test_get_live_stream_info() {
        tracing_subscriber::fmt()
            .with_max_level(Level::DEBUG)
            .with_test_writer()
            .init();
        let twitch = Twitch::new(
            "https://www.twitch.tv/abby_".to_string(),
            default_client(),
            None,
            None,
        );
        let media_info = twitch.get_live_stream_info().await.unwrap();
        println!("{media_info:?}");
    }
}
