use std::{fmt::Display, sync::LazyLock};

use async_trait::async_trait;
use jiff::Timestamp;
use regex::Regex;
use reqwest::Client;
use rustc_hash::FxHashMap;
use tracing::debug;

use crate::{
    extractor::{
        error::ExtractorError,
        platform_extractor::{Extractor, PlatformExtractor},
        platforms::bilibili::{
            drm::{BILI_DRM_EXTRAS_KEY, BiliDrmStreamInfo, validate_drm_url},
            models::{
                DrmKeySystem, InfoByUser, PlayUrlInfo, RoomInfo, RoomInfoAnchorInfo,
                RoomInfoDetails, RoomPlayInfo,
            },
            wbi::{encode_wbi, get_wbi_keys},
        },
        utils::{capture_group_1_or_invalid_url, category_names, extras_get_u64},
    },
    media::{
        MediaInfo, StreamFormat, StreamInfo, UnrecordableInfo, UnrecordableReason,
        formats::MediaFormat,
    },
};

pub static URL_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"https?:\/\/(?:www\.)?(?:live\.)?bilibili\.com\/(\d+)").unwrap());

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
#[repr(u32)]
pub enum BilibiliQuality {
    // 最低画质
    Lowest = 0,
    // 流畅
    Low = 80,
    // 高清
    Medium = 150,
    // 超清
    Ultra = 250,
    // 蓝光
    Blue = 400,
    // 蓝光-杜比
    BlueDolby = 401,
    // 原画
    Original = 10000,
    // 4K
    FourK = 20000,
    // 杜比视界
    DolbyVision = 30000,
}

impl TryFrom<u32> for BilibiliQuality {
    type Error = ExtractorError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(BilibiliQuality::Lowest),
            80 => Ok(BilibiliQuality::Low),
            150 => Ok(BilibiliQuality::Medium),
            250 => Ok(BilibiliQuality::Ultra),
            400 => Ok(BilibiliQuality::Blue),
            401 => Ok(BilibiliQuality::BlueDolby),
            10000 => Ok(BilibiliQuality::Original),
            20000 => Ok(BilibiliQuality::FourK),
            30000 => Ok(BilibiliQuality::DolbyVision),
            _ => Err(ExtractorError::ValidationError(format!(
                "Invalid quality: {}",
                value
            ))),
        }
    }
}

impl Display for BilibiliQuality {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", *self as u32)
    }
}

pub struct Bilibili {
    pub extractor: Extractor,
    pub quality: BilibiliQuality,
    drm_recording: bool,
    #[cfg(test)]
    test_api: Option<TestApiOverride>,
}

#[cfg(test)]
#[derive(Clone)]
struct TestApiOverride {
    room_info_url: String,
    play_info_url: String,
    wbi_keys: super::wbi::WbiKeys,
}

impl Bilibili {
    fn api_error(code: i32, message: &str) -> ExtractorError {
        if let Some(error) = super::utils::rate_limit_error(i64::from(code)) {
            return error;
        }
        match code {
            -101 => ExtractorError::Authentication {
                code: code.to_string(),
            },
            _ => ExtractorError::ValidationError(format!(
                "Bilibili API returned code {code}: {message}"
            )),
        }
    }
    pub(in crate::extractor::platforms::bilibili) const BASE_URL: &str = "https://www.bilibili.com";

    const LIVE_REFERER: &str = "https://live.bilibili.com/";
    const LIVE_ORIGIN: &str = "https://live.bilibili.com";

    const ROOM_INFO_URL: &str =
        "https://api.live.bilibili.com/xlive/web-room/v1/index/getInfoByRoom";

    const ROOM_PLAY_INFO_URL: &str =
        "https://api.live.bilibili.com/xlive/web-room/v2/index/getRoomPlayInfo";

    const USER_ROOM_INFO_URL: &str =
        "https://api.live.bilibili.com/xlive/web-room/v1/index/getInfoByUser";

    const WBI_WEB_LOCATION: &str = "444.8";

    /// Bilibili special-room marker for DRM-protected broadcasts.
    const SPECIAL_TYPE_DRM: i32 = 203;

    /// Upper bound for treating `lock_till`/`hidden_till` as a scheduled end time;
    /// sentinel values representing permanent locks (e.g. far-future years) are omitted.
    const MAX_PLAUSIBLE_RESTRICTION_SECS: i64 = 10 * 365 * 86_400;

    fn extract_cdn_from_host(host: &str) -> &str {
        let host = host.split_once("//").map_or(host, |(_, rest)| rest);
        host.split_once('.').map_or("", |(cdn, _)| cdn)
    }

    fn concat_url(host: &str, base_url: &str, extra: &str) -> String {
        let mut url = String::with_capacity(host.len() + base_url.len() + extra.len());
        url.push_str(host);
        url.push_str(base_url);
        url.push_str(extra);
        url
    }

    /// The `expires` parameter (Unix seconds) that the CDN signs into stream
    /// URLs. Some of its servers answer new requests with 403 from then on,
    /// others go on serving the URL.
    fn url_expiry(url: &str) -> Option<Timestamp> {
        let (_, query) = url.split_once('?')?;
        let expires = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("expires="))?;
        Timestamp::from_second(expires.parse().ok()?).ok()
    }

    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Self {
        let mut extractor = Extractor::new("Bilibili", url, client);

        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&super::cookie_utils::strip_refresh_token(&cookies));
        }
        extractor.set_referer_static(Self::BASE_URL);

        let quality = extras_get_u64(extras.as_ref(), "quality")
            .and_then(|num| BilibiliQuality::try_from(num as u32).ok())
            .unwrap_or(BilibiliQuality::DolbyVision);

        Self {
            extractor,
            quality,
            drm_recording: false,
            #[cfg(test)]
            test_api: None,
        }
    }

    /// Enable BiliDRM stream extraction for callers that can natively decrypt
    /// protected HLS fMP4 streams (such as Mesio with a BiliDRM key provider).
    pub fn with_drm_recording(mut self, enabled: bool) -> Self {
        self.drm_recording = enabled;
        self
    }

    pub fn extract_room_id(&self) -> Result<&str, ExtractorError> {
        capture_group_1_or_invalid_url(&URL_REGEX, &self.extractor.url)
    }

    async fn get_bilibili_api<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        params: Vec<(&str, String)>,
    ) -> Result<T, ExtractorError> {
        let keys = self.resolve_wbi_keys().await?;
        self.get_bilibili_api_with_keys(url, params, keys, false)
            .await
    }

    async fn get_bilibili_api_drm<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        params: Vec<(&str, String)>,
    ) -> Result<T, ExtractorError> {
        let keys = self.resolve_wbi_keys().await?;
        self.get_bilibili_api_with_keys(url, params, keys, true)
            .await
    }

    async fn resolve_wbi_keys(&self) -> Result<super::wbi::WbiKeys, ExtractorError> {
        #[cfg(test)]
        if let Some(ref test_api) = self.test_api {
            return Ok(test_api.wbi_keys.clone());
        }
        get_wbi_keys(&self.extractor.client).await
    }

    fn room_info_url(&self) -> &str {
        #[cfg(test)]
        if let Some(ref test_api) = self.test_api {
            return &test_api.room_info_url;
        }
        Self::ROOM_INFO_URL
    }

    fn play_info_url(&self) -> &str {
        #[cfg(test)]
        if let Some(ref test_api) = self.test_api {
            return &test_api.play_info_url;
        }
        Self::ROOM_PLAY_INFO_URL
    }

    async fn get_bilibili_api_with_keys<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        params: Vec<(&str, String)>,
        keys: super::wbi::WbiKeys,
        live_origin: bool,
    ) -> Result<T, ExtractorError> {
        let params = encode_wbi(params, keys)?;

        let api_url = format!("{url}?{params}");

        let mut request = self.extractor.get(&api_url);
        if live_origin {
            request = request
                .header(reqwest::header::REFERER, Self::LIVE_REFERER)
                .header(reqwest::header::ORIGIN, Self::LIVE_ORIGIN);
        }

        let response = super::utils::check_response(request.send().await?)?;

        let json = response.json::<T>().await?;

        Ok(json)
    }

    async fn fetch_room_info(
        &self,
        room_id: &str,
    ) -> Result<(RoomInfoDetails, RoomInfoAnchorInfo), ExtractorError> {
        let params = vec![
            ("room_id", room_id.to_string()),
            ("web_location", Self::WBI_WEB_LOCATION.to_string()),
        ];

        let json: RoomInfo = self.get_bilibili_api(self.room_info_url(), params).await?;

        if json.code != 0 {
            return Err(Self::api_error(json.code, &json.message));
        }

        let data = json
            .data
            .ok_or_else(|| ExtractorError::ValidationError("No room data found".to_string()))?;

        let room_info = data
            .room_info
            .ok_or_else(|| ExtractorError::ValidationError("No room info found".to_string()))?;

        let anchor_info = data
            .anchor_info
            .ok_or_else(|| ExtractorError::ValidationError("No anchor info found".to_string()))?;

        Ok((room_info, anchor_info))
    }

    fn build_play_info_params(
        room_id: u64,
        qn: u64,
        protocol: &str,
        format: &str,
        mode: PlayInfoMode,
    ) -> Vec<(&'static str, String)> {
        match mode {
            PlayInfoMode::Standard => vec![
                ("room_id", room_id.to_string()),
                ("qn", qn.to_string()),
                ("platform", "html5".to_string()),
                ("protocol", protocol.to_string()),
                ("format", format.to_string()),
                ("codec", "0,1".to_string()),
                ("dolby", "5".to_string()),
                ("web_location", Self::WBI_WEB_LOCATION.to_string()),
            ],
            PlayInfoMode::Drm => vec![
                ("room_id", room_id.to_string()),
                ("qn", qn.to_string()),
                ("platform", "web".to_string()),
                ("ptype", "8".to_string()),
                ("protocol", protocol.to_string()),
                ("format", format.to_string()),
                ("codec", "0,1,2".to_string()),
                ("dolby", "5".to_string()),
                ("panorama", "1".to_string()),
                ("hdr_type", "0".to_string()),
                ("eotf", "0,1,2".to_string()),
                ("req_reason", String::new()),
                ("supported_drms", "0,1,2,3".to_string()),
                ("web_location", Self::WBI_WEB_LOCATION.to_string()),
            ],
        }
    }

    async fn fetch_play_info(
        &self,
        room_id: u64,
        quality: BilibiliQuality,
        mode: PlayInfoMode,
    ) -> Result<PlayInfoOutcome, ExtractorError> {
        let params = Self::build_play_info_params(room_id, quality as u64, "0,1", "0,1,2", mode);

        let json: RoomPlayInfo = match mode {
            PlayInfoMode::Standard => self.get_bilibili_api(self.play_info_url(), params).await?,
            PlayInfoMode::Drm => {
                self.get_bilibili_api_drm(self.play_info_url(), params)
                    .await?
            }
        };

        if json.code != 0 {
            return Err(Self::api_error(json.code, &json.message));
        }

        // `code == 0` with no `data` means the room went offline between `fetch_room_info`
        // and here; surface it as plain offline rather than a decode error.
        let Some(data) = json.data else {
            return Ok(PlayInfoOutcome::default());
        };

        let allow_drm = matches!(mode, PlayInfoMode::Drm);
        let (streams, has_drm_codec, has_playable_drm_stream) = match data.playurl_info {
            Some(ref playurl_info) => Self::extract_streams(room_id, playurl_info, allow_drm),
            None => (Vec::new(), false, false),
        };

        Ok(PlayInfoOutcome {
            streams,
            is_live: data.live_status == 1,
            is_locked: data.is_locked,
            lock_till: data.lock_till,
            is_hidden: data.is_hidden,
            hidden_till: data.hidden_till,
            encrypted: data.encrypted,
            pwd_verified: data.pwd_verified,
            all_special_types: data.all_special_types,
            has_drm_codec,
            has_playable_drm_stream,
        })
    }

    fn extract_streams(
        room_id: u64,
        playurl_info: &PlayUrlInfo,
        allow_drm: bool,
    ) -> (Vec<StreamInfo>, bool, bool) {
        let mut quality_map = FxHashMap::default();
        quality_map.reserve(playurl_info.playurl.g_qn_desc.len());
        for q in &playurl_info.playurl.g_qn_desc {
            quality_map.insert(q.qn, q.desc.as_str());
        }

        let estimated_streams = playurl_info.playurl.stream.iter().fold(0usize, |acc, s| {
            s.format.iter().fold(acc, |acc, f| {
                f.codec
                    .iter()
                    .filter(|c| allow_drm || !c.drm)
                    .fold(acc, |acc, c| {
                        acc.saturating_add(c.url_info.len().saturating_mul(c.accept_qn.len()))
                    })
            })
        });
        let mut has_drm_codec = false;
        let mut has_playable_drm_stream = false;
        let mut streams = Vec::with_capacity(estimated_streams);
        for s in &playurl_info.playurl.stream {
            debug!("protocol_name: {:?}", s.protocol_name);
            let protocol_name = if s.protocol_name == "http_stream" {
                StreamFormat::Flv
            } else {
                StreamFormat::Hls
            };

            for f in &s.format {
                debug!("format_name: {:?}", f.format_name);
                let media_format = MediaFormat::from_extension(&f.format_name);
                for c in &f.codec {
                    let drm_info = if c.drm {
                        has_drm_codec = true;
                        if !allow_drm
                            || protocol_name != StreamFormat::Hls
                            || media_format != MediaFormat::Fmp4
                        {
                            continue;
                        }
                        let Some(info) = select_bili_drm_info(&c.drm_key_systems) else {
                            continue;
                        };
                        Some(info)
                    } else {
                        None
                    };
                    let drm_json = drm_info
                        .as_ref()
                        .and_then(|info| serde_json::to_value(info).ok());
                    let priority = if c.drm && c.codec_name != "avc" { 1 } else { 0 };

                    let current_qn = c.current_qn;
                    let accept_qn = c
                        .accept_qn
                        .iter()
                        .map(|&qn| {
                            let quality_desc = quality_map.get(&qn).copied().unwrap_or("Unknown");
                            let qn_u64 = qn.max(0) as u64;
                            let bitrate = if qn_u64 < 1000 { qn_u64 * 10 } else { qn_u64 };
                            (qn, quality_desc, bitrate)
                        })
                        .collect::<Vec<_>>();

                    for u in &c.url_info {
                        let cdn = Self::extract_cdn_from_host(&u.host);

                        for &(qn, quality_desc, bitrate) in &accept_qn {
                            let url = if qn == current_qn {
                                Self::concat_url(&u.host, &c.base_url, &u.extra)
                            } else {
                                String::new()
                            };
                            let expires_at = Self::url_expiry(&url);

                            let mut extras = serde_json::json!({
                                "qn": qn,
                                "rid": room_id,
                                "cdn": cdn,
                            });
                            if let Some(ref drm_val) = drm_json {
                                extras["drm"] = serde_json::Value::Bool(true);
                                extras[BILI_DRM_EXTRAS_KEY] = drm_val.clone();
                                has_playable_drm_stream = true;
                            }

                            streams.push(
                                StreamInfo::builder(url, protocol_name, media_format)
                                    .quality(quality_desc.to_string())
                                    .bitrate(bitrate)
                                    .priority(priority)
                                    .extras(extras)
                                    .codec(c.codec_name.to_string())
                                    .is_headers_needed(true)
                                    .expires_at(expires_at)
                                    .build(),
                            );
                        }
                    }
                }
            }
        }
        (streams, has_drm_codec, has_playable_drm_stream)
    }

    async fn fetch_is_forbidden(&self, room_id: u64) -> Result<bool, ExtractorError> {
        self.fetch_is_forbidden_from(Self::USER_ROOM_INFO_URL, room_id)
            .await
    }

    async fn fetch_is_forbidden_from(
        &self,
        url: &str,
        room_id: u64,
    ) -> Result<bool, ExtractorError> {
        let api_url = format!("{url}?room_id={room_id}");
        let response = match self.extractor.get(&api_url).send().await {
            Ok(resp) => resp,
            Err(error) => {
                debug!(room_id, %error, "failed to query Bilibili user room status");
                return Ok(false);
            }
        };
        let response = match super::utils::check_response(response) {
            Ok(resp) => resp,
            Err(
                error
                @ (ExtractorError::RateLimited { .. } | ExtractorError::Authentication { .. }),
            ) => return Err(error),
            Err(error) => {
                debug!(room_id, %error, "Bilibili user room status rejected");
                return Ok(false);
            }
        };
        let json = match response.json::<InfoByUser>().await {
            Ok(json) => json,
            Err(error) => {
                debug!(room_id, %error, "failed to parse Bilibili user room status");
                return Ok(false);
            }
        };
        if json.code != 0 {
            match Self::api_error(json.code, &json.message) {
                error @ (ExtractorError::RateLimited { .. }
                | ExtractorError::Authentication { .. }) => {
                    return Err(error);
                }
                _ => {
                    debug!(
                        room_id,
                        code = json.code,
                        message = %json.message,
                        "Bilibili user room status returned non-zero code"
                    );
                    return Ok(false);
                }
            }
        }
        Ok(json
            .data
            .and_then(|data| data.forbid_live)
            .is_some_and(|forbid| forbid.is_forbid))
    }

    pub async fn get_live_info(&self, room_id: &str) -> Result<MediaInfo, ExtractorError> {
        let (room_info, anchor_info) = self.fetch_room_info(room_id).await?;

        let RoomInfoDetails {
            room_id,
            title,
            cover,
            tags,
            area_name,
            parent_area_name,
            live_status,
            live_start_time,
            lock_status,
            lock_time,
            hidden_status,
            hidden_time,
            ..
        } = room_info;

        let now = Timestamp::now();
        let mut is_live = live_status == 1;
        let room_locked = lock_status != 0;
        let room_hidden = hidden_status != 0;
        let artist = anchor_info.base_info.uname;
        let category = category_names(
            [area_name.as_str(), parent_area_name.as_str()]
                .into_iter()
                .chain(tags.split(',')),
        );

        let (streams, unrecordable) = if room_locked || room_hidden {
            is_live = false;
            let unrecordable = classify_room(
                &RoomFacts {
                    is_locked: room_locked,
                    lock_till: lock_time,
                    is_hidden: room_hidden,
                    hidden_till: hidden_time,
                    ..RoomFacts::default()
                },
                now,
            );
            (Vec::new(), unrecordable)
        } else if is_live {
            let mut play_info = self
                .fetch_play_info(room_id, self.quality, PlayInfoMode::Standard)
                .await?;
            let initial_is_special_drm = play_info
                .all_special_types
                .contains(&Self::SPECIAL_TYPE_DRM);
            let initial_is_drm = initial_is_special_drm || play_info.has_drm_codec;
            // On SPECIAL_TYPE_DRM (203) rooms, Phase 1 may still return a clear
            // trial/preview clip; always run Phase 2 when DRM recording is
            // enabled with cookies so the real DRM broadcast is fetched.
            let needs_drm_query =
                initial_is_special_drm || (play_info.has_drm_codec && play_info.streams.is_empty());
            let room_blocked = play_info.is_locked
                || play_info.is_hidden
                || (play_info.encrypted && !play_info.pwd_verified);
            if play_info.is_live
                && !room_blocked
                && needs_drm_query
                && self.drm_recording
                && !self.extractor.cookies.is_empty()
            {
                let mut drm_info = self
                    .fetch_play_info(room_id, self.quality, PlayInfoMode::Drm)
                    .await?;
                if initial_is_special_drm
                    && !drm_info.all_special_types.contains(&Self::SPECIAL_TYPE_DRM)
                {
                    drm_info.all_special_types.push(Self::SPECIAL_TYPE_DRM);
                }
                if drm_info.all_special_types.contains(&Self::SPECIAL_TYPE_DRM)
                    && drm_info.has_playable_drm_stream
                {
                    // Drop clear preview streams on 203 rooms so stream
                    // selection cannot prefer a trial clip over the DRM stream.
                    drm_info.streams.retain(|s| {
                        s.extras
                            .as_ref()
                            .and_then(|e| e.get("drm"))
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false)
                    });
                }
                play_info = drm_info;
            }
            is_live = play_info.is_live;
            let mut facts = RoomFacts {
                is_live,
                is_locked: play_info.is_locked,
                lock_till: if play_info.lock_till > 0 {
                    play_info.lock_till
                } else {
                    lock_time
                },
                is_hidden: play_info.is_hidden,
                hidden_till: if play_info.hidden_till > 0 {
                    play_info.hidden_till
                } else {
                    hidden_time
                },
                encrypted: play_info.encrypted,
                pwd_verified: play_info.pwd_verified,
                all_special_types: &play_info.all_special_types,
                has_drm_codec: play_info.has_drm_codec || initial_is_drm,
                has_playable_stream: !play_info.streams.is_empty(),
                has_playable_drm_stream: play_info.has_playable_drm_stream,
                is_forbidden: false,
            };
            let mut unrecordable = classify_room(&facts, now);
            if matches!(
                unrecordable.as_ref().map(|info| info.reason),
                Some(UnrecordableReason::PermissionRestricted)
            ) && !self.extractor.cookies.is_empty()
                && self.fetch_is_forbidden(room_id).await?
            {
                facts.is_forbidden = true;
                unrecordable = classify_room(&facts, now);
            }
            let streams = if unrecordable.is_some() {
                Vec::new()
            } else {
                play_info.streams
            };
            (streams, unrecordable)
        } else {
            (Vec::new(), None)
        };

        let headers = Some(self.extractor.get_platform_headers_map());

        Ok(
            MediaInfo::builder(self.extractor.url.clone(), title, artist)
                .category_opt(category)
                .live_start_time_unix_seconds(live_start_time)
                .cover_url(cover)
                .artist_url(anchor_info.base_info.face)
                .is_live(is_live)
                .streams(streams)
                .headers_opt(headers)
                .unrecordable_opt(unrecordable)
                .build(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlayInfoMode {
    Standard,
    Drm,
}

#[derive(Default)]
struct PlayInfoOutcome {
    streams: Vec<StreamInfo>,
    is_live: bool,
    is_locked: bool,
    lock_till: i64,
    is_hidden: bool,
    hidden_till: i64,
    encrypted: bool,
    pwd_verified: bool,
    all_special_types: Vec<i32>,
    has_drm_codec: bool,
    has_playable_drm_stream: bool,
}

#[derive(Default)]
struct RoomFacts<'a> {
    is_live: bool,
    is_locked: bool,
    lock_till: i64,
    is_hidden: bool,
    hidden_till: i64,
    encrypted: bool,
    pwd_verified: bool,
    all_special_types: &'a [i32],
    has_drm_codec: bool,
    has_playable_stream: bool,
    has_playable_drm_stream: bool,
    is_forbidden: bool,
}

fn select_bili_drm_info(systems: &[DrmKeySystem]) -> Option<BiliDrmStreamInfo> {
    systems
        .iter()
        .filter_map(|sys| {
            let license_url = sys.license_url.as_deref()?.trim();
            let certificate_url = sys.certificate_url.as_deref()?.trim();
            if license_url.is_empty() || certificate_url.is_empty() {
                return None;
            }
            Some(BiliDrmStreamInfo {
                license_url: license_url.to_owned(),
                certificate_url: certificate_url.to_owned(),
                drm_uri: sys
                    .drm_uri
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned),
            })
        })
        .find(|info| {
            validate_drm_url(&info.license_url).is_ok()
                && validate_drm_url(&info.certificate_url).is_ok()
        })
}

fn plausible_future_timestamp(unix_secs: i64, now: Timestamp) -> Option<Timestamp> {
    if unix_secs <= 0 {
        return None;
    }
    let now_secs = now.as_second();
    if unix_secs <= now_secs
        || unix_secs.saturating_sub(now_secs) > Bilibili::MAX_PLAUSIBLE_RESTRICTION_SECS
    {
        return None;
    }
    Timestamp::from_second(unix_secs).ok()
}

fn classify_room(facts: &RoomFacts<'_>, now: Timestamp) -> Option<UnrecordableInfo> {
    if facts.is_locked {
        return Some(UnrecordableInfo::new(
            UnrecordableReason::Banned,
            plausible_future_timestamp(facts.lock_till, now),
        ));
    }
    if facts.is_hidden {
        return Some(UnrecordableInfo::new(
            UnrecordableReason::Hidden,
            plausible_future_timestamp(facts.hidden_till, now),
        ));
    }
    if !facts.is_live {
        return None;
    }
    if facts.encrypted && !facts.pwd_verified {
        return Some(UnrecordableInfo::new(
            UnrecordableReason::PasswordProtected,
            None,
        ));
    }
    if (facts
        .all_special_types
        .contains(&Bilibili::SPECIAL_TYPE_DRM)
        && !facts.has_playable_drm_stream)
        || (facts.has_drm_codec && !facts.has_playable_stream)
    {
        return Some(UnrecordableInfo::new(
            UnrecordableReason::DrmProtected,
            None,
        ));
    }
    if !facts.has_playable_stream {
        let reason = if facts.is_forbidden {
            UnrecordableReason::Forbidden
        } else {
            UnrecordableReason::PermissionRestricted
        };
        return Some(UnrecordableInfo::new(reason, None));
    }
    None
}

#[async_trait]
impl PlatformExtractor for Bilibili {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        let room_id = self.extract_room_id()?;
        self.get_live_info(room_id).await
    }

    async fn get_url(&self, stream_info: &mut StreamInfo) -> Result<(), ExtractorError> {
        // Nothing to resolve when the URL is already populated; check before reading extras so a
        // ready stream with missing/malformed extras is not rejected.
        if !stream_info.url.is_empty() {
            return Ok(());
        }

        let extras = stream_info.extras.as_ref().ok_or_else(|| {
            ExtractorError::ValidationError("Stream extras not found".to_string())
        })?;

        let qn = extras["qn"]
            .as_u64()
            .ok_or_else(|| ExtractorError::ValidationError("QN not found in extras".to_string()))?;

        let rid = extras["rid"].as_u64().ok_or_else(|| {
            ExtractorError::ValidationError("Room ID not found in extras".to_string())
        })?;

        let cdn = extras
            .get("cdn")
            .and_then(|c| c.as_str())
            .map(ToOwned::to_owned);
        let is_drm = extras
            .get("drm")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);

        // 协议格式，0: http_stream(flv), 1: http_hls
        let protocol = match stream_info.stream_format {
            StreamFormat::Flv => "0",
            StreamFormat::Hls => "1",
            _ => "0,1",
        };

        // 编码格式，0: flv, 1: ts, 2: fmp4
        let format = match stream_info.media_format {
            MediaFormat::Flv => "0",
            MediaFormat::Ts => "1",
            MediaFormat::Fmp4 => "2",
            _ => "0,1,2",
        };

        let mode = if is_drm {
            PlayInfoMode::Drm
        } else {
            PlayInfoMode::Standard
        };
        let params = Self::build_play_info_params(rid, qn, protocol, format, mode);

        let json: RoomPlayInfo = match mode {
            PlayInfoMode::Standard => self.get_bilibili_api(self.play_info_url(), params).await?,
            PlayInfoMode::Drm => {
                self.get_bilibili_api_drm(self.play_info_url(), params)
                    .await?
            }
        };

        if json.code != 0 {
            return Err(Self::api_error(json.code, &json.message));
        }

        let playurl_info = json
            .data
            .and_then(|data| data.playurl_info)
            .ok_or(ExtractorError::NoStreamsFound)?;
        let expected_protocol = match stream_info.stream_format {
            StreamFormat::Flv => Some("http_stream"),
            StreamFormat::Hls => Some("http_hls"),
            _ => None,
        };
        let stream = match expected_protocol {
            Some(proto) => playurl_info
                .playurl
                .stream
                .iter()
                .find(|s| s.protocol_name == proto),
            None => playurl_info.playurl.stream.first(),
        }
        .ok_or_else(|| ExtractorError::ValidationError("No matching stream found".to_string()))?;

        let format = stream
            .format
            .iter()
            .find(|f| MediaFormat::from_extension(&f.format_name) == stream_info.media_format)
            .or_else(|| {
                if matches!(
                    stream_info.media_format,
                    MediaFormat::Flv | MediaFormat::Ts | MediaFormat::Fmp4
                ) {
                    None
                } else {
                    stream.format.first()
                }
            })
            .ok_or_else(|| {
                ExtractorError::ValidationError("No matching format found".to_string())
            })?;

        let codec = format
            .codec
            .iter()
            .find(|c| c.drm == is_drm && c.codec_name == stream_info.codec)
            .ok_or_else(|| {
                ExtractorError::ValidationError("No matching codec found".to_string())
            })?;

        let current_qn: u64 = codec
            .current_qn
            .try_into()
            .map_err(|_| ExtractorError::ValidationError("Invalid current_qn".to_string()))?;
        if current_qn != qn {
            return Err(ExtractorError::ValidationError(
                "Failed to get the stream for the requested quality.".to_string(),
            ));
        }

        let refreshed_drm = if is_drm {
            let info = select_bili_drm_info(&codec.drm_key_systems).ok_or_else(|| {
                ExtractorError::ValidationError(
                    "No valid DRM key system found for resolved codec".to_string(),
                )
            })?;
            Some(serde_json::to_value(&info).map_err(|err| {
                ExtractorError::ValidationError(format!("Failed to serialize DRM metadata: {err}"))
            })?)
        } else {
            None
        };

        let mut valid_mirrors: Vec<(&str, String)> = Vec::with_capacity(codec.url_info.len());
        for url_info in &codec.url_info {
            let url = Self::concat_url(&url_info.host, &codec.base_url, &url_info.extra);
            if reqwest::Url::parse(&url).is_ok() {
                valid_mirrors.push((Self::extract_cdn_from_host(&url_info.host), url));
            }
        }

        let resolved_url = if let Some(cdn) = cdn.as_deref() {
            valid_mirrors
                .iter()
                .find(|(mirror_cdn, _)| *mirror_cdn == cdn)
                .map(|(_, url)| url.clone())
                .ok_or_else(|| {
                    ExtractorError::ValidationError(format!("Requested CDN '{cdn}' not found."))
                })?
        } else {
            // If no CDN is specified, pick the first valid URL.
            valid_mirrors
                .first()
                .map(|(_, url)| url.clone())
                .ok_or_else(|| {
                    ExtractorError::ValidationError("No valid stream URL found".to_string())
                })?
        };

        let mut fallback_urls = Vec::new();
        for (_, mirror_url) in valid_mirrors {
            if mirror_url != resolved_url && !fallback_urls.contains(&mirror_url) {
                fallback_urls.push(mirror_url);
            }
        }

        if let Some(drm_val) = refreshed_drm
            && let Some(extras) = stream_info.extras.as_mut()
        {
            extras[BILI_DRM_EXTRAS_KEY] = drm_val;
        }
        stream_info.expires_at = Self::url_expiry(&resolved_url);
        stream_info.url = resolved_url;
        stream_info.fallback_urls = fallback_urls;
        stream_info.needs_resolution = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tracing::Level;

    use crate::extractor::{
        default::default_client,
        platform_extractor::PlatformExtractor,
        platforms::bilibili::{Bilibili, drm::BiliDrmStreamInfo},
    };

    #[test]
    fn api_error_maps_auth_and_risk_control_codes() {
        use crate::extractor::error::ExtractorError;

        assert!(
            matches!(super::Bilibili::api_error(-101, "账号未登录"), ExtractorError::Authentication { code } if code == "-101")
        );
        for expected in [-412, -352] {
            assert!(
                matches!(
                    super::Bilibili::api_error(expected, ""),
                    ExtractorError::RateLimited {
                        code: Some(code),
                        retry_after: None,
                    } if code == expected.to_string()
                ),
                "code={expected}"
            );
        }
        assert!(matches!(
            super::Bilibili::api_error(19002000, "获取初始化数据失败"),
            ExtractorError::ValidationError(message)
                if message == "Bilibili API returned code 19002000: 获取初始化数据失败"
        ));
    }

    #[tokio::test]
    async fn http_412_surfaces_rate_limited_with_retry_after() {
        use std::time::Duration;

        use crate::extractor::error::ExtractorError;
        use crate::extractor::platforms::bilibili::wbi::WbiKeys;
        use crate::extractor::test_support::{Reply, serve_in_order};

        let (url, _) = serve_in_order(vec![
            Reply::json("412 Precondition Failed", "{}").header("retry-after", "120"),
        ])
        .await;
        let bilibili = Bilibili::new(
            "https://live.bilibili.com/6".to_string(),
            default_client(),
            None,
            None,
        );
        let keys = WbiKeys::new(
            "7cd084941338484aae1ad9425b84077c".to_string(),
            "4932caff0ff746eab6f01bf08b70ac45".to_string(),
        );
        let error = bilibili
            .get_bilibili_api_with_keys::<serde_json::Value>(
                &url,
                vec![("room_id", "6".to_string())],
                keys,
                false,
            )
            .await
            .unwrap_err();
        assert!(
            matches!(
                error,
                ExtractorError::RateLimited {
                    code: Some(ref code),
                    retry_after: Some(delay),
                } if code == "412" && delay == Duration::from_secs(120)
            ),
            "{error:?}"
        );
    }

    #[test]
    fn new_strips_refresh_token_from_extractor_cookies() {
        let bilibili = Bilibili::new(
            "https://live.bilibili.com/6".to_string(),
            default_client(),
            Some("SESSDATA=session_ok; refresh_token=do_not_send_long_lived; bili_jct=csrf".into()),
            None,
        );
        assert_eq!(
            bilibili
                .extractor
                .cookies
                .get("SESSDATA")
                .map(String::as_str),
            Some("session_ok")
        );
        assert!(!bilibili.extractor.cookies.contains_key("refresh_token"));
    }

    #[test]
    fn classify_room_respects_priority_and_timestamp_bounds() {
        use jiff::Timestamp;

        use super::{RoomFacts, classify_room};
        use crate::media::{UnrecordableInfo, UnrecordableReason};

        let now = Timestamp::from_second(1_700_000_000).unwrap();
        let in_one_hour = now.as_second() + 3600;
        let permanent_sentinel = now.as_second() + 50 * 365 * 86_400;
        let past = now.as_second() - 60;

        let base = RoomFacts {
            is_live: true,
            is_locked: false,
            lock_till: 0,
            is_hidden: false,
            hidden_till: 0,
            encrypted: false,
            pwd_verified: false,
            all_special_types: &[],
            has_drm_codec: false,
            has_playable_stream: true,
            has_playable_drm_stream: false,
            is_forbidden: false,
        };

        // Normal live stream with playable codecs is recordable.
        assert_eq!(classify_room(&base, now), None);

        // Verified password room with playable streams is recordable.
        assert_eq!(
            classify_room(
                &RoomFacts {
                    encrypted: true,
                    pwd_verified: true,
                    ..base
                },
                now,
            ),
            None
        );

        // Unverified password room is blocked before DRM/empty-stream checks.
        assert_eq!(
            classify_room(
                &RoomFacts {
                    encrypted: true,
                    pwd_verified: false,
                    all_special_types: &[203],
                    has_playable_stream: false,
                    ..base
                },
                now,
            ),
            Some(UnrecordableInfo::new(
                UnrecordableReason::PasswordProtected,
                None
            ))
        );

        // Locked room takes priority over hidden/DRM and keeps plausible future unlock time.
        assert_eq!(
            classify_room(
                &RoomFacts {
                    is_live: false,
                    is_locked: true,
                    lock_till: in_one_hour,
                    is_hidden: true,
                    all_special_types: &[203],
                    ..base
                },
                now,
            ),
            Some(UnrecordableInfo::new(
                UnrecordableReason::Banned,
                Some(Timestamp::from_second(in_one_hour).unwrap()),
            ))
        );

        // Permanent/past lock and hide timestamps drop `until`.
        assert_eq!(
            classify_room(
                &RoomFacts {
                    is_live: false,
                    is_locked: true,
                    lock_till: permanent_sentinel,
                    ..base
                },
                now,
            ),
            Some(UnrecordableInfo::new(UnrecordableReason::Banned, None))
        );
        assert_eq!(
            classify_room(
                &RoomFacts {
                    is_live: false,
                    is_hidden: true,
                    hidden_till: past,
                    ..base
                },
                now,
            ),
            Some(UnrecordableInfo::new(UnrecordableReason::Hidden, None))
        );

        // Offline room without lock/hide is simply offline, not permission-restricted.
        assert_eq!(
            classify_room(
                &RoomFacts {
                    is_live: false,
                    has_playable_stream: false,
                    ..base
                },
                now,
            ),
            None
        );

        // DRM via special type 203 or DRM-only codecs.
        assert_eq!(
            classify_room(
                &RoomFacts {
                    all_special_types: &[203],
                    ..base
                },
                now,
            ),
            Some(UnrecordableInfo::new(
                UnrecordableReason::DrmProtected,
                None
            ))
        );
        assert_eq!(
            classify_room(
                &RoomFacts {
                    has_drm_codec: true,
                    has_playable_stream: false,
                    ..base
                },
                now,
            ),
            Some(UnrecordableInfo::new(
                UnrecordableReason::DrmProtected,
                None
            ))
        );

        // Special type 203 with a playable BiliDRM stream is recordable.
        assert_eq!(
            classify_room(
                &RoomFacts {
                    all_special_types: &[203],
                    has_drm_codec: true,
                    has_playable_stream: true,
                    has_playable_drm_stream: true,
                    ..base
                },
                now,
            ),
            None
        );

        // Mixed DRM + playable non-DRM stream without special type 203 stays recordable.
        assert_eq!(
            classify_room(
                &RoomFacts {
                    has_drm_codec: true,
                    has_playable_stream: true,
                    ..base
                },
                now,
            ),
            None
        );

        // Live with no playable stream distinguishes forbidden vs permission-restricted.
        assert_eq!(
            classify_room(
                &RoomFacts {
                    has_playable_stream: false,
                    is_forbidden: true,
                    ..base
                },
                now,
            ),
            Some(UnrecordableInfo::new(UnrecordableReason::Forbidden, None))
        );
        assert_eq!(
            classify_room(
                &RoomFacts {
                    has_playable_stream: false,
                    is_forbidden: false,
                    ..base
                },
                now,
            ),
            Some(UnrecordableInfo::new(
                UnrecordableReason::PermissionRestricted,
                None,
            ))
        );
    }

    #[test]
    fn extract_streams_filters_drm_codecs_and_preserves_clear_codecs() {
        use crate::extractor::platforms::bilibili::models::PlayUrlInfo;

        let playurl_info: PlayUrlInfo = serde_json::from_str(
            r#"{
                "conf_json": "{}",
                "playurl": {
                    "cid": 100,
                    "g_qn_desc": [{"qn": 10000, "desc": "原画", "hdr_desc": "", "hdr_type": 0}],
                    "stream": [{
                        "protocol_name": "http_hls",
                        "format": [{
                            "format_name": "fmp4",
                            "codec": [
                                {
                                    "codec_name": "avc",
                                    "current_qn": 10000,
                                    "accept_qn": [10000],
                                    "base_url": "/drm.m3u8",
                                    "url_info": [{"host": "https://cdn-drm.example.com", "extra": "", "stream_ttl": 300}],
                                    "dolby_type": 0,
                                    "attr_name": "",
                                    "hdr_type": 0,
                                    "drm": true,
                                    "drm_key_systems": [
                                        {
                                            "name": 3,
                                            "license_url": "http://127.0.0.1/unsafe",
                                            "certificate_url": "http://127.0.0.1/unsafe.pem"
                                        },
                                        {
                                            "name": 1,
                                            "license_url": "https://api.live.bilibili.com/drm/license",
                                            "certificate_url": "https://api.live.bilibili.com/drm/cert.pem",
                                            "drm_uri": "bili://00112233445566778899aabbccddeeff"
                                        }
                                    ]
                                },
                                {
                                    "codec_name": "hevc",
                                    "current_qn": 10000,
                                    "accept_qn": [10000],
                                    "base_url": "/clear.m3u8",
                                    "url_info": [{"host": "https://cdn-clear.example.com", "extra": "?cdn=clear&expires=1800000000&len=0", "stream_ttl": 300}],
                                    "dolby_type": 0,
                                    "attr_name": "",
                                    "hdr_type": 0,
                                    "drm": false
                                }
                            ]
                        }]
                    }]
                }
            }"#,
        )
        .unwrap();

        let (clear_only, has_drm_codec, has_playable_drm) =
            Bilibili::extract_streams(100, &playurl_info, false);
        assert!(has_drm_codec);
        assert!(!has_playable_drm);
        assert_eq!(clear_only.len(), 1);
        assert_eq!(clear_only[0].codec, "hevc");
        assert_eq!(
            clear_only[0].url,
            "https://cdn-clear.example.com/clear.m3u8?cdn=clear&expires=1800000000&len=0"
        );
        assert_eq!(
            clear_only[0].expires_at.map(|at| at.as_second()),
            Some(1_800_000_000)
        );

        let (with_drm, has_drm_codec, has_playable_drm) =
            Bilibili::extract_streams(100, &playurl_info, true);
        assert!(has_drm_codec);
        assert!(has_playable_drm);
        assert_eq!(with_drm.len(), 2);
        let drm_stream = with_drm.iter().find(|s| s.codec == "avc").unwrap();
        assert_eq!(drm_stream.url, "https://cdn-drm.example.com/drm.m3u8");
        assert!(
            drm_stream.expires_at.is_none(),
            "a URL that states no expiry has none"
        );
        let parsed = BiliDrmStreamInfo::from_stream_extras(drm_stream.extras.as_ref()).unwrap();
        assert_eq!(
            parsed.license_url,
            "https://api.live.bilibili.com/drm/license"
        );
        assert_eq!(
            parsed.certificate_url,
            "https://api.live.bilibili.com/drm/cert.pem"
        );
        assert_eq!(
            parsed.drm_uri.as_deref(),
            Some("bili://00112233445566778899aabbccddeeff")
        );
    }

    #[tokio::test]
    async fn fetch_is_forbidden_reads_flags_propagates_auth_and_rate_limit_and_degrades_other_errors()
     {
        use crate::extractor::error::ExtractorError;
        use crate::extractor::test_support::serve_once;

        let bilibili = Bilibili::new(
            "https://live.bilibili.com/6".to_string(),
            default_client(),
            Some("SESSDATA=ok".into()),
            None,
        );

        let url_bool = serve_once(
            "200 OK",
            r#"{"code":0,"message":"0","data":{"forbid_live":{"is_forbid":true}}}"#,
        )
        .await;
        assert!(
            bilibili
                .fetch_is_forbidden_from(&url_bool, 6)
                .await
                .unwrap()
        );

        let url_int = serve_once(
            "200 OK",
            r#"{"code":0,"message":"0","data":{"forbid_live":{"is_forbid":1}}}"#,
        )
        .await;
        assert!(bilibili.fetch_is_forbidden_from(&url_int, 6).await.unwrap());

        let url_server_err = serve_once("500 Internal Server Error", "{}").await;
        assert!(
            !bilibili
                .fetch_is_forbidden_from(&url_server_err, 6)
                .await
                .unwrap()
        );

        let url_rate_limited = serve_once("412 Precondition Failed", "{}").await;
        assert!(matches!(
            bilibili.fetch_is_forbidden_from(&url_rate_limited, 6).await,
            Err(ExtractorError::RateLimited { .. })
        ));

        let url_auth = serve_once("200 OK", r#"{"code":-101,"message":"not logged in"}"#).await;
        assert!(matches!(
            bilibili.fetch_is_forbidden_from(&url_auth, 6).await,
            Err(ExtractorError::Authentication { .. })
        ));
    }

    #[tokio::test]
    async fn two_phase_drm_live_info_and_get_url_handle_203_preview_and_refresh() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        use crate::extractor::error::ExtractorError;
        use crate::extractor::platforms::bilibili::wbi::WbiKeys;
        use crate::media::UnrecordableReason;

        let saw_drm_origin = Arc::new(AtomicBool::new(false));
        let drop_drm_systems_on_qn_400 = Arc::new(AtomicBool::new(false));
        let unauthorized_mode = Arc::new(AtomicBool::new(false));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let saw_origin_srv = Arc::clone(&saw_drm_origin);
        let drop_sys_srv = Arc::clone(&drop_drm_systems_on_qn_400);
        let unauth_srv = Arc::clone(&unauthorized_mode);

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let saw_origin = Arc::clone(&saw_origin_srv);
                let drop_sys = Arc::clone(&drop_sys_srv);
                let unauth = Arc::clone(&unauth_srv);

                tokio::spawn(async move {
                    let mut req_buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    loop {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        req_buf.extend_from_slice(&tmp[..n]);
                        if req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let req = String::from_utf8_lossy(&req_buf);
                    let first_line = req.lines().next().unwrap_or("");
                    let target = first_line.split_whitespace().nth(1).unwrap_or("");
                    let (path, query) = target.split_once('?').unwrap_or((target, ""));

                    let body = if path == "/room-info" {
                        serde_json::json!({
                            "code": 0,
                            "message": "0",
                            "data": {
                                "room_info": {
                                    "uid": 42,
                                    "room_id": 100,
                                    "short_id": 0,
                                    "title": "Charge Room",
                                    "cover": "",
                                    "tags": "主机游戏,单机游戏,Fate/GO",
                                    "area_name": "主机游戏",
                                    "parent_area_name": "单机游戏",
                                    "background": "",
                                    "live_status": 1,
                                    "live_start_time": 1_700_000_000,
                                    "live_id": 99
                                },
                                "anchor_info": {
                                    "base_info": { "uname": "Host", "face": "" }
                                }
                            }
                        })
                    } else if path == "/play-info" {
                        let has_supported_drms = query.contains("supported_drms=0%2C1%2C2%2C3")
                            || query.contains("supported_drms=0,1,2,3");
                        let is_qn_400 = query.contains("qn=400");
                        if has_supported_drms
                            && req.lines().any(|l| {
                                l.eq_ignore_ascii_case("origin: https://live.bilibili.com")
                            })
                        {
                            saw_origin.store(true, Ordering::SeqCst);
                        }

                        // Clear trial FLV is present on both Phase 1 and Phase 2 for 203 rooms.
                        let clear_trial = serde_json::json!({
                            "protocol_name": "http_stream",
                            "format": [{
                                "format_name": "flv",
                                "codec": [{
                                    "codec_name": "avc",
                                    "current_qn": 10000,
                                    "accept_qn": [10000],
                                    "base_url": "/trial.flv",
                                    "url_info": [{"host": "https://cdn-trial.example.com", "extra": "", "stream_ttl": 300}],
                                    "dolby_type": 0,
                                    "attr_name": "",
                                    "hdr_type": 0,
                                    "drm": false
                                }]
                            }]
                        });

                        let mut streams = vec![clear_trial];
                        if has_supported_drms && !unauth.load(Ordering::SeqCst) {
                            let (qn, base_url, license_url) = if is_qn_400 {
                                (
                                    400,
                                    "/drm-400.m3u8",
                                    "https://api.live.bilibili.com/drm/license-v2",
                                )
                            } else {
                                (
                                    10000,
                                    "/drm-10000.m3u8",
                                    "https://api.live.bilibili.com/drm/license-v1",
                                )
                            };
                            let key_systems = if is_qn_400 && drop_sys.load(Ordering::SeqCst) {
                                serde_json::json!([])
                            } else {
                                serde_json::json!([{
                                    "name": 1,
                                    "license_url": license_url,
                                    "certificate_url": "https://api.live.bilibili.com/drm/cert.pem",
                                    "drm_uri": "bili://00112233445566778899aabbccddeeff"
                                }])
                            };
                            let url_info = if is_qn_400 {
                                serde_json::json!([
                                    {"host": "https://cdn-drm.example.com", "extra": "?expires=1800000000", "stream_ttl": 300},
                                    {"host": "https://cdn-drm-bak.example.com", "extra": "?mirror=2", "stream_ttl": 300}
                                ])
                            } else {
                                serde_json::json!([
                                    {"host": "https://cdn-drm.example.com", "extra": "", "stream_ttl": 300}
                                ])
                            };
                            streams.push(serde_json::json!({
                                "protocol_name": "http_hls",
                                "format": [{
                                    "format_name": "fmp4",
                                    "codec": [{
                                        "codec_name": "avc",
                                        "current_qn": qn,
                                        "accept_qn": [10000, 400],
                                        "base_url": base_url,
                                        "url_info": url_info,
                                        "dolby_type": 0,
                                        "attr_name": "",
                                        "hdr_type": 0,
                                        "drm": true,
                                        "drm_key_systems": key_systems
                                    }]
                                }]
                            }));
                        }

                        serde_json::json!({
                            "code": 0,
                            "message": "0",
                            "ttl": 1,
                            "data": {
                                "room_id": 100,
                                "live_status": 1,
                                "all_special_types": [203],
                                "playurl_info": {
                                    "conf_json": "{}",
                                    "playurl": {
                                        "cid": 100,
                                        "g_qn_desc": [
                                            {"qn": 10000, "desc": "原画", "hdr_desc": "", "hdr_type": 0},
                                            {"qn": 400, "desc": "蓝光", "hdr_desc": "", "hdr_type": 0}
                                        ],
                                        "stream": streams
                                    }
                                }
                            }
                        })
                    } else {
                        serde_json::json!({"code": -404, "message": "not found"})
                    };

                    let bytes = serde_json::to_vec(&body).unwrap();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.write_all(&bytes).await;
                });
            }
        });

        let test_api = super::TestApiOverride {
            room_info_url: format!("http://{addr}/room-info"),
            play_info_url: format!("http://{addr}/play-info"),
            wbi_keys: WbiKeys::new(
                "7cd084941338484aae1ad9425b84077c".to_owned(),
                "4932caff0ff746eab6f01bf08b70ac45".to_owned(),
            ),
        };
        let make_client = |drm_recording: bool, cookies: Option<String>| {
            let mut b = Bilibili::new(
                "https://live.bilibili.com/100".to_owned(),
                reqwest::Client::builder().no_proxy().build().unwrap(),
                cookies,
                None,
            )
            .with_drm_recording(drm_recording);
            b.test_api = Some(test_api.clone());
            b
        };

        // 1. Authorized DRM recording on a 203 room with clear preview clip in Phase 1:
        //    must trigger Phase 2, drop the clear preview clip, and retain only DRM streams.
        let authed = make_client(true, Some("SESSDATA=ok".to_owned()));
        let info = authed.get_live_info("100").await.unwrap();
        assert!(info.is_live);
        assert_eq!(
            info.category.as_deref(),
            Some(
                ["主机游戏", "单机游戏", "Fate/GO"]
                    .map(String::from)
                    .as_slice()
            ),
            "the area and its parent come first, and tags do not repeat them"
        );
        assert!(info.unrecordable.is_none());
        assert!(saw_drm_origin.load(Ordering::SeqCst));
        assert_eq!(info.streams.len(), 2, "10000 + 400 DRM variants only");
        assert!(
            info.streams
                .iter()
                .all(|s| BiliDrmStreamInfo::from_stream_extras(s.extras.as_ref()).is_some()),
            "clear trial stream must be filtered out on 203 rooms"
        );

        // 2. get_url resolves unresolved qn=400 DRM variant and refreshes bili_drm metadata.
        let mut qn400 = info
            .streams
            .iter()
            .find(|s| s.url.is_empty())
            .cloned()
            .expect("unresolved 400 DRM variant");
        authed.get_url(&mut qn400).await.unwrap();
        assert_eq!(
            qn400.url,
            "https://cdn-drm.example.com/drm-400.m3u8?expires=1800000000"
        );
        assert_eq!(
            qn400.expires_at.map(|at| at.as_second()),
            Some(1_800_000_000)
        );
        assert_eq!(
            qn400.fallback_urls,
            vec!["https://cdn-drm-bak.example.com/drm-400.m3u8?mirror=2"]
        );
        assert!(qn400.is_ready());
        assert_eq!(
            BiliDrmStreamInfo::from_stream_extras(qn400.extras.as_ref())
                .unwrap()
                .license_url,
            "https://api.live.bilibili.com/drm/license-v2"
        );

        // 3. get_url fails cleanly if DRM key systems are missing on the resolved codec.
        drop_drm_systems_on_qn_400.store(true, Ordering::SeqCst);
        let mut qn400_missing = info
            .streams
            .iter()
            .find(|s| s.url.is_empty())
            .cloned()
            .unwrap();
        assert!(matches!(
            authed.get_url(&mut qn400_missing).await,
            Err(ExtractorError::ValidationError(_))
        ));
        drop_drm_systems_on_qn_400.store(false, Ordering::SeqCst);

        // 4. drm_recording = false (e.g. /api/parse) keeps the 203 room DrmProtected.
        let parse_only = make_client(false, Some("SESSDATA=ok".to_owned()));
        let parsed = parse_only.get_live_info("100").await.unwrap();
        assert!(parsed.streams.is_empty());
        assert_eq!(
            parsed.unrecordable.as_ref().map(|u| u.reason),
            Some(UnrecordableReason::DrmProtected)
        );

        // 5. Unauthorized account (Phase 2 returns only trial clip, no DRM stream) stays DrmProtected.
        unauthorized_mode.store(true, Ordering::SeqCst);
        let unauthed_res = authed.get_live_info("100").await.unwrap();
        assert!(unauthed_res.streams.is_empty());
        assert_eq!(
            unauthed_res.unrecordable.as_ref().map(|u| u.reason),
            Some(UnrecordableReason::DrmProtected)
        );

        server.abort();
    }

    #[tokio::test]
    #[ignore]
    async fn test_extract() {
        tracing_subscriber::fmt()
            .with_max_level(Level::DEBUG)
            .init();
        let bilibili = Bilibili::new(
            "https://live.bilibili.com/6".to_string(),
            default_client(),
            None,
            None,
        );
        let media_info = bilibili.extract().await.unwrap();
        println!("{media_info:?}");
    }
}
