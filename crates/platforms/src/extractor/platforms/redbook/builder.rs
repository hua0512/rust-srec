use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use regex::Regex;
use reqwest::Client;
use reqwest::header::{
    ACCEPT, ACCEPT_LANGUAGE, COOKIE, HeaderMap, HeaderValue, LOCATION, ORIGIN, REFERER,
    USER_AGENT as HEADER_USER_AGENT,
};
use rustc_hash::FxHashMap;
use tracing::debug;

use crate::{
    extractor::{
        default::DEFAULT_UA,
        error::ExtractorError,
        platform_extractor::{Extractor, PlatformExtractor},
        platforms::redbook::{
            guest::{
                WEB_ACTIVATE_URL, WEB_ORIGIN, WEB_REFERER, WebGuestPool, global_web_guest_pool,
            },
            metadata::{
                self, canonical_short_link_key, canonical_user_id, is_short_link_host,
                metadata_user_id, parse_deeplink, parse_room_from_url, valid_room_id,
            },
            models::{CurrentRoomResponse, PullConfig},
            rate_limit::{
                RedBookEndpoint, RedBookRateLimiter, ShortLinkCache, ShortLinkTarget,
                global_rate_limiter, global_short_link_cache, no_redirect_client,
            },
            signing,
        },
    },
    media::{
        MediaFormat, MediaInfo, PlatformMetadata, StreamFormat, StreamInfo, UnrecordableInfo,
        UnrecordableReason,
    },
    proxy::ProxyTarget,
};

pub static URL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?i:https?://)?(?:(?i:(?:www\.)?xhslink\.(?:com|cn)/[moan])/[a-zA-Z0-9_-]+|(?i:(?:(?:www\.|live-room\.)?xiaohongshu\.com|(?:www\.)?rednote\.com))/(?:hina/)?livestream/(?:dynpath[a-zA-Z0-9_-]+/)?[a-zA-Z0-9_-]+)/?(?:[?#]|$)",
    )
    .unwrap()
});

const DEFAULT_QUALITY: &str = "原画";
const DEFAULT_CODEC_H264: &str = "avc";
const DEFAULT_CODEC_H265: &str = "hevc";
const DEFAULT_CODEC_H266: &str = "vvc";
const DEFAULT_QUALITY_TYPE: &str = "HD";
const M3U8_EXTENSION: &str = ".m3u8";
const FLV_EXTENSION: &str = ".flv";
const XHS_CDN_FLV_PREFIX: &str = "http://live-source-play.xhscdn.com/live/";
const USER_AGENT: &str = "ios/7.830 (ios 17.0; ; iPhone 15 (A2846/A3089/A3090/A3092))";
const ROOM_INFO_URL: &str =
    "https://live-room.xiaohongshu.com/api/sns/red/live/h5/v1/room/current_room_info";
const WEB_ROOM_INFO_URL: &str =
    "https://live-room.xiaohongshu.com/api/sns/red/live/web/v1/room/current_room_info";
const SHARE_SOURCE: &str = "share_out_of_app";
const MAX_SHORT_LINK_HOPS: usize = 4;
const ROOM_NOT_FOUND_CODE: i64 = -20_011;
const REGION_LOCKED_CODE: i64 = -99_990_003;
const SESSION_EXPIRED_CODE: i64 = -100;
const STATUS_LIVE: i64 = 2;
const STATUS_ENDED: i64 = 3;
const STATUS_BANNED: i64 = 4;

pub struct RedBook {
    pub extractor: Extractor,
    pub _extras: Option<serde_json::Value>,
    proxy: ProxyTarget,
    platform_metadata: Option<PlatformMetadata>,
    rate_limiter: Option<Arc<RedBookRateLimiter>>,
    guest_pool: Option<Arc<WebGuestPool>>,
    short_link_cache: Option<Arc<ShortLinkCache>>,
    room_info_url: Cow<'static, str>,
    web_room_info_url: Cow<'static, str>,
    web_activate_url: Cow<'static, str>,
    #[cfg(test)]
    short_link_client_override: Option<Client>,
}

/// RedBook is a social media platform that is similar to Instagram.
/// Credits to DouyinLiveRecorder for the original extraction logic.
impl RedBook {
    const BASE_URL: &str = "https://app.xhs.cn";

    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Self {
        let mut extractor = Extractor::new("RedBook", url, client);
        extractor.set_origin_and_referer_static(Self::BASE_URL);
        extractor.add_header_str(HEADER_USER_AGENT, USER_AGENT);

        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&cookies);
        }

        Self {
            extractor,
            _extras: extras,
            proxy: ProxyTarget::System,
            platform_metadata: None,
            rate_limiter: None,
            guest_pool: None,
            short_link_cache: None,
            room_info_url: Cow::Borrowed(ROOM_INFO_URL),
            web_room_info_url: Cow::Borrowed(WEB_ROOM_INFO_URL),
            web_activate_url: Cow::Borrowed(WEB_ACTIVATE_URL),
            #[cfg(test)]
            short_link_client_override: None,
        }
    }

    /// Returns the proxy route configured on this extractor.
    pub fn proxy(&self) -> &ProxyTarget {
        &self.proxy
    }

    /// Returns fresh verified platform metadata attached to this extractor, if any.
    pub fn platform_metadata(&self) -> Option<&PlatformMetadata> {
        self.platform_metadata.as_ref()
    }

    fn rate_limiter(&self) -> &RedBookRateLimiter {
        self.rate_limiter
            .as_deref()
            .unwrap_or_else(|| global_rate_limiter())
    }

    fn guest_pool(&self) -> Arc<WebGuestPool> {
        self.guest_pool
            .as_ref()
            .map(Arc::clone)
            .unwrap_or_else(global_web_guest_pool)
    }

    fn short_link_cache(&self) -> &ShortLinkCache {
        self.short_link_cache
            .as_deref()
            .unwrap_or_else(|| global_short_link_cache())
    }

    fn has_fresh_input_user_id(&self) -> bool {
        metadata::extract_profile_user_id(&self.extractor.url).is_some()
            || self
                .platform_metadata
                .as_ref()
                .and_then(|meta| metadata_user_id(&self.extractor.url, meta))
                .is_some()
    }

    fn classify_http_stream_url(raw: &str) -> Option<(StreamFormat, MediaFormat)> {
        let parsed = reqwest::Url::parse(raw).ok()?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return None;
        }
        let path = parsed.path().to_ascii_lowercase();
        if path.ends_with(M3U8_EXTENSION) {
            Some((StreamFormat::Hls, MediaFormat::Ts))
        } else if path.ends_with(FLV_EXTENSION) {
            Some((StreamFormat::Flv, MediaFormat::Flv))
        } else {
            None
        }
    }

    fn normalize_codec(
        explicit: Option<&str>,
        codec_v2: Option<&str>,
        default_codec: &str,
    ) -> &'static str {
        for candidate in [explicit, codec_v2, Some(default_codec)]
            .into_iter()
            .flatten()
        {
            match candidate.to_ascii_lowercase().as_str() {
                "h266" | "vvc" | "ef6" | "266" => return DEFAULT_CODEC_H266,
                "h265" | "hevc" | "ef5" | "265" => return DEFAULT_CODEC_H265,
                "h264" | "avc" | "ef4" | "264" => return DEFAULT_CODEC_H264,
                _ => {}
            }
        }
        DEFAULT_CODEC_H264
    }

    fn build_stream_candidate(
        url: &str,
        desc: &StreamDescriptor<'_>,
        is_backup: bool,
    ) -> Option<(u8, StreamInfo)> {
        let (format, media_format) = Self::classify_http_stream_url(url)?;
        let is_bak = is_backup || url.contains("bak");
        let codec_tag = match desc.codec {
            DEFAULT_CODEC_H265 => Some("H265"),
            DEFAULT_CODEC_H266 => Some("H266"),
            _ => None,
        };
        let display_quality = match codec_tag {
            Some(tag) => format!("{} ({tag})", desc.quality),
            None => desc.quality.to_owned(),
        };

        let tier = match (desc.codec == DEFAULT_CODEC_H266, is_bak) {
            (false, false) => 0,
            (false, true) => 1,
            (true, false) => 3,
            (true, true) => 4,
        };

        let extras = serde_json::json!({
            "quality_type": desc.quality_type,
            "width": desc.width,
            "height": desc.height,
            "line": if is_bak { "backup" } else { "main" },
        });

        let mut builder = StreamInfo::builder(url.to_owned(), format, media_format)
            .quality(display_quality)
            .extras(extras)
            .codec(desc.codec.to_owned())
            .is_headers_needed(true);
        if let Some(bitrate) = desc.bitrate {
            builder = builder.bitrate(bitrate);
        }
        Some((tier, builder.build()))
    }

    fn collect_stream_objects(
        stream_objects: &[serde_json::Value],
        default_codec: &str,
        default_width: u32,
        default_height: u32,
        out: &mut Vec<(u8, StreamInfo)>,
    ) {
        for stream_obj in stream_objects {
            let desc = StreamDescriptor {
                codec: Self::normalize_codec(
                    stream_obj.get("codec").and_then(|v| v.as_str()),
                    stream_obj.get("codec_v2").and_then(|v| v.as_str()),
                    default_codec,
                ),
                quality: stream_obj
                    .get("quality_type_name")
                    .or_else(|| stream_obj.get("qualityTypeName"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(DEFAULT_QUALITY),
                quality_type: stream_obj
                    .get("quality_type")
                    .or_else(|| stream_obj.get("qualityType"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(DEFAULT_QUALITY_TYPE),
                width: stream_obj
                    .get("width")
                    .and_then(|v| v.as_u64())
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|&v| v > 0)
                    .unwrap_or(default_width),
                height: stream_obj
                    .get("height")
                    .and_then(|v| v.as_u64())
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|&v| v > 0)
                    .unwrap_or(default_height),
                bitrate: stream_obj
                    .get("max_bitrate")
                    .or_else(|| stream_obj.get("bitrate"))
                    .or_else(|| stream_obj.get("avg_bitrate"))
                    .and_then(|v| v.as_u64())
                    .filter(|&v| v > 0),
            };

            if let Some(url) = stream_obj
                .get("master_url")
                .or_else(|| stream_obj.get("masterUrl"))
                .or_else(|| stream_obj.get("url"))
                .and_then(|v| v.as_str())
                && let Some(candidate) = Self::build_stream_candidate(url, &desc, false)
            {
                out.push(candidate);
            }

            if let Some(backups) = stream_obj
                .get("backup_urls")
                .or_else(|| stream_obj.get("backupUrls"))
                .and_then(|v| v.as_array())
            {
                for backup in backups.iter().filter_map(|v| v.as_str()) {
                    if let Some(candidate) = Self::build_stream_candidate(backup, &desc, true) {
                        out.push(candidate);
                    }
                }
            }
        }
    }

    fn collect_pull_config_streams(
        pull_config: &PullConfig,
        deeplink_flv_url: Option<&str>,
    ) -> Vec<StreamInfo> {
        let mut candidates = Vec::new();
        let default_width = pull_config
            .media
            .as_ref()
            .map(|m| m.width)
            .filter(|&w| w > 0)
            .unwrap_or(pull_config.width);
        let default_height = pull_config
            .media
            .as_ref()
            .map(|m| m.height)
            .filter(|&h| h > 0)
            .unwrap_or(pull_config.height);

        if let Some(h264) = &pull_config.h264 {
            Self::collect_stream_objects(
                h264,
                DEFAULT_CODEC_H264,
                default_width,
                default_height,
                &mut candidates,
            );
        }
        if let Some(h265) = &pull_config.h265 {
            Self::collect_stream_objects(
                h265,
                DEFAULT_CODEC_H265,
                default_width,
                default_height,
                &mut candidates,
            );
        }
        if let Some(streams) = &pull_config.streams {
            Self::collect_stream_objects(
                streams,
                DEFAULT_CODEC_H264,
                default_width,
                default_height,
                &mut candidates,
            );
        }
        if let Some(ef4_streams) = &pull_config.ef4_streams {
            Self::collect_stream_objects(
                ef4_streams,
                DEFAULT_CODEC_H264,
                default_width,
                default_height,
                &mut candidates,
            );
        }
        if let Some(flv_url) = deeplink_flv_url
            && let Some((format, media_format)) = Self::classify_http_stream_url(flv_url)
        {
            candidates.push((
                2,
                StreamInfo::builder(flv_url.to_owned(), format, media_format)
                    .quality(DEFAULT_QUALITY)
                    .codec(DEFAULT_CODEC_H264)
                    .is_headers_needed(true)
                    .build(),
            ));
        }

        // Order primary EF4/EF5 before backup URLs, deeplink FLV, and EF6 (VVC).
        candidates.sort_by_key(|(tier, _)| *tier);
        let mut seen = HashSet::new();
        let mut streams = Vec::with_capacity(candidates.len());
        for (_, mut stream) in candidates {
            if seen.insert(stream.url.clone()) {
                stream.priority = streams.len() as u32;
                streams.push(stream);
            }
        }
        streams
    }

    fn room_info_request(&self, room_id: &str) -> Result<reqwest::RequestBuilder, ExtractorError> {
        let mut url = reqwest::Url::parse(self.room_info_url.as_ref())
            .map_err(|e| ExtractorError::InvalidUrl(e.to_string()))?;
        url.query_pairs_mut()
            .append_pair("room_id", room_id)
            .append_pair("source", SHARE_SOURCE);
        // The signature covers the exact encoded path and query sent on the wire.
        let content = &url[url::Position::BeforePath..];
        let user_a1 = self
            .extractor
            .cookies
            .get("a1")
            .map(String::as_str)
            .filter(|a1| !a1.is_empty());
        let signature = signing::sign(content, user_a1.unwrap_or("1221"));
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/plain, */*"),
        );
        let request = if user_a1.is_some() {
            self.extractor.get(url.as_str())
        } else {
            // Without a non-empty `a1`, fall back to a genuinely anonymous request:
            // never attach partial user cookies alongside an anonymous `1221` signature.
            let mut anon_headers = self.extractor.get_platform_headers().clone();
            anon_headers.remove(COOKIE);
            self.extractor
                .client
                .get(url.as_str())
                .headers(anon_headers)
                .query(&self.extractor.platform_params)
        };
        Ok(request.headers(headers).header("X-s", signature))
    }

    fn parse_room_info_with_hint(
        &self,
        body: &str,
        requested_room_id: &str,
        url_host_id: Option<&str>,
    ) -> Result<(MediaInfo, Option<i64>, bool), ExtractorError> {
        let response: CurrentRoomResponse = serde_json::from_str(body)?;
        if response.code == Some(ROOM_NOT_FOUND_CODE) {
            let mut media = MediaInfo::builder(&self.extractor.url, "", "")
                .is_live(false)
                .build();
            let observed = url_host_id.and_then(canonical_user_id);
            if let Some(uid) = observed.as_deref() {
                media.platform_metadata = metadata::metadata(&self.extractor.url, uid);
            }
            return Ok((media, None, observed.is_some()));
        }
        if response.code == Some(REGION_LOCKED_CODE) {
            return Err(ExtractorError::RegionLockedContent);
        }
        if !response.success {
            return Err(ExtractorError::ValidationError(format!(
                "RedBook room-info request failed (code: {:?})",
                response.code
            )));
        }
        let data = response.data.ok_or_else(|| {
            ExtractorError::ValidationError("RedBook room-info response is missing data".into())
        })?;
        let room = data.room_info.ok_or_else(|| {
            ExtractorError::ValidationError(
                "RedBook room-info response is missing room_info".into(),
            )
        })?;
        let host = data.host_info.unwrap_or_default();
        let deeplink = room
            .deeplink
            .as_deref()
            .map(parse_deeplink)
            .unwrap_or_default();
        let artist = host
            .nick_name
            .filter(|name| !name.is_empty())
            .or(deeplink.host_nickname)
            .unwrap_or_default();
        let artist_url = host
            .avatar
            .filter(|avatar| !avatar.is_empty())
            .or(deeplink.host_avatar);
        let title = room
            .room_title
            .as_deref()
            .filter(|title| !title.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if artist.is_empty() {
                    String::new()
                } else {
                    format!("{artist} 的直播")
                }
            });

        let observed_user_id = host
            .user_id
            .as_deref()
            .and_then(canonical_user_id)
            .or(deeplink.host_id)
            .or_else(|| url_host_id.and_then(canonical_user_id));
        let has_observed_user_id = observed_user_id.is_some();
        let observed_metadata = observed_user_id
            .as_deref()
            .and_then(|uid| metadata::metadata(&self.extractor.url, uid));

        let status = room.status;
        if status == Some(STATUS_BANNED) {
            let mut media = MediaInfo::builder(&self.extractor.url, title, artist)
                .artist_url_opt(artist_url)
                .cover_url_opt(room.room_cover)
                .is_live(false)
                .unrecordable(UnrecordableInfo::new(UnrecordableReason::Banned, None))
                .build();
            media.platform_metadata = observed_metadata;
            return Ok((media, status, has_observed_user_id));
        }

        let is_live = status == Some(STATUS_LIVE);
        let mut media = MediaInfo::builder(&self.extractor.url, title, artist)
            .artist_url_opt(artist_url)
            .cover_url_opt(room.room_cover)
            .is_live(is_live)
            .build();
        media.platform_metadata = observed_metadata;

        if !is_live {
            return Ok((media, status, has_observed_user_id));
        }

        let room_id = room
            .room_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .unwrap_or(requested_room_id);
        if !valid_room_id(room_id) {
            return Err(ExtractorError::ValidationError(
                "RedBook returned an invalid room ID".into(),
            ));
        }

        let mut extras = FxHashMap::default();
        extras.insert("room_id".to_owned(), room_id.to_owned());
        media.extras = Some(extras);

        let is_restricted = room.monetize_type.unwrap_or(0) > 0
            || room
                .pull_config
                .as_ref()
                .and_then(|config| config.media.as_ref())
                .and_then(|m| m.custom_info.as_ref())
                .and_then(|ci| ci.paid)
                == Some(true)
            || room.join_limit_types.iter().any(|&limit| limit != 0);

        if let Some(config) = &room.pull_config {
            media.streams = Self::collect_pull_config_streams(config, deeplink.flv_url.as_deref());
        } else if let Some(flv_url) = deeplink.flv_url.as_deref()
            && let Some((format, media_format)) = Self::classify_http_stream_url(flv_url)
        {
            media.streams.push(
                StreamInfo::builder(flv_url.to_owned(), format, media_format)
                    .quality(DEFAULT_QUALITY)
                    .priority(0)
                    .codec(DEFAULT_CODEC_H264)
                    .is_headers_needed(true)
                    .build(),
            );
        }

        if is_restricted && media.streams.is_empty() {
            media.unrecordable = Some(UnrecordableInfo::new(
                UnrecordableReason::PermissionRestricted,
                None,
            ));
            return Ok((media, status, has_observed_user_id));
        }

        if media.streams.is_empty() {
            media.streams = [
                (FLV_EXTENSION, StreamFormat::Flv, MediaFormat::Flv),
                (M3U8_EXTENSION, StreamFormat::Hls, MediaFormat::Ts),
            ]
            .into_iter()
            .enumerate()
            .map(|(priority, (extension, format, media_format))| {
                StreamInfo::builder(
                    format!("{XHS_CDN_FLV_PREFIX}{room_id}{extension}"),
                    format,
                    media_format,
                )
                .quality(DEFAULT_QUALITY)
                .priority(priority as u32)
                .codec(DEFAULT_CODEC_H264)
                .is_headers_needed(true)
                .build()
            })
            .collect();
        }
        media.headers = Some(self.extractor.get_platform_headers_map());
        Ok((media, status, has_observed_user_id))
    }

    async fn resolve_room_target(&self) -> Result<ShortLinkTarget, ExtractorError> {
        let initial_url = metadata::parse_normalized_url(&self.extractor.url).ok_or_else(|| {
            ExtractorError::InvalidUrl(format!("Invalid RedBook URL: {}", self.extractor.url))
        })?;
        if let Some((room_id, host_id)) = parse_room_from_url(&initial_url) {
            return Ok(ShortLinkTarget { room_id, host_id });
        }

        let short_key = canonical_short_link_key(&self.extractor.url);
        if let Some(key) = short_key.as_deref()
            && let Some(cached) = self.short_link_cache().get(key)
        {
            return Ok(cached);
        }

        let client = self.short_link_http_client()?;
        let mut current = initial_url;
        for _ in 0..MAX_SHORT_LINK_HOPS {
            let allowlisted = current.host_str().is_some_and(is_short_link_host);
            #[cfg(test)]
            let allowlisted = allowlisted || self.short_link_client_override.is_some();
            if !allowlisted {
                return Err(ExtractorError::ValidationError(
                    "RedBook share link did not resolve to a live room".into(),
                ));
            }

            self.rate_limiter()
                .acquire(&self.proxy, RedBookEndpoint::ShortLinkResolve)
                .await?;

            // Never send user cookies to short-link hosts; only inspect 3xx Location.
            let response = client
                .get(current.as_str())
                .header(HEADER_USER_AGENT, USER_AGENT)
                .header(ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9")
                .send()
                .await?;
            self.rate_limiter().check_http_throttle(
                &self.proxy,
                RedBookEndpoint::ShortLinkResolve,
                &response,
            )?;

            if !response.status().is_redirection() {
                return Err(ExtractorError::ValidationError(
                    "RedBook share link did not resolve to a live room".into(),
                ));
            }
            let Some(location) = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
            else {
                return Err(ExtractorError::ValidationError(
                    "RedBook share link redirect is missing Location header".into(),
                ));
            };
            self.rate_limiter()
                .record_success(&self.proxy, RedBookEndpoint::ShortLinkResolve);

            let next = current
                .join(location)
                .map_err(|e| ExtractorError::InvalidUrl(e.to_string()))?;
            if let Some((room_id, host_id)) = parse_room_from_url(&next) {
                let target = ShortLinkTarget { room_id, host_id };
                if let Some(key) = short_key {
                    self.short_link_cache().insert(key, target.clone());
                }
                return Ok(target);
            }
            if next.host_str().is_some_and(is_short_link_host) {
                current = next;
                continue;
            }
            #[cfg(test)]
            if self.short_link_client_override.is_some()
                && next.host_str() == current.host_str()
                && next.port_or_known_default() == current.port_or_known_default()
            {
                current = next;
                continue;
            }
            return Err(ExtractorError::ValidationError(
                "RedBook share link did not resolve to a live room".into(),
            ));
        }

        Err(ExtractorError::ValidationError(
            "RedBook share link exceeded redirect hop limit".into(),
        ))
    }

    fn short_link_http_client(&self) -> Result<Client, ExtractorError> {
        #[cfg(test)]
        if let Some(client) = &self.short_link_client_override {
            return Ok(client.clone());
        }
        no_redirect_client(&self.proxy)
    }

    async fn fetch_web_room_host_id_once(
        &self,
        room_id: &str,
        a1: &str,
        web_session: &str,
    ) -> Result<WebHostLookup, ExtractorError> {
        self.rate_limiter()
            .acquire(&self.proxy, RedBookEndpoint::WebRoomInfo)
            .await?;

        let mut url = reqwest::Url::parse(self.web_room_info_url.as_ref())
            .map_err(|e| ExtractorError::InvalidUrl(e.to_string()))?;
        url.query_pairs_mut().append_pair("room_id", room_id);
        let content = &url[url::Position::BeforePath..];
        let signature = signing::sign(content, a1);

        let mut headers = HeaderMap::new();
        headers.insert(HEADER_USER_AGENT, HeaderValue::from_static(DEFAULT_UA));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/plain, */*"),
        );
        headers.insert(ORIGIN, HeaderValue::from_static(WEB_ORIGIN));
        headers.insert(REFERER, HeaderValue::from_static(WEB_REFERER));
        let mut cookie = HeaderValue::from_str(&format!("web_session={web_session}"))
            .map_err(|e| ExtractorError::ValidationError(format!("Invalid guest cookie: {e}")))?;
        cookie.set_sensitive(true);
        headers.insert(COOKIE, cookie);
        let sig_header = HeaderValue::from_str(&signature)
            .map_err(|e| ExtractorError::ValidationError(format!("Invalid X-s header: {e}")))?;
        headers.insert("X-s", sig_header);

        // Build directly on `self.extractor.client` to isolate desktop UA and
        // guest cookies from the iOS UA and user cookies on `self.extractor`.
        let response = self
            .extractor
            .client
            .get(url)
            .headers(headers)
            .send()
            .await?;
        self.rate_limiter().check_http_throttle(
            &self.proxy,
            RedBookEndpoint::WebRoomInfo,
            &response,
        )?;
        let response = ExtractorError::check_response(response)?;
        let parsed: CurrentRoomResponse = response.json().await?;
        if parsed.code == Some(SESSION_EXPIRED_CODE) {
            return Ok(WebHostLookup::SessionExpired);
        }
        self.rate_limiter()
            .record_success(&self.proxy, RedBookEndpoint::WebRoomInfo);
        if !parsed.success {
            return Ok(WebHostLookup::Unavailable);
        }
        let host_id = parsed
            .data
            .and_then(|data| data.host_info)
            .and_then(|host| host.user_id)
            .as_deref()
            .and_then(canonical_user_id);
        Ok(WebHostLookup::Resolved(host_id))
    }

    /// Recovers `host_info.user_id` for an ended room via the anonymous Web
    /// guest `web/v1/room/current_room_info` endpoint, refreshing an expired
    /// guest session at most once.
    async fn recover_ended_host_id(&self, room_id: &str) -> Result<Option<String>, ExtractorError> {
        let pool = self.guest_pool();
        let creds = pool
            .credentials(
                &self.extractor.client,
                &self.proxy,
                self.rate_limiter(),
                self.web_activate_url.as_ref(),
            )
            .await?;
        match self
            .fetch_web_room_host_id_once(room_id, &creds.a1, &creds.web_session)
            .await?
        {
            WebHostLookup::Resolved(uid) => Ok(uid),
            WebHostLookup::Unavailable => Ok(None),
            WebHostLookup::SessionExpired => {
                pool.invalidate(&self.proxy, &creds.web_session);
                let refreshed = pool
                    .credentials(
                        &self.extractor.client,
                        &self.proxy,
                        self.rate_limiter(),
                        self.web_activate_url.as_ref(),
                    )
                    .await?;
                match self
                    .fetch_web_room_host_id_once(room_id, &refreshed.a1, &refreshed.web_session)
                    .await?
                {
                    WebHostLookup::Resolved(uid) => Ok(uid),
                    WebHostLookup::Unavailable | WebHostLookup::SessionExpired => Ok(None),
                }
            }
        }
    }

    async fn extract_room_with_hint(
        &self,
        room_id: &str,
        url_host_id: Option<&str>,
    ) -> Result<MediaInfo, ExtractorError> {
        if !valid_room_id(room_id) {
            return Err(ExtractorError::ValidationError(
                "RedBook room ID is invalid".into(),
            ));
        }
        self.rate_limiter()
            .acquire(&self.proxy, RedBookEndpoint::H5RoomInfo)
            .await?;
        let response = self.room_info_request(room_id)?.send().await?;
        self.rate_limiter().check_http_throttle(
            &self.proxy,
            RedBookEndpoint::H5RoomInfo,
            &response,
        )?;
        let response = ExtractorError::check_response(response)?;
        self.rate_limiter()
            .record_success(&self.proxy, RedBookEndpoint::H5RoomInfo);
        let body = response.text().await?;
        let (mut media, status, has_observed_user_id) =
            self.parse_room_info_with_hint(&body, room_id, url_host_id)?;

        // For ended rooms, recover `host_info.user_id` via Web guest only when
        // neither redirect/deeplink nor fresh input metadata already identified the host.
        if status == Some(STATUS_ENDED) && !has_observed_user_id && !self.has_fresh_input_user_id()
        {
            match self.recover_ended_host_id(room_id).await {
                Ok(Some(uid)) => {
                    media.platform_metadata = metadata::metadata(&self.extractor.url, &uid);
                }
                Ok(None) => {}
                Err(error) => {
                    debug!(
                        room_id,
                        error = %error,
                        "RedBook ended-room host_id recovery skipped"
                    );
                }
            }
        }

        Ok(media)
    }

    pub async fn get_live_info(&self) -> Result<MediaInfo, ExtractorError> {
        let target = self.resolve_room_target().await?;
        self.extract_room_with_hint(&target.room_id, target.host_id.as_deref())
            .await
    }
}

struct StreamDescriptor<'a> {
    codec: &'static str,
    quality: &'a str,
    quality_type: &'a str,
    width: u32,
    height: u32,
    bitrate: Option<u64>,
}

enum WebHostLookup {
    Resolved(Option<String>),
    SessionExpired,
    Unavailable,
}

#[async_trait]
impl PlatformExtractor for RedBook {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        self.get_live_info().await
    }

    fn set_proxy(&mut self, proxy: ProxyTarget) {
        self.proxy = proxy;
    }

    fn set_platform_metadata(&mut self, metadata: Option<PlatformMetadata>) {
        self.platform_metadata = metadata;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extractor::default::{create_client_builder, default_client};
    use crate::extractor::test_support::{Reply, serve_in_order};
    use serde_json::{Value, json};

    const UID: &str = "5c0a7ed2000000000701d3bd";
    const SHARER_UID: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";

    fn extractor(cookies: Option<&str>) -> RedBook {
        extractor_for_url("https://xhslink.com/m/test", cookies)
    }

    fn extractor_for_url(url: &str, cookies: Option<&str>) -> RedBook {
        let mut redbook = RedBook::new(
            url.to_owned(),
            default_client(),
            cookies.map(str::to_string),
            None,
        );
        redbook.rate_limiter = Some(Arc::new(RedBookRateLimiter::new_unpaced()));
        redbook.guest_pool = Some(Arc::new(WebGuestPool::default()));
        redbook.short_link_cache = Some(Arc::new(ShortLinkCache::new()));
        // Keep unit tests isolated from live upstream endpoints unless overridden.
        redbook.web_room_info_url = Cow::Borrowed("http://127.0.0.1:1/unused-web-room");
        redbook.web_activate_url = Cow::Borrowed("http://127.0.0.1:1/unused-web-activate");
        redbook
    }

    fn live_response() -> Value {
        json!({
            "success": true, "code": 0,
            "data": {
                "room_info": {
                    "room_id": "resolved123",
                    "room_title": "a,undefined!",
                    "status": 2,
                    "room_cover": "https://example.invalid/cover.jpg",
                    "deeplink": format!("xhsdiscover://live_audience?room_id=resolved123&host_id={UID}&appuid={SHARER_UID}")
                },
                "host_info": {"nick_name": "artist", "avatar": "https://example.invalid/avatar.jpg"}
            }
        })
    }

    #[test]
    fn url_regex_covers_short_links_and_livestream_variants_only() {
        for valid in [
            "https://xhslink.com/m/844vKmW30jz",
            "https://xhslink.com/o/share123",
            "https://xhslink.com/a/abc_123",
            "https://xhslink.cn/n/AbC-99?from=app",
            "https://www.xiaohongshu.com/livestream/570574639368374994",
            "https://www.xiaohongshu.com/livestream/dynpathTest/570574639368374994?source=share_out_of_app",
            "https://www.xiaohongshu.com/hina/livestream/570574639368374994/",
            "https://live-room.xiaohongshu.com/livestream/570574639368374994",
            "https://www.rednote.com/livestream/570574639368374994",
            "HTTPS://XHSLINK.COM/O/share123",
            "HTTPS://WWW.XIAOHONGSHU.COM/livestream/570574639368374994",
        ] {
            assert!(URL_REGEX.is_match(valid), "should match: {valid}");
        }
        for invalid in [
            "https://www.xiaohongshu.com/user/profile/5c0a7ed2000000000701d3bd",
            "https://www.rednote.com/user/profile/5c0a7ed2000000000701d3bd",
            "https://xhslink.com/m/abc/extra",
            "https://xhslink.com/z/abc",
            "https://www.xiaohongshu.com/livestream/",
            "https://www.xiaohongshu.com/LIVESTREAM/123456",
            "https://www.xiaohongshu.com/livestream/123456/extra",
            "https://www.xiaohongshu.com/livestream/room%2F123",
            "https://example.invalid/livestream/123456",
        ] {
            assert!(!URL_REGEX.is_match(invalid), "should not match: {invalid}");
        }
    }

    #[test]
    fn signs_room_requests_and_falls_back_to_anonymous_a1_when_cookie_lacks_a1() {
        for (cookie, expected_a1, expect_cookie_header) in [
            (None, "1221", false),
            (Some("a1=test-cookie"), "test-cookie", true),
            (Some("web_session=test"), "1221", false),
            (Some("a1=; web_session=test"), "1221", false),
        ] {
            let request = extractor(cookie)
                .room_info_request("room123")
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(
                request.url().as_str(),
                format!("{ROOM_INFO_URL}?room_id=room123&source=share_out_of_app")
            );
            assert_eq!(
                request.headers().get(COOKIE).is_some(),
                expect_cookie_header,
                "cookie={cookie:?}"
            );
            let signature = request.headers()["x-s"].to_str().unwrap();
            let (content_length, digest, a1) = signing::tests::decode_request_fields(signature);
            let content = &request.url()[url::Position::BeforePath..];
            assert_eq!(content_length as usize, content.len());
            use md5::{Digest, Md5};
            assert_eq!(&digest, &Md5::digest(content.as_bytes())[..8]);
            assert_eq!(a1, expected_a1);
        }
    }

    #[test]
    fn live_room_uses_api_metadata_deeplink_host_id_and_replay_title_stays_live() {
        let (media, _, _) = extractor(None)
            .parse_room_info_with_hint(&live_response().to_string(), "requested123", None)
            .unwrap();
        assert!(media.is_live);
        assert_eq!(media.site_url, "https://xhslink.com/m/test");
        assert_eq!(media.title, "a,undefined!");
        assert_eq!(media.artist, "artist");
        assert_eq!(
            media
                .platform_metadata
                .as_ref()
                .and_then(|meta| metadata_user_id("https://xhslink.com/m/test", meta))
                .as_deref(),
            Some(UID)
        );
        assert_eq!(media.streams.len(), 2);
        assert_eq!(
            media.streams[0].url,
            "http://live-source-play.xhscdn.com/live/resolved123.flv"
        );
        assert_eq!(
            media.streams[1].url,
            "http://live-source-play.xhscdn.com/live/resolved123.m3u8"
        );
        assert_eq!(
            media
                .extras
                .as_ref()
                .and_then(|extras| extras.get("room_id"))
                .map(String::as_str),
            Some("resolved123")
        );
        assert!(!media.headers.unwrap().contains_key("x-s"));

        // status == 2 is live even when title is empty or mentions "回放".
        for title in [json!("无回放直播"), json!(""), Value::Null] {
            let mut response = live_response();
            response["data"]["room_info"]["room_title"] = title;
            let (media, _, _) = extractor(None)
                .parse_room_info_with_hint(&response.to_string(), "requested123", None)
                .unwrap();
            assert!(media.is_live);
            assert!(!media.streams.is_empty());
        }

        // Sparse room_id falls back to requested_room_id.
        let mut sparse = live_response();
        sparse["data"]["room_info"]["room_id"] = Value::Null;
        let (media, _, _) = extractor(None)
            .parse_room_info_with_hint(&sparse.to_string(), "requested123", None)
            .unwrap();
        assert_eq!(
            media.streams[0].url,
            "http://live-source-play.xhscdn.com/live/requested123.flv"
        );
    }

    #[test]
    fn banned_and_restricted_rooms_set_unrecordable_without_synthetic_streams() {
        let mut banned = live_response();
        banned["data"]["room_info"]["status"] = json!(4);
        let (media, _, _) = extractor(None)
            .parse_room_info_with_hint(&banned.to_string(), "requested123", None)
            .unwrap();
        assert!(!media.is_live);
        assert!(media.streams.is_empty());
        assert_eq!(
            media.unrecordable.map(|u| u.reason),
            Some(UnrecordableReason::Banned)
        );

        let mut paid = live_response();
        paid["data"]["room_info"]["monetize_type"] = json!(1);
        paid["data"]["room_info"]["pull_config"] = json!({"h264":[],"h265":[]});
        let (media, _, _) = extractor(None)
            .parse_room_info_with_hint(&paid.to_string(), "requested123", None)
            .unwrap();
        assert!(media.is_live);
        assert!(media.streams.is_empty());
        assert_eq!(
            media.unrecordable.map(|u| u.reason),
            Some(UnrecordableReason::PermissionRestricted)
        );

        let mut limited = live_response();
        limited["data"]["room_info"]["join_limit_types"] = json!([2]);
        let (media, _, _) = extractor(None)
            .parse_room_info_with_hint(&limited.to_string(), "requested123", None)
            .unwrap();
        assert!(media.streams.is_empty());
        assert_eq!(
            media.unrecordable.map(|u| u.reason),
            Some(UnrecordableReason::PermissionRestricted)
        );
    }

    #[test]
    fn filters_non_http_streams_and_prioritizes_ef4_ef5_before_backups_and_ef6() {
        let config = json!({
            "media": {"width": 1080, "height": 1920},
            "streams": [
                {
                    "codec_v2": "EF6",
                    "master_url": "https://live-source-play.xhscdn.com/live/1_vvc.flv?t=1",
                    "max_bitrate": 8000000,
                    "quality_type_name": "1080P VVC"
                },
                {
                    "codec_v2": "EF5",
                    "master_url": "http://live-source-play.xhscdn.com/live/1_hevc.flv?foo=bar",
                    "backup_urls": ["http://live-source-play-bak-tx.xhscdn.com/live/1_hevc.flv"],
                    "max_bitrate": 6000000,
                    "quality_type_name": "1080P 高帧率"
                },
                {
                    "codec_v2": "EF4",
                    "master_url": "webrtc://live-rtc.xhscdn.com/live/1",
                    "quality_type_name": "RTC"
                },
                {
                    "codec_v2": "EF4",
                    "master_url": "http://live-play-reg-tx-ovs.rednotecdn.com/live/1.flv",
                    "max_bitrate": 3500000,
                    "quality_type_name": "原画"
                }
            ]
        });
        // Accept pull_config as both a JSON object and an encoded JSON string.
        for pull_config in [config.clone(), Value::String(config.to_string())] {
            let mut response = live_response();
            response["data"]["room_info"]["pull_config"] = pull_config;
            let (media, _, _) = extractor(None)
                .parse_room_info_with_hint(&response.to_string(), "requested123", None)
                .unwrap();
            let urls: Vec<&str> = media.streams.iter().map(|s| s.url.as_str()).collect();
            assert_eq!(
                urls,
                vec![
                    "http://live-source-play.xhscdn.com/live/1_hevc.flv?foo=bar",
                    "http://live-play-reg-tx-ovs.rednotecdn.com/live/1.flv",
                    "http://live-source-play-bak-tx.xhscdn.com/live/1_hevc.flv",
                    "https://live-source-play.xhscdn.com/live/1_vvc.flv?t=1",
                ]
            );
            assert_eq!(media.streams[0].codec, "hevc");
            assert_eq!(media.streams[0].bitrate, 6_000_000);
            assert_eq!(media.streams[0].quality, "1080P 高帧率 (H265)");
            assert_eq!(
                media.streams[0].quality, media.streams[2].quality,
                "main and backup streams must share the same quality label"
            );
            assert_eq!(
                media.streams[0]
                    .extras
                    .as_ref()
                    .and_then(|e| e.get("line"))
                    .and_then(|v| v.as_str()),
                Some("main")
            );
            assert_eq!(
                media.streams[2]
                    .extras
                    .as_ref()
                    .and_then(|e| e.get("line"))
                    .and_then(|v| v.as_str()),
                Some("backup")
            );
            assert_eq!(media.streams[1].codec, "avc");
            assert_eq!(media.streams[3].codec, "vvc");
            assert_eq!(media.streams[0].priority, 0);
            assert_eq!(media.streams[3].priority, 3);
        }
    }

    #[test]
    fn api_error_codes_map_room_not_found_and_region_locked() {
        let (media, _, _) = extractor(None)
            .parse_room_info_with_hint(
                r#"{"success":false,"code":-20011,"msg":"未找到直播间"}"#,
                "requested123",
                None,
            )
            .unwrap();
        assert!(!media.is_live);
        assert!(media.streams.is_empty());

        let region = extractor(None)
            .parse_room_info_with_hint(
                r#"{"success":false,"code":-99990003,"msg":"region restricted"}"#,
                "requested123",
                None,
            )
            .unwrap_err();
        assert!(matches!(region, ExtractorError::RegionLockedContent));

        for response in [
            r#"{"success":false,"code":-1,"msg":"request rejected"}"#,
            r#"{"success":true}"#,
            r#"{"success":true,"data":{}}"#,
            "<html>verification required</html>",
        ] {
            assert!(
                extractor(None)
                    .parse_room_info_with_hint(response, "requested123", None)
                    .is_err()
            );
        }
    }

    #[tokio::test]
    async fn ended_room_recovers_host_id_via_web_guest_once_and_skips_when_fresh_metadata_exists() {
        const ENDED_H5: &str = r#"{"success":true,"code":0,"data":{"room_info":{"room_title":"ended","status":3},"host_info":{"nick_name":"artist"}}}"#;
        const ACTIVATE_OK: &str = r#"{"success":true,"code":0,"data":{"session":"030037guest1"}}"#;
        const ACTIVATE_REFRESHED: &str =
            r#"{"success":true,"code":0,"data":{"session":"030037guest2"}}"#;
        const WEB_EXPIRED: &str = r#"{"success":false,"code":-100,"msg":"登录已过期"}"#;
        const WEB_OK: &str = r#"{"success":true,"code":0,"data":{"room_info":{"status":3},"host_info":{"user_id":"5c0a7ed2000000000701d3bd","nick_name":"artist"}}}"#;

        let (base, received) = serve_in_order(vec![
            Reply::json("200 OK", ENDED_H5),
            Reply::json("200 OK", ACTIVATE_OK),
            Reply::json("200 OK", WEB_EXPIRED),
            Reply::json("200 OK", ACTIVATE_REFRESHED),
            Reply::json("200 OK", WEB_OK),
            // Second poll with fresh input metadata must NOT touch web room info.
            Reply::json("200 OK", ENDED_H5),
        ])
        .await;

        let mut redbook = extractor_for_url(
            "https://www.xiaohongshu.com/livestream/570574639368374994",
            Some("user_cookie=secret-do-not-leak"),
        );
        redbook.room_info_url = Cow::Owned(format!(
            "{base}api/sns/red/live/h5/v1/room/current_room_info"
        ));
        redbook.web_room_info_url = Cow::Owned(format!(
            "{base}api/sns/red/live/web/v1/room/current_room_info"
        ));
        redbook.web_activate_url = Cow::Owned(format!("{base}api/sns/web/v1/login/activate"));

        let media = redbook.extract().await.unwrap();
        assert!(!media.is_live);
        let persisted = media.platform_metadata.expect("recovered host_id metadata");
        assert_eq!(
            metadata_user_id(&redbook.extractor.url, &persisted).as_deref(),
            Some(UID)
        );
        // Ensure web guest requests never leaked user cookies or iOS UA.
        {
            let reqs = received.lock().unwrap();
            assert_eq!(reqs.len(), 5);
            for web_req in &reqs[1..5] {
                assert!(!web_req.contains("secret-do-not-leak"), "{web_req}");
                assert!(
                    web_req.contains(&format!("user-agent: {DEFAULT_UA}\r\n")),
                    "{web_req}"
                );
            }
        }

        // Provide fresh metadata back: skips WebRoomInfo and does not echo unverified metadata.
        redbook.set_platform_metadata(Some(persisted));
        let second = redbook.extract().await.unwrap();
        assert!(!second.is_live);
        assert!(second.platform_metadata.is_none());
        assert_eq!(received.lock().unwrap().len(), 6);
    }

    #[tokio::test]
    async fn short_link_resolves_via_no_redirect_location_without_user_cookies_or_web_fallback() {
        const LOCATION: &str = "https://www.xiaohongshu.com/livestream/570574639368374994?host_id=5c0a7ed2000000000701d3bd&appuid=aaaaaaaaaaaaaaaaaaaaaaaa";
        const ENDED_H5: &str = r#"{"success":true,"code":0,"data":{"room_info":{"room_title":"ended","status":3},"host_info":{"nick_name":"artist"}}}"#;
        // Include a third sentinel reply so any accidental Web guest activation is recorded.
        let (base, received) = serve_in_order(vec![
            Reply::raw("302 Found", "text/plain", "").header("location", LOCATION),
            Reply::json("200 OK", ENDED_H5),
            Reply::json("500 Internal Server Error", r#"{"error":"unexpected"}"#),
        ])
        .await;

        let mut redbook = extractor_for_url(&format!("{base}m/AbCd123"), Some("a1=user-secret"));
        redbook.short_link_client_override = Some(
            create_client_builder(None)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
        );
        redbook.room_info_url = Cow::Owned(format!(
            "{base}api/sns/red/live/h5/v1/room/current_room_info"
        ));
        redbook.web_activate_url = Cow::Owned(format!("{base}api/sns/web/v1/login/activate"));

        let media = redbook.extract().await.unwrap();
        assert!(!media.is_live);
        // Short-link request must not carry user cookies, H5 request targets resolved room_id,
        // and observing host_id in Location skips Web guest activation.
        let reqs = received.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(!reqs[0].contains("user-secret"), "{}", reqs[0]);
        assert!(
            reqs[1].contains("room_id=570574639368374994"),
            "{}",
            reqs[1]
        );
    }

    #[tokio::test]
    async fn h5_http_461_and_588_map_to_rate_limited() {
        for status in ["461", "588"] {
            let (base, _) = serve_in_order(vec![Reply::json(status, r#"{"code":-1}"#)]).await;
            let mut redbook = extractor_for_url(
                "https://www.xiaohongshu.com/livestream/570574639368374994",
                None,
            );
            redbook.room_info_url = Cow::Owned(format!(
                "{base}api/sns/red/live/h5/v1/room/current_room_info"
            ));
            let err = redbook.extract().await.unwrap_err();
            assert!(
                matches!(
                    err,
                    ExtractorError::RateLimited {
                        code: Some(ref code),
                        retry_after: Some(_),
                    } if code == status
                ),
                "status={status} err={err:?}"
            );
        }
    }
}
