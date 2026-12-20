use std::{cmp::Reverse, collections::HashMap, sync::LazyLock};

use async_trait::async_trait;
use regex::Regex;
use reqwest::Client;
use rustc_hash::FxHashMap;
use serde_json::json;
use tracing::{debug, warn};
use url::form_urlencoded;

use crate::{
    extractor::{
        error::ExtractorError,
        platform_extractor::{Extractor, PlatformExtractor},
        platforms::tiktok::{
            metadata::{canonical_handle, metadata},
            models::{
                ApiLiveRoomResponse, PullData, QualityInfo, RoomUserInfo, SdkParams, StreamData,
                StreamDataInfo, StreamDetails, StreamUrlInfo, TiktokResponse, User,
            },
            utils::{
                TIKTOK_LIVE_REFERER, TIKTOK_WEB_URL, common_query_params, read_checked_response,
            },
        },
        utils::{capture_group_1_or_invalid_url, extras_get_bool, extras_get_str},
    },
    media::{MediaFormat, MediaInfo, PlatformMetadata, StreamFormat, StreamInfo},
    proxy::ProxyTarget,
};

pub static URL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https?://(?:www\.)?tiktok\.com/@([a-zA-Z0-9_.]+)/live/?(?:[?#].*)?$").unwrap()
});

pub(crate) static LIVE_INFO_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<script id="SIGI_STATE" type="application/json">(.*?)</script>"#).unwrap()
});

static STREAM_VARIANT_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"stream-\d+(?:_([A-Za-z0-9_-]+))?(?:\.|/|$)").unwrap());

/// `status` value reported by TikTok while a room/user is actively streaming.
pub(super) const ROOM_STATUS_LIVE: i32 = 2;

/// Which TikTok endpoint resolves room metadata and stream URLs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TikTokApiMode {
    /// `api-live/user/room` JSON, then the live page HTML if that fails.
    #[default]
    Auto,
    /// `GET https://www.tiktok.com/api-live/user/room/` only. Signature-free
    /// and cookie-free, so it is the preferred path.
    Web,
    /// Parse `SIGI_STATE` from `https://www.tiktok.com/@user/live` only.
    /// More exposed to bot challenges than the JSON API.
    Html,
}

impl From<&str> for TikTokApiMode {
    fn from(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "web" | "api" => Self::Web,
            "html" | "webhtml" | "page" => Self::Html,
            _ => Self::Auto,
        }
    }
}

impl std::fmt::Display for TikTokApiMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => write!(f, "auto"),
            Self::Web => write!(f, "web"),
            Self::Html => write!(f, "html"),
        }
    }
}

struct StreamLineContext<'a> {
    sdk_key: &'a str,
    quality_meta: Option<&'a QualityInfo>,
    fallback_codec: &'a str,
}

impl StreamLineContext<'_> {
    fn push_line(
        &self,
        streams: &mut Vec<StreamInfo>,
        line_name: &str,
        line: &StreamUrlInfo,
        fallback_params: Option<&SdkParams>,
        priority: u32,
        dedup_against: Option<(&str, &str, Option<&str>)>,
    ) {
        let is_dup = |url: &str, prev: Option<&str>| url.is_empty() || prev == Some(url);
        let prev_flv = dedup_against.map(|(f, _, _)| f).filter(|s| !s.is_empty());
        let prev_hls = dedup_against.map(|(_, h, _)| h).filter(|s| !s.is_empty());
        let prev_dash = dedup_against.and_then(|(_, _, d)| d);

        let flv = (!is_dup(&line.flv, prev_flv)).then_some(line.flv.as_str());
        let hls = (!is_dup(&line.hls, prev_hls)).then_some(line.hls.as_str());
        let dash = [line.cmaf.as_str(), line.dash.as_str()]
            .into_iter()
            .find(|url| TikTok::is_mpd_url(url) && !is_dup(url, prev_dash));

        if flv.is_none() && hls.is_none() && dash.is_none() {
            return;
        }

        let sdk_params: SdkParams = serde_json::from_str(&line.sdk_params).unwrap_or_default();
        let quality = self
            .quality_meta
            .map(TikTok::quality_label)
            .unwrap_or_else(|| TikTok::fallback_quality_label(self.sdk_key));

        let raw_codec = [
            sdk_params.v_codec.as_str(),
            fallback_params.map_or("", |p| p.v_codec.as_str()),
            self.quality_meta.map_or("", |q| q.v_codec.as_str()),
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("");
        let codec = TikTok::normalize_codec(raw_codec, self.fallback_codec);

        // `vbitrate` is already bits per second, the unit `StreamInfo` expects.
        let bitrate = [
            sdk_params.v_bitrate,
            fallback_params.map_or(0, |p| p.v_bitrate),
            self.quality_meta.map_or(0, |q| q.v_bit_rate),
        ]
        .into_iter()
        .find(|&b| b > 0)
        .unwrap_or(0);

        let fps = [
            sdk_params.fps,
            fallback_params.map_or(0.0, |p| p.fps),
            self.quality_meta.map_or(0.0, |q| q.fps),
        ]
        .into_iter()
        .find(|&f| f > 0.0)
        .unwrap_or(0.0);

        let resolution = [
            sdk_params.resolution.as_str(),
            fallback_params.map_or("", |p| p.resolution.as_str()),
            self.quality_meta.map_or("", |q| q.resolution.as_str()),
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("");

        let dr_type = [
            sdk_params.dr_type.as_str(),
            fallback_params.map_or("", |p| p.dr_type.as_str()),
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("");

        let only_audio_flag = self.sdk_key == "ao"
            || sdk_params.only_audio
            || fallback_params.is_some_and(|p| p.only_audio);

        let build_stream =
            |url: &str, stream_format: StreamFormat, media_format: MediaFormat, opt_in: bool| {
                let is_audio_only = only_audio_flag || TikTok::url_has_only_audio_param(url);
                let mut extras_map = serde_json::Map::with_capacity(5);
                extras_map.insert("sdk_key".to_owned(), json!(self.sdk_key));
                extras_map.insert("resolution".to_owned(), json!(resolution));
                extras_map.insert("line".to_owned(), json!(line_name));
                if !dr_type.is_empty() && !dr_type.eq_ignore_ascii_case("sdr") {
                    extras_map.insert("dr_type".to_owned(), json!(dr_type));
                }
                if self.sdk_key == "origin" && !is_audio_only && TikTok::is_raw_origin_url(url) {
                    extras_map.insert("is_raw_origin".to_owned(), json!(true));
                }
                let mut stream = StreamInfo::builder(url.to_owned(), stream_format, media_format)
                    .quality(quality.clone())
                    .bitrate(bitrate)
                    .priority(priority)
                    .codec(codec.clone())
                    .fps(fps)
                    .is_audio_only(is_audio_only)
                    .extras(serde_json::Value::Object(extras_map))
                    .build();
                stream.format_opt_in = opt_in;
                stream
            };

        if let Some(url) = flv {
            streams.push(build_stream(
                url,
                StreamFormat::Flv,
                MediaFormat::Flv,
                false,
            ));
        }
        if let Some(url) = hls {
            streams.push(build_stream(url, StreamFormat::Hls, MediaFormat::Ts, false));
        }
        if let Some(url) = dash {
            // Recording DASH depends on the download engine (Mesio supports it)
            // and FLV is what TikTok recordings have always used, so DASH is
            // only picked when the user asks for it.
            streams.push(build_stream(
                url,
                StreamFormat::Dash,
                MediaFormat::Fmp4,
                true,
            ));
        }
    }
}

pub struct TikTok {
    pub extractor: Extractor,
    pub api_mode: TikTokApiMode,
    /// Drop every non-`origin` quality when an `origin` stream exists.
    pub force_origin_quality: bool,
    pub(super) proxy: ProxyTarget,
    pub(super) platform_metadata: Option<PlatformMetadata>,
}

impl TikTok {
    const BASE_URL: &str = TIKTOK_WEB_URL;
    const API_LIVE_USER_ROOM_URL: &str = "https://www.tiktok.com/api-live/user/room/";
    const API_LIVE_SOURCE_TYPE: &str = "WEBSCENE_WEBAPP_LIVE_DETAIL";

    const DISCONTINUED_MESSAGE: &str =
        "We regret to inform you that we have discontinued operating TikTok";

    const UNEXPECTED_ERROR_MESSAGE: &str = "UNEXPECTED_EOF_WHILE_READING";

    /// `statusCode` of `api-live/user/room` for an unknown handle.
    const API_STATUS_USER_NOT_FOUND: i64 = 19881007;

    /// `LiveRoom.liveRoomStatus` values that mean the viewer is region blocked.
    const PAGE_STATUS_REGIONAL_UNAVAILABLE: i32 = -6;

    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Self {
        let mut extractor = Extractor::new("TikTok", url, client);

        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&cookies);
        }

        extractor.add_header_typed(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9");
        extractor.set_origin_static(Self::BASE_URL);
        extractor.set_referer_static(TIKTOK_LIVE_REFERER);

        let api_mode = extras_get_str(extras.as_ref(), "api_mode")
            .map(TikTokApiMode::from)
            .unwrap_or_default();
        let force_origin_quality =
            extras_get_bool(extras.as_ref(), "force_origin_quality").unwrap_or(false);

        Self {
            extractor,
            api_mode,
            force_origin_quality,
            proxy: ProxyTarget::System,
            platform_metadata: None,
        }
    }

    pub fn api_mode(mut self, mode: TikTokApiMode) -> Self {
        self.api_mode = mode;
        self
    }

    pub fn force_origin_quality(mut self, force: bool) -> Self {
        self.force_origin_quality = force;
        self
    }

    /// Returns the `@handle` portion of a live URL.
    pub fn extract_room_id(&self, url: &str) -> Result<String, ExtractorError> {
        Ok(capture_group_1_or_invalid_url(&URL_REGEX, url)?.to_owned())
    }

    fn api_live_room_url(unique_id: &str) -> String {
        let normalized = canonical_handle(unique_id).unwrap_or_else(|| {
            unique_id
                .trim()
                .trim_start_matches('@')
                .to_ascii_lowercase()
        });
        // The serializer borrows a non-`Send` encoder; keep it out of the
        // async body so the extractor future stays `Send`.
        let mut query = form_urlencoded::Serializer::new(String::new());
        for (key, value) in common_query_params() {
            query.append_pair(key, &value);
        }
        query.append_pair("uniqueId", &normalized);
        query.append_pair("sourceType", Self::API_LIVE_SOURCE_TYPE);
        format!("{}?{}", Self::API_LIVE_USER_ROOM_URL, query.finish())
    }

    async fn fetch_api_live_room_url(&self, url: &str) -> Result<RoomUserInfo, ExtractorError> {
        let response = self
            .extractor
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await?;
        let body = read_checked_response(response, "api-live/user/room").await?;
        let parsed: ApiLiveRoomResponse = serde_json::from_str(&body).map_err(|e| {
            ExtractorError::ValidationError(format!(
                "TikTok api-live response was not JSON ({e}); the request may be blocked"
            ))
        })?;

        if parsed.status_code == Self::API_STATUS_USER_NOT_FOUND {
            return Err(ExtractorError::StreamerNotFound);
        }
        match parsed.data {
            Some(info) if parsed.status_code == 0 => Ok(info),
            _ => Err(ExtractorError::ValidationError(format!(
                "TikTok api-live error {}: {}",
                parsed.status_code,
                parsed.message.unwrap_or_default()
            ))),
        }
    }

    /// Resolves room info through the JSON API. Works without cookies or a
    /// request signature; `sourceType` is mandatory or the API answers with a
    /// parameter error.
    pub(crate) async fn fetch_api_live_room(
        &self,
        unique_id: &str,
    ) -> Result<RoomUserInfo, ExtractorError> {
        let url = Self::api_live_room_url(unique_id);
        self.fetch_api_live_room_url(&url).await
    }

    async fn fetch_page_content(&self) -> Result<String, ExtractorError> {
        let response = self.extractor.get(&self.extractor.url).send().await?;
        let body = read_checked_response(response, "live page").await?;

        if body.contains(Self::DISCONTINUED_MESSAGE) {
            return Err(ExtractorError::RegionLockedContent);
        }

        if body.contains(Self::UNEXPECTED_ERROR_MESSAGE) {
            return Err(ExtractorError::ValidationError(
                "Unexpected error while reading page content".to_string(),
            ));
        }

        Ok(body)
    }

    fn extract_json_from_html<'a>(&self, html: &'a str) -> Result<&'a str, ExtractorError> {
        capture_group_1_or_invalid_url(&LIVE_INFO_REGEX, html).map_err(|_| {
            ExtractorError::ValidationError(
                "Failed to find live info data in page. Cookies may be required.".to_string(),
            )
        })
    }

    /// Resolves room info by scraping `SIGI_STATE` from the live page.
    pub(crate) async fn fetch_html_room(&self) -> Result<RoomUserInfo, ExtractorError> {
        let body = self.fetch_page_content().await?;
        let json_str = self.extract_json_from_html(&body)?;
        let json: TiktokResponse = serde_json::from_str(json_str)?;

        let live_room = json
            .live_room
            .ok_or_else(|| ExtractorError::ValidationError("Live room not found".to_string()))?;

        // Negative page statuses are viewer-side blocks; 0..=4 describe the
        // stream lifecycle and are fine.
        if live_room.status == Self::PAGE_STATUS_REGIONAL_UNAVAILABLE {
            return Err(ExtractorError::RegionLockedContent);
        }
        if live_room.status < 0 {
            return Err(ExtractorError::ValidationError(format!(
                "Live room unavailable (liveRoomStatus {})",
                live_room.status
            )));
        }

        live_room
            .user_info
            .ok_or_else(|| ExtractorError::ValidationError("User info not found".to_string()))
    }

    async fn fetch_room_info_with(&self, api_url: &str) -> Result<RoomUserInfo, ExtractorError> {
        match self.api_mode {
            TikTokApiMode::Web => self.fetch_api_live_room_url(api_url).await,
            TikTokApiMode::Html => self.fetch_html_room().await,
            TikTokApiMode::Auto => match self.fetch_api_live_room_url(api_url).await {
                Ok(info) => Ok(info),
                Err(
                    err @ (ExtractorError::StreamerNotFound | ExtractorError::RateLimited { .. }),
                ) => Err(err),
                Err(err) => {
                    warn!(
                        category = err.category(),
                        "TikTok api-live lookup failed; falling back to page HTML"
                    );
                    self.fetch_html_room().await
                }
            },
        }
    }

    async fn fetch_room_info(&self, unique_id: &str) -> Result<RoomUserInfo, ExtractorError> {
        let api_url = Self::api_live_room_url(unique_id);
        self.fetch_room_info_with(&api_url).await
    }

    fn quality_label(quality: &QualityInfo) -> String {
        if !quality.name.is_empty() {
            return quality.name.clone();
        }
        Self::fallback_quality_label(&quality.sdk_key)
    }

    fn fallback_quality_label(sdk_key: &str) -> String {
        match sdk_key {
            "origin" => "Original".to_string(),
            "ao" => "Audio".to_string(),
            other => other.to_string(),
        }
    }

    fn normalize_codec(codec: &str, fallback: &str) -> String {
        match codec.trim().to_ascii_lowercase().as_str() {
            "h264" | "avc" | "avc1" | "264" => "avc".to_string(),
            "h265" | "hevc" | "hvc1" | "hev1" | "265" | "bytevc1" => "hevc".to_string(),
            "" => fallback.to_string(),
            other => other.to_string(),
        }
    }

    fn url_has_only_audio_param(url: &str) -> bool {
        url::Url::parse(url).ok().is_some_and(|parsed| {
            parsed
                .query_pairs()
                .any(|(k, v)| k == "only_audio" && v == "1")
        })
    }

    /// True when the CDN filename has no variant suffix (`stream-<digits>.flv` / `/index.m3u8`)
    /// and is not an `only_audio=1` variant, indicating an untranscoded push origin stream.
    fn is_raw_origin_url(url: &str) -> bool {
        if url.is_empty() || Self::url_has_only_audio_param(url) {
            return false;
        }
        let path = url::Url::parse(url)
            .ok()
            .map(|parsed| parsed.path().to_owned());
        let path = path
            .as_deref()
            .unwrap_or_else(|| url.split(['?', '#']).next().unwrap_or(url));
        STREAM_VARIANT_REGEX
            .captures_iter(path)
            .last()
            .is_some_and(|caps| caps.get(1).is_none())
    }

    pub(super) fn process_pull_data(
        &self,
        pull_data: &PullData,
        fallback_codec: &str,
    ) -> Result<Vec<StreamInfo>, ExtractorError> {
        if pull_data.stream_data.is_empty() {
            return Ok(Vec::new());
        }

        let qualities: HashMap<&str, &QualityInfo> = pull_data
            .options
            .qualities
            .iter()
            .map(|q| (q.sdk_key.as_str(), q))
            .collect();

        let stream_info: StreamDataInfo =
            serde_json::from_str(&pull_data.stream_data).map_err(|e| {
                ExtractorError::ValidationError(format!("Failed to parse stream data JSON: {e}"))
            })?;

        let mut streams = Vec::with_capacity(stream_info.data.len() * 3);

        for (sdk_key, quality_info) in &stream_info.data {
            let quality_meta = qualities.get(sdk_key.as_str()).copied();
            if quality_meta.is_some_and(|q| q.disable != 0) {
                continue;
            }

            // Platform levels grow with quality; StreamSelector sorts priority
            // ascending, so invert them in steps of 10 to leave `+1` headroom
            // for backup lines without colliding with the next lower tier.
            let level = quality_meta.map_or(0, |q| q.level);
            let main_priority = if sdk_key == "ao" {
                1_100
            } else {
                u32::try_from(100 - level.clamp(0, 99))
                    .unwrap_or(100)
                    .saturating_mul(10)
            };

            let main = &quality_info.main_stream;
            let main_dash = [main.cmaf.as_str(), main.dash.as_str()]
                .into_iter()
                .find(|url| Self::is_mpd_url(url));

            let line_ctx = StreamLineContext {
                sdk_key,
                quality_meta,
                fallback_codec,
            };
            line_ctx.push_line(&mut streams, "main", main, None, main_priority, None);

            if let Some(backup) = quality_info.backup_stream.as_ref() {
                let main_params: Option<SdkParams> = serde_json::from_str(&main.sdk_params).ok();
                line_ctx.push_line(
                    &mut streams,
                    "backup",
                    backup,
                    main_params.as_ref(),
                    main_priority.saturating_add(1),
                    Some((main.flv.as_str(), main.hls.as_str(), main_dash)),
                );
            }
        }

        Ok(streams)
    }

    fn process_stream_data(
        &self,
        stream_data: &Option<StreamData>,
        fallback_codec: &str,
    ) -> Result<Vec<StreamInfo>, ExtractorError> {
        let Some(data) = stream_data else {
            return Ok(Vec::new());
        };
        self.process_pull_data(&data.pull_data, fallback_codec)
    }

    fn format_rank(format: StreamFormat) -> u8 {
        match format {
            StreamFormat::Flv => 0,
            StreamFormat::Hls => 1,
            StreamFormat::Dash => 2,
            _ => 3,
        }
    }

    /// Orders streams deterministically (non-DASH FLV/HLS before DASH, then
    /// priority and bitrate) and applies `force_origin_quality`.
    pub(super) fn finalize_streams(&self, streams: &mut Vec<StreamInfo>) {
        // Consumers that take the first listed stream (e.g. the web player)
        // must not land on DASH while FLV/HLS exist.
        streams.sort_by(|a, b| {
            (a.stream_format == StreamFormat::Dash)
                .cmp(&(b.stream_format == StreamFormat::Dash))
                .then_with(|| a.priority.cmp(&b.priority))
                .then_with(|| {
                    Self::format_rank(a.stream_format).cmp(&Self::format_rank(b.stream_format))
                })
                .then_with(|| Reverse(a.bitrate).cmp(&Reverse(b.bitrate)))
                .then_with(|| a.url.cmp(&b.url))
        });

        if self.force_origin_quality {
            let is_origin = |s: &StreamInfo| {
                s.extras.as_ref().and_then(|e| e.get("sdk_key")) == Some(&json!("origin"))
            };
            // An opt-in-only origin is not selectable by default, so it alone
            // must not remove every stream that is.
            let has_origin = streams.iter().any(|s| is_origin(s) && !s.format_opt_in);
            if has_origin {
                streams.retain(is_origin);
            } else {
                debug!("force_origin_quality set but TikTok offered no origin FLV/HLS stream");
            }
        }
    }

    /// Whether `url` addresses an MPEG-DASH manifest. The fMP4 field may also
    /// carry an HLS playlist, which must not be labelled DASH.
    pub(super) fn is_mpd_url(url: &str) -> bool {
        let has_mpd_extension = |path: &str| {
            let bytes = path.as_bytes();
            bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".mpd")
        };
        match url::Url::parse(url) {
            Ok(parsed) => has_mpd_extension(parsed.path()),
            Err(_) => has_mpd_extension(url.split(['?', '#']).next().unwrap_or(url)),
        }
    }

    /// Determines liveness from both `user.status` and `liveRoom.status` so a
    /// stale `user.status == 2` on an ended room (`liveRoom.status == 4`) is
    /// treated as offline.
    fn is_room_live(user: &User, stream_details: Option<&StreamDetails>) -> bool {
        let Some(details) = stream_details else {
            return false;
        };
        match (user.status, details.status) {
            (Some(u), Some(r)) => u == ROOM_STATUS_LIVE && r == ROOM_STATUS_LIVE,
            (Some(u), None) => u == ROOM_STATUS_LIVE,
            (None, Some(r)) => r == ROOM_STATUS_LIVE,
            (None, None) => false,
        }
    }

    fn build_media_info(&self, info: RoomUserInfo) -> Result<MediaInfo, ExtractorError> {
        let user = &info.user;
        let headers = Some(self.get_extractor().get_platform_headers_map());
        let mut extras = FxHashMap::default();
        extras.insert("unique_id".to_string(), user.unique_id.clone());
        if !user.room_id.is_empty() && user.room_id != "0" {
            // Consumed by the danmu service to open the webcast chat socket.
            extras.insert("room_id".to_string(), user.room_id.clone());
        }
        if !user.id.is_empty() && user.id != "0" {
            extras.insert("user_id".to_string(), user.id.clone());
        }

        let verified_metadata = self
            .extract_room_id(&self.extractor.url)
            .ok()
            .filter(|handle| {
                !user.unique_id.is_empty() && user.unique_id.eq_ignore_ascii_case(handle)
            })
            .and_then(|handle| metadata(&handle, &user.id));

        let stream_details = info.stream_details.as_ref();
        let title = stream_details.map(|d| d.title.clone()).unwrap_or_default();
        let artist = if user.nickname.is_empty() {
            user.unique_id.clone()
        } else {
            user.nickname.clone()
        };

        if !Self::is_room_live(user, stream_details) {
            let mut builder = MediaInfo::builder(self.extractor.url.clone(), title, artist)
                .artist_url(user.avatar_larger.clone())
                .cover_url_opt(stream_details.map(|d| d.cover_url.clone()))
                .is_live(false)
                .headers_opt(headers)
                .extras(extras);
            if let Some(meta) = verified_metadata {
                builder = builder.platform_metadata(meta);
            }
            return Ok(builder.build());
        }

        let stream_details = stream_details.ok_or_else(|| {
            ExtractorError::ValidationError("Stream details not found".to_string())
        })?;

        let mut streams = self.process_stream_data(&stream_details.stream_data, "avc")?;
        streams.extend(self.process_stream_data(&stream_details.hevc_stream_data, "hevc")?);
        self.finalize_streams(&mut streams);

        let is_live = !streams.is_empty();

        let mut builder = MediaInfo::builder(self.extractor.url.clone(), title, artist)
            .artist_url(user.avatar_larger.clone())
            .cover_url(stream_details.cover_url.clone())
            .live_start_time_unix(stream_details.start_time)
            .is_live(is_live)
            .streams(streams)
            .headers_opt(headers)
            .extras(extras);
        if let Some(meta) = verified_metadata {
            builder = builder.platform_metadata(meta);
        }
        Ok(builder.build())
    }

    pub(super) async fn extract_standard(
        &self,
        unique_id: &str,
    ) -> Result<MediaInfo, ExtractorError> {
        let info = self.fetch_room_info(unique_id).await?;
        debug!(
            unique_id = %unique_id,
            room_id = %info.user.room_id,
            user_status = ?info.user.status,
            room_status = ?info.stream_details.as_ref().and_then(|d| d.status),
            "TikTok room resolved"
        );
        self.build_media_info(info)
    }

    pub async fn get_live_info(&self) -> Result<MediaInfo, ExtractorError> {
        let unique_id = self.extract_room_id(&self.extractor.url)?;
        self.extract_standard(&unique_id).await
    }
}

#[async_trait]
impl PlatformExtractor for TikTok {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    fn set_proxy(&mut self, proxy: ProxyTarget) {
        self.proxy = proxy;
    }

    fn set_platform_metadata(&mut self, metadata: Option<PlatformMetadata>) {
        self.platform_metadata = metadata;
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        self.get_live_info().await
    }
}

#[cfg(test)]
mod tests {
    use tracing::Level;

    use super::*;
    use crate::extractor::{default::default_client, platform_extractor::PlatformExtractor};

    fn tiktok(extras: Option<serde_json::Value>) -> TikTok {
        TikTok::new(
            "https://www.tiktok.com/@test/live".to_string(),
            default_client(),
            None,
            extras,
        )
    }

    #[test]
    fn test_extract_room_id() {
        let tiktok = tiktok(None);
        assert_eq!(
            tiktok
                .extract_room_id("https://www.tiktok.com/@test/live")
                .unwrap(),
            "test"
        );
        assert_eq!(
            tiktok
                .extract_room_id("https://www.tiktok.com/@dj.ibai/live?lang=en")
                .unwrap(),
            "dj.ibai"
        );
        assert!(
            tiktok
                .extract_room_id("https://www.tiktok.com/@test")
                .is_err()
        );
    }

    #[test]
    fn api_mode_parses_from_extras() {
        assert_eq!(tiktok(None).api_mode, TikTokApiMode::Auto);
        assert_eq!(
            tiktok(Some(json!({"api_mode": "html"}))).api_mode,
            TikTokApiMode::Html
        );
        assert_eq!(
            tiktok(Some(json!({"api_mode": "WEB"}))).api_mode,
            TikTokApiMode::Web
        );
        assert_eq!(
            tiktok(Some(json!({"api_mode": "bogus"}))).api_mode,
            TikTokApiMode::Auto
        );
    }

    fn sample_room(status: i32, with_hevc: bool) -> RoomUserInfo {
        let stream_data = |codec: &str, keys: &[(&str, &str, u64, &str)]| {
            let data: serde_json::Map<String, serde_json::Value> = keys
                .iter()
                .map(|(key, res, vbitrate, suffix)| {
                    (
                        (*key).to_string(),
                        json!({
                            "main": {
                                "flv": format!("https://pull.example/{suffix}.flv"),
                                "hls": if *key == "ao" { String::new() } else { format!("https://pull.example/{suffix}.m3u8") },
                                "sdk_params": json!({"VCodec": codec, "vbitrate": vbitrate, "resolution": res}).to_string(),
                            }
                        }),
                    )
                })
                .collect();
            json!({
                "pull_data": {
                    "options": {"qualities": [
                        {"name": "Original", "sdk_key": "origin", "level": 10},
                        {"name": "720p", "sdk_key": "hd", "level": 3},
                    ]},
                    "stream_data": json!({"data": data}).to_string(),
                }
            })
        };
        let mut live_room = json!({
            "title": "Testing",
            "coverUrl": "https://cover.example/1.jpg",
            "startTime": 1789087176,
            "status": 2,
            "streamData": stream_data("h264", &[("origin", "1920x1080", 6000000, "o"), ("hd", "1280x720", 1800000, "hd"), ("ao", "", 0, "ao")]),
        });
        if with_hevc {
            live_room["hevcStreamData"] =
                stream_data("h265", &[("hd", "1280x720", 1300000, "hd5")]);
        }
        serde_json::from_value(json!({
            "user": {
                "id": "1",
                "nickname": "Tester",
                "uniqueId": "test",
                "roomId": 7684070622104374030u64,
                "status": status,
                "avatarLarger": "https://avatar.example/a.webp",
            },
            "liveRoom": live_room,
        }))
        .unwrap()
    }

    #[test]
    fn builds_streams_with_codec_quality_and_room_extras() {
        let media = tiktok(None).build_media_info(sample_room(2, true)).unwrap();
        assert!(media.is_live);
        assert_eq!(media.title, "Testing");
        assert_eq!(media.artist, "Tester");
        let extras = media.extras.as_ref().unwrap();
        assert_eq!(
            extras.get("room_id").map(String::as_str),
            Some("7684070622104374030")
        );
        assert_eq!(extras.get("unique_id").map(String::as_str), Some("test"));

        // origin flv+hls, hd flv+hls, ao flv, hevc hd flv+hls
        assert_eq!(media.streams.len(), 7);
        let origin = media
            .streams
            .iter()
            .find(|s| s.quality == "Original" && s.stream_format == StreamFormat::Flv)
            .unwrap();
        assert_eq!(origin.codec, "avc");
        assert_eq!(origin.bitrate, 6_000_000);
        assert_eq!(origin.priority, 900);
        let hevc = media.streams.iter().find(|s| s.codec == "hevc").unwrap();
        assert_eq!(hevc.quality, "720p");
        assert_eq!(hevc.priority, 970);
        let audio = media.streams.iter().find(|s| s.is_audio_only).unwrap();
        assert_eq!(audio.quality, "Audio");
        assert_eq!(audio.priority, 1_100);
        assert_eq!(audio.stream_format, StreamFormat::Flv);
    }

    #[test]
    fn force_origin_quality_keeps_only_origin() {
        let media = tiktok(Some(json!({"force_origin_quality": true})))
            .build_media_info(sample_room(2, true))
            .unwrap();
        assert_eq!(media.streams.len(), 2);
        assert!(media.streams.iter().all(|s| s.quality == "Original"));
    }

    #[test]
    fn offline_user_reports_not_live_with_room_id() {
        let media = tiktok(None)
            .build_media_info(sample_room(4, false))
            .unwrap();
        assert!(!media.is_live);
        assert!(media.streams.is_empty());
        assert_eq!(
            media
                .extras
                .as_ref()
                .and_then(|e| e.get("room_id"))
                .map(String::as_str),
            Some("7684070622104374030")
        );
    }

    /// Anonymised `api-live/user/room` response. H.264 offers `hd` and `ao`;
    /// HEVC offers `origin`, `hd` (no HLS), `sd` (empty `cmaf`), `ld` (an
    /// HLS playlist in `cmaf`) and `ao`.
    const API_LIVE_ROOM_FIXTURE: &str = include_str!("fixtures/api_live_room.json");

    /// Loads the fixture after `edit` rewrites the parsed `stream_data` of
    /// `streamData` / `hevcStreamData`.
    fn fixture_room(edit: impl Fn(&str, &mut serde_json::Value)) -> RoomUserInfo {
        let mut response: serde_json::Value = serde_json::from_str(API_LIVE_ROOM_FIXTURE).unwrap();
        for key in ["streamData", "hevcStreamData"] {
            let raw = &mut response["data"]["liveRoom"][key]["pull_data"]["stream_data"];
            let mut stream_data: serde_json::Value =
                serde_json::from_str(raw.as_str().unwrap()).unwrap();
            edit(key, &mut stream_data["data"]);
            *raw = json!(stream_data.to_string());
        }
        let parsed: ApiLiveRoomResponse = serde_json::from_value(response).unwrap();
        assert_eq!(parsed.status_code, 0);
        parsed.data.unwrap()
    }

    fn dash_streams(media: &MediaInfo) -> Vec<&StreamInfo> {
        media
            .streams
            .iter()
            .filter(|s| s.stream_format == StreamFormat::Dash)
            .collect()
    }

    fn find<'a>(streams: &[&'a StreamInfo], codec: &str, sdk_key: &str) -> &'a StreamInfo {
        streams
            .iter()
            .find(|s| {
                s.codec == codec
                    && s.extras.as_ref().and_then(|e| e.get("sdk_key")) == Some(&json!(sdk_key))
            })
            .copied()
            .unwrap_or_else(|| panic!("no {codec} {sdk_key} stream"))
    }

    #[test]
    fn emits_dash_for_mpd_cmaf_urls() {
        let media = tiktok(None)
            .build_media_info(fixture_room(|_, _| {}))
            .unwrap();

        // h264: hd flv+hls+dash, ao flv+dash. hevc: origin flv+hls+dash,
        // hd flv+dash, sd flv+hls, ld flv+hls, ao flv+dash.
        assert_eq!(media.streams.len(), 16);
        let dash = dash_streams(&media);
        assert_eq!(dash.len(), 5);
        for stream in &dash {
            assert_eq!(stream.media_format, MediaFormat::Fmp4);
            assert!(stream.url.contains("/index.mpd?"), "{}", stream.url);
            assert!(stream.format_opt_in);
        }
        assert!(
            media
                .streams
                .iter()
                .filter(|s| s.stream_format != StreamFormat::Dash)
                .all(|s| !s.format_opt_in)
        );

        let avc_hd = find(&dash, "avc", "hd");
        assert_eq!(avc_hd.quality, "720p");
        assert_eq!(avc_hd.bitrate, 1_000_000);
        assert_eq!(avc_hd.priority, 970);
        assert!(!avc_hd.is_audio_only);

        let hevc_origin = find(&dash, "hevc", "origin");
        assert_eq!(hevc_origin.quality, "Original");
        assert_eq!(hevc_origin.bitrate, 1_514_000);
        assert_eq!(hevc_origin.priority, 900);
        assert_eq!(
            hevc_origin.extras.as_ref().unwrap()["resolution"],
            "1080x1920"
        );

        // `hd` HEVC has no HLS, so DASH is its only segmented variant.
        let hevc_hd = find(&dash, "hevc", "hd");
        assert_eq!(hevc_hd.bitrate, 1_350_000);

        // The audio-only rendition is listed in both data sets; its codec
        // comes from `sdk_params`, which reports h264 in both.
        let audio: Vec<_> = dash.iter().filter(|s| s.is_audio_only).collect();
        assert_eq!(audio.len(), 2);
        assert!(audio.iter().all(|s| s.quality == "Audio"));
    }

    #[test]
    fn skips_empty_and_hls_cmaf_urls() {
        let media = tiktok(None)
            .build_media_info(fixture_room(|_, _| {}))
            .unwrap();
        let dash = dash_streams(&media);
        let sdk_keys = |codec: &str| -> Vec<&str> {
            let mut keys: Vec<&str> = dash
                .iter()
                .filter(|s| s.codec == codec)
                .filter_map(|s| s.extras.as_ref()?.get("sdk_key")?.as_str())
                .collect();
            keys.sort_unstable();
            keys
        };
        // h264 `ao` reports its codec as h264, like HEVC's `ao`.
        assert_eq!(sdk_keys("avc"), ["ao", "ao", "hd"]);
        // `sd` has an empty `cmaf` and `ld` an `.m3u8` one.
        assert_eq!(sdk_keys("hevc"), ["hd", "origin"]);
        assert!(
            media
                .streams
                .iter()
                .filter(|s| s.url.contains("/index.m3u8"))
                .all(|s| s.stream_format == StreamFormat::Hls)
        );
        // The `ld` HLS stream still comes from the `hls` field.
        assert_eq!(
            media
                .streams
                .iter()
                .filter(|s| s.extras.as_ref().unwrap()["sdk_key"] == "ld")
                .count(),
            2
        );
    }

    #[test]
    fn dash_field_is_used_when_it_holds_a_manifest() {
        let media = tiktok(None)
            .build_media_info(fixture_room(|key, data| {
                if key == "hevcStreamData" {
                    data["sd"]["main"]["dash"] =
                        json!("https://pull-dash.example.com/stage/sd5/index.mpd?sign=SIGNATURE");
                }
            }))
            .unwrap();
        let dash = dash_streams(&media);
        assert_eq!(
            find(&dash, "hevc", "sd").url,
            "https://pull-dash.example.com/stage/sd5/index.mpd?sign=SIGNATURE"
        );
    }

    #[test]
    fn quality_with_only_a_manifest_is_listed_as_dash() {
        let media = tiktok(None)
            .build_media_info(fixture_room(|key, data| {
                if key == "hevcStreamData" {
                    data["origin"]["main"]["flv"] = json!("");
                    data["origin"]["main"]["hls"] = json!("");
                }
            }))
            .unwrap();
        let origin: Vec<_> = media
            .streams
            .iter()
            .filter(|s| s.quality == "Original")
            .collect();
        assert_eq!(origin.len(), 1);
        assert_eq!(origin[0].stream_format, StreamFormat::Dash);
        assert!(origin[0].format_opt_in);
    }

    #[test]
    fn dash_variants_are_listed_after_flv_and_hls() {
        let media = tiktok(None)
            .build_media_info(fixture_room(|_, _| {}))
            .unwrap();
        // Consumers that take the first listed stream never start on DASH.
        let first_dash = media
            .streams
            .iter()
            .position(|s| s.stream_format == StreamFormat::Dash)
            .unwrap();
        assert!(first_dash > 0);
        assert!(
            media.streams[first_dash..]
                .iter()
                .all(|s| s.stream_format == StreamFormat::Dash)
        );
    }

    #[test]
    fn force_origin_quality_keeps_origin_dash() {
        let media = tiktok(Some(json!({"force_origin_quality": true})))
            .build_media_info(fixture_room(|_, _| {}))
            .unwrap();
        let formats: Vec<_> = media.streams.iter().map(|s| s.stream_format).collect();
        assert_eq!(
            formats,
            [StreamFormat::Flv, StreamFormat::Hls, StreamFormat::Dash]
        );
    }

    #[test]
    fn force_origin_quality_ignores_a_dash_only_origin() {
        let media = tiktok(Some(json!({"force_origin_quality": true})))
            .build_media_info(fixture_room(|key, data| {
                if key == "hevcStreamData" {
                    data["origin"]["main"]["flv"] = json!("");
                    data["origin"]["main"]["hls"] = json!("");
                }
            }))
            .unwrap();
        // Keeping only the DASH origin would leave nothing selectable by
        // default, so every stream stays.
        assert_eq!(media.streams.len(), 14);
        assert_eq!(media.streams[0].stream_format, StreamFormat::Flv);
    }

    #[test]
    fn mpd_detection_uses_the_path() {
        assert!(TikTok::is_mpd_url(
            "https://pull.example.com/stage/s_hd/index.mpd?auth_mode=2&sign=x"
        ));
        assert!(TikTok::is_mpd_url("https://pull.example.com/s/INDEX.MPD"));
        assert!(!TikTok::is_mpd_url(
            "https://pull.example.com/s/index.m3u8?next=a.mpd"
        ));
        assert!(!TikTok::is_mpd_url("https://pull.example.com/s.flv"));
        assert!(!TikTok::is_mpd_url(""));
    }

    #[test]
    fn api_live_room_url_lowercases_handle_and_uses_webscene_source_type() {
        let url = TikTok::api_live_room_url("@Stef_Gamingg");
        let parsed = url::Url::parse(&url).unwrap();
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        assert_eq!(
            params.get("uniqueId").map(String::as_str),
            Some("stef_gamingg")
        );
        assert_eq!(
            params.get("sourceType").map(String::as_str),
            Some("WEBSCENE_WEBAPP_LIVE_DETAIL")
        );
        assert_eq!(params.get("aid").map(String::as_str), Some("1988"));
        assert!(params.get("device_id").is_some_and(|id| id.len() == 19));
    }

    #[test]
    fn ended_live_room_status_overrides_stale_user_status_and_emits_metadata() {
        let mut room = sample_room(2, false);
        room.stream_details.as_mut().unwrap().status = Some(4);

        let media = tiktok(None).build_media_info(room).unwrap();
        assert!(!media.is_live);
        assert!(media.streams.is_empty());
        let meta = media
            .platform_metadata
            .expect("matching handle must emit PlatformMetadata even when offline");
        assert_eq!(meta.platform, "tiktok");
        assert_eq!(meta.schema_version, 1);
        assert_eq!(meta.data["unique_id"], "test");
        assert_eq!(meta.data["user_id"], "1");
    }

    #[test]
    fn mismatched_or_empty_handle_omits_platform_metadata() {
        // `tiktok(None)` targets `@test`, whereas `api_live_room.json` belongs to `@tester`.
        let media = tiktok(None)
            .build_media_info(fixture_room(|_, _| {}))
            .unwrap();
        assert!(media.platform_metadata.is_none());

        // Missing `uniqueId` must not be treated as a confirmed match.
        let mut missing_handle = sample_room(2, false);
        missing_handle.user.unique_id.clear();
        let media = tiktok(None).build_media_info(missing_handle).unwrap();
        assert!(media.platform_metadata.is_none());
    }

    #[test]
    fn backup_disabled_only_audio_and_raw_origin_streams_are_handled() {
        let room = fixture_room(|key, data| {
            if key == "hevcStreamData" {
                data["origin"]["main"]["flv"] = json!(
                    "https://pull-flv.example.com/stage/stream-1000000000000000001.flv?expire=1800"
                );
                data["origin"]["backup"] = json!({
                    "flv": "https://pull-flv-bk.example.com/stage/stream-1000000000000000001.flv?expire=1800",
                    "hls": data["origin"]["main"]["hls"].clone(),
                    "cmaf": "",
                    "sdk_params": "",
                });
                data["hd"]["backup"] = json!({
                    "flv": "",
                    "hls": "https://pull-hls-bk.example.com/stage/stream-1000000000000000001_hd5/index.m3u8?expire=1800",
                    "cmaf": "",
                    "sdk_params": "",
                });
                data["sd"]["main"]["sdk_params"] =
                    json!(json!({"VCodec": "h265", "only_audio": "1", "vbitrate": 0}).to_string());
            }
        });
        let mut room = room;
        // Mark `ld` disabled in `hevcStreamData` options.
        for q in &mut room
            .stream_details
            .as_mut()
            .unwrap()
            .hevc_stream_data
            .as_mut()
            .unwrap()
            .pull_data
            .options
            .qualities
        {
            if q.sdk_key == "ld" {
                q.disable = 1;
            }
        }

        let media = tiktok(None).build_media_info(room).unwrap();
        assert!(
            media
                .streams
                .iter()
                .all(|s| s.extras.as_ref().and_then(|e| e.get("sdk_key")) != Some(&json!("ld"))),
            "disabled quality must be skipped"
        );
        let origin_flvs: Vec<_> = media
            .streams
            .iter()
            .filter(|s| {
                s.stream_format == StreamFormat::Flv
                    && s.extras.as_ref().and_then(|e| e.get("sdk_key")) == Some(&json!("origin"))
            })
            .collect();
        assert_eq!(origin_flvs.len(), 2, "main and distinct backup FLV emitted");
        assert_eq!(origin_flvs[0].priority, 900);
        assert_eq!(origin_flvs[0].extras.as_ref().unwrap()["line"], "main");
        assert_eq!(
            origin_flvs[0].extras.as_ref().unwrap()["is_raw_origin"],
            json!(true)
        );
        assert_eq!(origin_flvs[1].priority, 901);
        assert_eq!(origin_flvs[1].extras.as_ref().unwrap()["line"], "backup");
        // Backup of a higher tier (`hd` level=3 -> 971) must strictly outrank
        // the next lower tier's main line (`sd` level=2 -> 980).
        let hd_backup_pos = media
            .streams
            .iter()
            .position(|s| {
                s.extras.as_ref().and_then(|e| e.get("sdk_key")) == Some(&json!("hd"))
                    && s.extras.as_ref().and_then(|e| e.get("line")) == Some(&json!("backup"))
            })
            .expect("hd backup emitted");
        let sd_main_pos = media
            .streams
            .iter()
            .position(|s| {
                s.extras.as_ref().and_then(|e| e.get("sdk_key")) == Some(&json!("sd"))
                    && s.extras.as_ref().and_then(|e| e.get("line")) == Some(&json!("main"))
            })
            .expect("sd main emitted");
        assert_eq!(media.streams[hd_backup_pos].priority, 971);
        assert_eq!(media.streams[sd_main_pos].priority, 980);
        assert!(hd_backup_pos < sd_main_pos);
        // Duplicate backup HLS URL matching main must not be emitted twice.
        let origin_hls_count = media
            .streams
            .iter()
            .filter(|s| {
                s.stream_format == StreamFormat::Hls
                    && s.extras.as_ref().and_then(|e| e.get("sdk_key")) == Some(&json!("origin"))
            })
            .count();
        assert_eq!(origin_hls_count, 1);

        let sd_streams: Vec<_> = media
            .streams
            .iter()
            .filter(|s| s.extras.as_ref().and_then(|e| e.get("sdk_key")) == Some(&json!("sd")))
            .collect();
        assert!(!sd_streams.is_empty());
        assert!(sd_streams.iter().all(|s| s.is_audio_only));
    }

    #[tokio::test]
    async fn bdturing_and_empty_200_return_rate_limited_without_html_fallback() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn serve_raw(raw_response: &'static str) -> String {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let _ = socket.write_all(raw_response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
            format!("http://{addr}/api-live/user/room/")
        }

        // Point the extractor URL at an unreachable port so any unintended HTML
        // fallback would fail with HttpError rather than propagating RateLimited.
        let extractor = TikTok::new(
            "http://127.0.0.1:1/@test/live".to_string(),
            default_client(),
            None,
            Some(json!({"api_mode": "auto"})),
        );

        let bdturing_url = serve_raw(
            "HTTP/1.1 200 OK\r\nbdturing-verify: 1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
        )
        .await;
        let err = extractor
            .fetch_room_info_with(&bdturing_url)
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                ExtractorError::RateLimited {
                    code: Some(ref code),
                    ..
                } if code == "bdturing"
            ),
            "expected bdturing RateLimited, got {err:?}"
        );

        let empty_url =
            serve_raw("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        let err = extractor
            .fetch_room_info_with(&empty_url)
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                ExtractorError::RateLimited {
                    code: Some(ref code),
                    ..
                } if code == "empty_200"
            ),
            "expected empty_200 RateLimited, got {err:?}"
        );
    }

    #[tokio::test]
    #[ignore]
    async fn test_extract() {
        tracing_subscriber::fmt()
            .with_max_level(Level::DEBUG)
            .init();

        let handle =
            std::env::var("TIKTOK_LIVE_HANDLE").unwrap_or_else(|_| "aljazeeraenglish".to_string());
        let mode = std::env::var("TIKTOK_API_MODE").unwrap_or_default();
        let tiktok = TikTok::new(
            format!("https://www.tiktok.com/@{handle}/live"),
            default_client(),
            None,
            Some(json!({"api_mode": mode})),
        );

        let media_info = tiktok.extract().await.unwrap();
        println!("{}", media_info.pretty_print());
    }
}
