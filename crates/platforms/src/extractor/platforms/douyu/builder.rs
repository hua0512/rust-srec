use std::sync::{Arc, LazyLock};

use async_trait::async_trait;

use parking_lot::RwLock;
use regex::Regex;
use reqwest::Client;
use reqwest::StatusCode;
use rustc_hash::FxHashMap;
use tracing::debug;

use std::collections::HashMap;

use super::{
    app_device::AppDevice,
    passport::SESSION_COOKIE,
    stream_url::{
        SelectedStreamUrl, StreamUrlSource, apply_ws_expire_override, is_hs_cdn,
        maybe_build_huos_url, select_stream_url, validate_stream_url,
    },
};

use crate::{
    extractor::{
        error::ExtractorError,
        platform_configs::{DouyuApiMode, DouyuCodec},
        platform_extractor::{Extractor, PlatformExtractor},
        platforms::douyu::models::{
            CachedEncryptionKey, DouyuBetardResponse, DouyuEncryptionResponse, DouyuH5PlayData,
            DouyuH5PlayResponse, DouyuInteractiveGameResponse, DouyuRoomInfoResponse,
            FallbackSignResult,
        },
        utils::{extras_get_bool, extras_get_i64, extras_get_str, extras_get_u64},
    },
    media::{MediaFormat, MediaInfo, StreamFormat, StreamInfo},
};

pub static URL_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:https?://)?(?:www\.)?douyu\.com/(\d+)/?(?:[?#]|$)").unwrap());

const RID_REGEX_STR: &str = r#"roomID\s*:\s*(\d+)"#;
const ROOM_STATUS_REGEX_STR: &str = r#"\$ROOM\.show_status\s*=\s*(\d+)"#;
const VIDEO_LOOP_REGEX_STR: &str = r#"videoLoop":\s*(\d+)"#;
static RID_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(RID_REGEX_STR).unwrap());
static ROOM_STATUS_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(ROOM_STATUS_REGEX_STR).unwrap());
static VIDEO_LOOP_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(VIDEO_LOOP_REGEX_STR).unwrap());

/// Default device ID for Douyu requests
pub const DOUYU_DEFAULT_DID: &str = "10000000000000000000000000001501";

/// A web signing key belongs to the device and to the session that fetched it.
type EncryptionKeyId = (String, String);

/// Global cache for encryption key (used for fallback authentication)
static ENCRYPTION_KEY_CACHE: LazyLock<RwLock<FxHashMap<EncryptionKeyId, CachedEncryptionKey>>> =
    LazyLock::new(|| RwLock::new(FxHashMap::default()));

fn normalize_douyu_error_body(body: &str) -> String {
    body.trim()
        .trim_matches('"')
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn is_douyu_auth_failed(status: StatusCode, body: &str) -> bool {
    if status == StatusCode::FORBIDDEN {
        return true;
    }
    let normalized = normalize_douyu_error_body(body);
    normalized.contains("鉴权失败")
}

fn parse_server_date(date: Option<&reqwest::header::HeaderValue>) -> Option<u64> {
    let date = date?.to_str().ok()?;
    let ts = jiff::fmt::rfc2822::DateTimeParser::new()
        .parse_timestamp(date)
        .ok()?;
    u64::try_from(ts.as_second()).ok()
}

pub struct Douyu {
    pub extractor: Extractor,
    pub api_mode: DouyuApiMode,
    pub codec: DouyuCodec,
    configuration_error: Option<String>,
    pub(super) app_device: Result<AppDevice, String>,
    pub cdn: String,
    /// Rewrite `hs` / `hs-h5` streams to the Huoshan FLV proxy (`openflv-huos.douyucdn2.cn`)
    pub force_hs: bool,
    /// When true, rooms running interactive games will be treated as not live
    pub disable_interactive_game: bool,
    /// Quality rate selection (0 = original quality, higher = lower quality)
    pub rate: i64,
    /// Request audio-only streams.
    pub only_audio: bool,
    /// Number of retries for API requests (helps with overseas/intermittent failures)
    pub request_retries: u32,
}

impl Douyu {
    const WEB_ORIGIN: &str = "https://www.douyu.com";
    const BASE_URL: &str = "https://www.douyu.com/";
    /// Default number of retries for API requests
    const DEFAULT_RETRIES: u32 = 3;

    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Self {
        let mut configuration_error = None;
        let api_mode = Self::parse_option(extras.as_ref(), "api_mode", &mut configuration_error);
        let codec = Self::parse_option(extras.as_ref(), "codec", &mut configuration_error);

        let disable_interactive_game =
            extras_get_bool(extras.as_ref(), "disable_interactive_game").unwrap_or(false);

        let parsed_rate = extras_get_i64(extras.as_ref(), "rate");
        let rate = parsed_rate.unwrap_or(0);
        if extras
            .as_ref()
            .and_then(|e| e.get("rate"))
            .is_some_and(|v| !v.is_null())
            && parsed_rate.is_none()
        {
            configuration_error = Some("Douyu rate must be a non-negative integer".into());
        }

        let only_audio = extras_get_bool(extras.as_ref(), "only_audio")
            .or_else(|| extras_get_bool(extras.as_ref(), "onlyAudio"))
            .unwrap_or(false);

        let force_hs = extras_get_bool(extras.as_ref(), "force_hs").unwrap_or(false);

        let cdn = extras_get_str(extras.as_ref(), "cdn")
            .filter(|cdn| !cdn.trim().is_empty())
            .unwrap_or(if api_mode == DouyuApiMode::Web || only_audio {
                "ws-h5"
            } else {
                "hw"
            })
            .trim()
            .to_owned();
        if rate < 0 {
            configuration_error = Some("Douyu rate must be non-negative".into());
        }

        // Clamp to at least 1 so the `for attempt in 0..self.request_retries` loop in
        // `get_betard_room_info` runs; 0 would make every betard fetch return the generic
        // "Failed to get betard room info" error and silently disable VIP detection.
        let request_retries = extras_get_u64(extras.as_ref(), "request_retries")
            .map(|v| (v as u32).max(1))
            .unwrap_or(Self::DEFAULT_RETRIES);

        let mut extractor = Extractor::new("Douyu", url, client);
        extractor.set_origin_and_referer_static(Self::BASE_URL);

        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&cookies);
        }

        let app_device =
            AppDevice::new(extras.as_ref(), &extractor.cookies).map_err(|e| e.to_string());

        Self {
            extractor,
            api_mode,
            codec,
            configuration_error,
            app_device,
            cdn,
            force_hs,
            disable_interactive_game,
            rate,
            only_audio,
            request_retries,
        }
    }

    fn parse_option<T: serde::de::DeserializeOwned + Default>(
        extras: Option<&serde_json::Value>,
        key: &str,
        error: &mut Option<String>,
    ) -> T {
        match extras
            .and_then(|extras| extras.get(key))
            .filter(|v| !v.is_null())
        {
            Some(value) => match serde_json::from_value(value.clone()) {
                Ok(value) => value,
                Err(_) => {
                    *error = Some(format!("Invalid Douyu {key}"));
                    T::default()
                }
            },
            None => T::default(),
        }
    }

    fn validate_configuration(&self) -> Result<(), ExtractorError> {
        if let Some(error) = &self.configuration_error {
            return Err(ExtractorError::ValidationError(error.clone()));
        }
        if self.uses_app() {
            self.app_device
                .as_ref()
                .map_err(|error| ExtractorError::ValidationError(error.clone()))?;
        }
        Ok(())
    }

    /// Whether the account's cookies carry a main-site session. Play requests
    /// carry the account only then, so anonymous extraction sends exactly what
    /// it would without an account.
    pub(super) fn signed_in(&self) -> bool {
        self.session().is_some()
    }

    fn session(&self) -> Option<&str> {
        self.extractor
            .cookies
            .get(SESSION_COOKIE)
            .map(String::as_str)
            .filter(|session| !session.is_empty())
    }

    /// The device a signed-in account's web play requests sign with: its
    /// `dy_did`, as Douyu's own web player does. Anonymous requests keep the
    /// default device.
    fn web_did(&self) -> Option<&str> {
        self.signed_in()
            .then(|| self.extractor.cookies.get("dy_did"))
            .flatten()
            .map(String::as_str)
            .filter(|did| super::app_device::is_valid_did(did))
    }

    /// Adds a signed-in account's cookies to a www.douyu.com request, as the
    /// browser sends them. Anonymous requests are left unchanged.
    fn with_web_session(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.web_session_cookie() {
            Some(cookie) => request.header(reqwest::header::COOKIE, cookie),
            None => request,
        }
    }

    fn web_session_cookie(&self) -> Option<reqwest::header::HeaderValue> {
        if !self.signed_in() {
            return None;
        }
        let mut cookies: Vec<_> = self.extractor.cookies.iter().collect();
        cookies.sort();
        let cookie = cookies
            .into_iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ");
        let mut value = reqwest::header::HeaderValue::from_str(&cookie).ok()?;
        value.set_sensitive(true);
        Some(value)
    }

    fn h5_play_request_at(
        &self,
        origin: &str,
        rid: u64,
        user_agent: &str,
        form_data: &HashMap<&str, String>,
    ) -> reqwest::RequestBuilder {
        let request = self
            .extractor
            .client
            .post(format!("{origin}/lapi/live/getH5PlayV1/{rid}"))
            .header(reqwest::header::USER_AGENT, user_agent)
            .header(reqwest::header::REFERER, Self::BASE_URL)
            .form(form_data);
        self.with_web_session(request)
    }

    /// The signing key request. A signed-in play request authenticates only
    /// with a key fetched by the same session; an anonymous key gets 403
    /// "鉴权失败".
    fn encryption_key_request_at(
        &self,
        origin: &str,
        did: &str,
        user_agent: &str,
    ) -> reqwest::RequestBuilder {
        let request = self
            .extractor
            .client
            .get(format!(
                "{origin}/wgapi/livenc/liveweb/websec/getEncryption"
            ))
            .query(&[("did", did)])
            .header(reqwest::header::USER_AGENT, user_agent)
            .header(reqwest::header::REFERER, Self::BASE_URL);
        self.with_web_session(request)
    }

    pub(super) fn uses_app(&self) -> bool {
        // The Android endpoint has no verified audio-only contract. Preserve
        // existing audio-only recordings through the web endpoint's `fa` option.
        self.api_mode == DouyuApiMode::App && !self.only_audio
    }

    pub(super) fn should_build_huos_url(&self, requested_cdn: &str) -> bool {
        self.force_hs && is_hs_cdn(requested_cdn)
    }

    /// Minimal Cookie header for `*.douyucdn.cn` endpoints (`appGetPlayer` and
    /// `p2p/get_txsecret`): the signing `acf_did`, plus `acf_uid` and `acf_auth`
    /// (and `dy_did` when matching `did`) for a signed-in account. Unrelated
    /// `www.douyu.com` cookies and `LTP0` stay off `douyucdn.cn`.
    pub(super) fn douyucdn_cookie(
        &self,
        did: &str,
    ) -> Result<reqwest::header::HeaderValue, ExtractorError> {
        let mut cookie = format!("acf_did={did}");
        if self.signed_in() {
            let cookies = &self.extractor.cookies;
            if cookies.get("dy_did").map(String::as_str) == Some(did) {
                cookie.push_str(&format!("; dy_did={did}"));
            }
            for name in ["acf_uid", "acf_auth"] {
                if let Some(value) = cookies.get(name).filter(|value| !value.is_empty()) {
                    cookie.push_str(&format!("; {name}={value}"));
                }
            }
        }
        let mut value = reqwest::header::HeaderValue::from_str(&cookie)
            .map_err(|_| ExtractorError::ValidationError("Invalid Douyu account cookie".into()))?;
        if self.signed_in() {
            value.set_sensitive(true);
        }
        Ok(value)
    }

    pub(crate) fn extract_rid(&self, response: &str) -> Result<u64, ExtractorError> {
        let Some(captures) = RID_REGEX.captures(response) else {
            return Err(ExtractorError::ValidationError(
                "Failed to extract rid".to_string(),
            ));
        };

        let rid = captures
            .get(1)
            .and_then(|m| m.as_str().parse::<u64>().ok())
            .ok_or_else(|| ExtractorError::ValidationError("Failed to extract rid".to_string()))?;

        Ok(rid)
    }

    pub(crate) fn extract_room_status(&self, response: &str) -> Result<u64, ExtractorError> {
        let Some(captures) = ROOM_STATUS_REGEX.captures(response) else {
            return Err(ExtractorError::ValidationError(
                "Failed to extract room status".to_string(),
            ));
        };

        captures
            .get(1)
            .and_then(|m| m.as_str().parse::<u64>().ok())
            .ok_or_else(|| {
                ExtractorError::ValidationError("Failed to extract room status".to_string())
            })
    }

    pub(crate) fn extract_video_loop(&self, response: &str) -> Result<u32, ExtractorError> {
        let Some(captures) = VIDEO_LOOP_REGEX.captures(response) else {
            return Err(ExtractorError::ValidationError(
                "Failed to extract video loop".to_string(),
            ));
        };

        captures
            .get(1)
            .and_then(|m| m.as_str().parse::<u32>().ok())
            .ok_or_else(|| {
                ExtractorError::ValidationError("Failed to extract video loop".to_string())
            })
    }

    pub(crate) async fn get_web_response(&self) -> Result<String, ExtractorError> {
        let response = self.extractor.get(&self.extractor.url).send().await?;
        if !response.status().is_success() {
            return Err(ExtractorError::ValidationError(format!(
                "Failed to get web response: {}",
                response.status()
            )));
        }
        let body = response.text().await?;
        if body.is_empty() {
            return Err(ExtractorError::ValidationError(
                "Empty web response".to_string(),
            ));
        }
        // debug!("Web response: {}", body);
        Ok(body)
    }

    pub(crate) async fn get_room_info(&self, rid: u64) -> Result<String, ExtractorError> {
        let url = format!("https://open.douyucdn.cn/api/RoomApi/room/{rid}");
        let response = self.extractor.get(&url).send().await?;
        let body = response.text().await.map_err(ExtractorError::from)?;
        Ok(body)
    }

    pub(crate) fn parse_room_info(
        &self,
        response: &str,
    ) -> Result<DouyuRoomInfoResponse, ExtractorError> {
        let room_info: DouyuRoomInfoResponse = serde_json::from_str(response)?;
        if room_info.error != 0 {
            return Err(ExtractorError::ValidationError(
                "Failed to parse room info".to_string(),
            ));
        }
        Ok(room_info)
    }

    /// Fetches room information from the betard API which provides VIP status
    /// This API returns more detailed room info including isVip field
    /// Includes retry logic for overseas/intermittent failures
    pub(crate) async fn get_betard_room_info(
        &self,
        rid: u64,
    ) -> Result<DouyuBetardResponse, ExtractorError> {
        let mut last_error = None;

        for attempt in 0..self.request_retries {
            match self.try_get_betard_room_info(rid).await {
                Ok(info) => return Ok(info),
                Err(e) => {
                    debug!(
                        "Betard API attempt {} failed for room {}: {}",
                        attempt + 1,
                        rid,
                        e.category()
                    );

                    // Don't retry if the error indicates the room is unavailable (not transient)
                    if let ExtractorError::ValidationError(msg) = &e
                        && (msg.contains("没有开放")
                            || msg.contains("不存在")
                            || msg.contains("已被关闭"))
                    {
                        return Err(e);
                    }

                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            ExtractorError::ValidationError("Failed to get betard room info".to_string())
        }))
    }

    /// Single attempt to fetch betard room info
    async fn try_get_betard_room_info(
        &self,
        rid: u64,
    ) -> Result<DouyuBetardResponse, ExtractorError> {
        let url = format!("https://www.douyu.com/betard/{rid}");
        let response = self.extractor.get(&url).send().await?;

        let body = response.text().await.map_err(ExtractorError::from)?;

        // Handle empty response body (room doesn't exist)
        if body.is_empty() {
            return Err(ExtractorError::ValidationError(
                "Betard API returned empty response (room may not exist)".to_string(),
            ));
        }

        // Handle HTML error response (room doesn't exist, is closed, or is a vanity alias)
        // The API returns HTML instead of JSON when the room is not available directly.
        if body.trim_start().starts_with('<') {
            // Try to extract error message from HTML
            let error_msg = if body.contains("该房间目前没有开放") {
                "房间目前没有开放"
            } else if body.contains("房间不存在") {
                "房间不存在"
            } else if body.contains("房间已被关闭") {
                "房间已被关闭"
            } else {
                "Betard API returned HTML instead of JSON"
            };
            return Err(ExtractorError::ValidationError(error_msg.to_string()));
        }

        // debug!("betard body : {}", body);
        // std::fs::write("betard.json", body.clone()).unwrap();
        let betard_info: DouyuBetardResponse = serde_json::from_str(&body).map_err(|e| {
            ExtractorError::ValidationError(format!(
                "Failed to parse betard response: {} - body: {}",
                e,
                &body[..body.floor_char_boundary(200)]
            ))
        })?;

        Ok(betard_info)
    }

    /// Checks if a room is running an interactive game
    /// Interactive games are special streaming modes that may not be suitable for recording
    pub(crate) async fn has_interactive_game(&self, rid: u64) -> Result<bool, ExtractorError> {
        let response = self
            .extractor
            .client
            .get(format!(
                "https://www.douyu.com/api/interactive/web/v2/list?rid={rid}"
            ))
            .header(reqwest::header::REFERER, Self::BASE_URL)
            .send()
            .await?;

        let body = response.text().await.map_err(ExtractorError::from)?;

        // Try to parse the response, but don't fail if it doesn't work
        match serde_json::from_str::<DouyuInteractiveGameResponse>(&body) {
            Ok(game_info) => {
                let has_game = game_info.has_interactive_game();
                if has_game {
                    debug!("Room {} has active interactive game", rid);
                }
                Ok(has_game)
            }
            Err(e) => {
                debug!(rid, category = ?e.classify(), "Failed to parse Douyu interactive game response");
                // If we can't parse, assume no interactive game
                Ok(false)
            }
        }
    }

    // ==================== Mobile API ====================

    /// Mobile domain for Douyu
    const MOBILE_DOMAIN: &str = "m.douyu.com";

    /// Generates a random mobile user agent string
    fn random_mobile_user_agent() -> String {
        use rand::RngExt;
        // Common mobile user agents
        let agents = [
            "Mozilla/5.0 (iPhone; CPU iPhone OS 16_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/16.0 Mobile/15E148 Safari/604.1",
            "Mozilla/5.0 (Linux; Android 13; SM-G991B) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/112.0.0.0 Mobile Safari/537.36",
            "Mozilla/5.0 (Linux; Android 12; Pixel 6) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/112.0.0.0 Mobile Safari/537.36",
        ];
        let mut rng = rand::rng();
        agents[rng.random_range(0..agents.len())].to_string()
    }

    pub(super) fn is_betard_html_unavailable(error: &ExtractorError) -> bool {
        matches!(
            error,
            ExtractorError::ValidationError(msg)
                if msg.contains("没有开放")
                    || msg.contains("不存在")
                    || msg.contains("已被关闭")
                    || msg.contains("Betard API returned HTML")
        )
    }

    fn url_room_path(url_path: &str) -> &str {
        url_path
            .split("douyu.com/")
            .nth(1)
            .and_then(|s| s.split('/').next())
            .and_then(|s| s.split('?').next())
            .and_then(|s| s.split('#').next())
            .unwrap_or("")
    }

    fn extract_mobile_rid(body: &str) -> Option<u64> {
        static REAL_RID_REGEX: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"roomInfo":\{"rid":(\d+)"#).unwrap());

        REAL_RID_REGEX
            .captures(body)?
            .get(1)?
            .as_str()
            .parse::<u64>()
            .ok()
            .filter(|&rid| rid > 0)
    }

    /// Resolves the authoritative numeric room ID via `m.douyu.com/{path}` without
    /// assuming numeric URL segments are already real room IDs (Douyu vanity IDs
    /// such as `6657` are numeric aliases for a different underlying `room_id`).
    pub(super) async fn resolve_mobile_room_id(
        &self,
        url_path: &str,
    ) -> Result<u64, ExtractorError> {
        let path = Self::url_room_path(url_path);
        if path.is_empty() {
            return Err(ExtractorError::ValidationError(
                "Missing Douyu room path".to_string(),
            ));
        }

        let response = self
            .extractor
            .client
            .get(format!("https://{}/{}", Self::MOBILE_DOMAIN, path))
            .header(
                reqwest::header::USER_AGENT,
                Self::random_mobile_user_agent(),
            )
            .send()
            .await?;
        let body = ExtractorError::check_response(response)?
            .text()
            .await
            .map_err(ExtractorError::from)?;

        Self::extract_mobile_rid(&body).ok_or_else(|| {
            ExtractorError::ValidationError(format!(
                "Could not resolve real room ID for path: {path}"
            ))
        })
    }

    /// Gets the room ID from a Douyu URL, resolving non-numeric vanity paths via the mobile domain.
    pub async fn get_real_room_id(&self, url_path: &str) -> Result<u64, ExtractorError> {
        let path = Self::url_room_path(url_path);

        // Numeric segments take the fast path; App extraction still resolves numeric
        // vanity aliases via `resolve_mobile_room_id` when `betard/{rid}` returns HTML.
        if let Ok(rid) = path.parse::<u64>()
            && rid > 0
        {
            return Ok(rid);
        }

        self.resolve_mobile_room_id(url_path).await
    }

    // ==================== Fallback Authentication ====================

    /// Generates a random desktop user agent string
    fn random_desktop_user_agent() -> String {
        use rand::RngExt;
        let agents = [
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:121.0) Gecko/20100101 Firefox/121.0",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
        ];
        let mut rng = rand::rng();
        agents[rng.random_range(0..agents.len())].to_string()
    }

    /// Fetches encryption key from Douyu API for fallback authentication.
    /// Calibrates the key's clock offset from the HTTP `Date` response header.
    async fn fetch_encryption_key_at(
        &self,
        origin: &str,
        did: &str,
    ) -> Result<CachedEncryptionKey, ExtractorError> {
        let user_agent = Self::random_desktop_user_agent();

        let response = self
            .encryption_key_request_at(origin, did, &user_agent)
            .send()
            .await?;

        let status = response.status();
        let server_time = parse_server_date(response.headers().get(reqwest::header::DATE));
        let body = response.text().await.map_err(ExtractorError::from)?;
        debug!(%status, response_bytes = body.len(), ?server_time, "Received Douyu encryption key response");

        let enc_response: DouyuEncryptionResponse = serde_json::from_str(&body).map_err(|e| {
            ExtractorError::ValidationError(format!(
                "Failed to parse encryption response: {} - body: {}",
                e,
                &body[..body.floor_char_boundary(500)]
            ))
        })?;

        if enc_response.error != 0 {
            return Err(ExtractorError::ValidationError(format!(
                "Encryption API error: code={}, msg={}",
                enc_response.error, enc_response.msg
            )));
        }

        let data = enc_response.data.ok_or_else(|| {
            ExtractorError::ValidationError("Encryption API returned no data".to_string())
        })?;

        debug!(is_special = data.is_special, "Fetched Douyu encryption key");

        Ok(CachedEncryptionKey::new_with_server_time(
            data,
            user_agent,
            server_time,
        ))
    }

    /// Gets a valid encryption key, fetching a new one if needed.
    /// Uses a global cache to avoid repeated API calls.
    async fn get_encryption_key_at(
        &self,
        origin: &str,
        did: &str,
    ) -> Result<CachedEncryptionKey, ExtractorError> {
        let id = self.encryption_key_id(did);
        {
            let cache = ENCRYPTION_KEY_CACHE.read();
            if let Some(cached) = cache.get(&id)
                && cached.is_valid()
            {
                return Ok(cached.clone());
            }
        }

        {
            let mut cache = ENCRYPTION_KEY_CACHE.write();
            cache.retain(|_, v| v.is_valid());
            if let Some(cached) = cache.get(&id) {
                return Ok(cached.clone());
            }
        }

        let new_key = self.fetch_encryption_key_at(origin, did).await?;

        {
            let mut cache = ENCRYPTION_KEY_CACHE.write();
            cache.retain(|_, v| v.is_valid());
            cache.insert(id, new_key.clone());
        }

        Ok(new_key)
    }

    fn invalidate_encryption_key(&self, did: &str) {
        ENCRYPTION_KEY_CACHE
            .write()
            .remove(&self.encryption_key_id(did));
    }

    fn update_encryption_key_clock_offset(&self, did: &str, server_time: u64) {
        let id = self.encryption_key_id(did);
        if let Some(cached) = ENCRYPTION_KEY_CACHE.write().get_mut(&id) {
            cached.update_clock_offset(server_time);
        }
    }

    /// The device and the session cookie, empty when anonymous, so neither
    /// anonymous extraction nor another account reuses a session's key.
    fn encryption_key_id(&self, did: &str) -> EncryptionKeyId {
        (
            did.to_owned(),
            self.session().unwrap_or_default().to_owned(),
        )
    }

    /// Generates authentication signature using fallback method (no JS engine required)
    /// Implements the DouyuUtils.sign algorithm.
    ///
    /// # Arguments
    /// * `rid` - Room ID
    /// * `did` - Device ID (defaults to DOUYU_DEFAULT_DID)
    /// * `ts` - Timestamp (defaults to server time estimated from HTTP `Date` headers)
    pub async fn fallback_sign(
        &self,
        rid: u64,
        did: Option<&str>,
        ts: Option<u64>,
    ) -> Result<FallbackSignResult, ExtractorError> {
        let did = did.unwrap_or(DOUYU_DEFAULT_DID);

        Ok(self
            .fallback_sign_with_key_at(Self::WEB_ORIGIN, rid, did, ts)
            .await?
            .0)
    }

    async fn fallback_sign_with_key_at(
        &self,
        origin: &str,
        rid: u64,
        did: &str,
        ts: Option<u64>,
    ) -> Result<(FallbackSignResult, CachedEncryptionKey), ExtractorError> {
        use md5::{Digest, Md5};

        // Fetch the key before defaulting `ts` so a cold cache calibrates from
        // `getEncryption`'s `Date` header before signing the first play request.
        let key_data = self.get_encryption_key_at(origin, did).await?;
        let ts = ts.unwrap_or_else(|| key_data.server_timestamp());
        let enc = &key_data.data;
        if enc.enc_time > 1024 {
            return Err(ExtractorError::ValidationError(format!(
                "Douyu encryption iteration count {} exceeds maximum 1024",
                enc.enc_time
            )));
        }

        // Generate secret through iterative MD5 hashing
        let mut secret = enc.rand_str.clone();
        for _ in 0..enc.enc_time {
            let mut hasher = Md5::new();
            hasher.update(format!("{}{}", secret, enc.key).as_bytes());
            secret = crate::digest_to_hex(&hasher.finalize());
        }

        // Generate salt (empty if is_special, otherwise rid+ts)
        let salt = if enc.is_special {
            String::new()
        } else {
            format!("{}{}", rid, ts)
        };

        // Generate final auth signature
        let mut hasher = Md5::new();
        hasher.update(format!("{}{}{}", secret, enc.key, salt).as_bytes());
        let auth = crate::digest_to_hex(&hasher.finalize());

        Ok((
            FallbackSignResult {
                auth,
                ts,
                enc_data: enc.enc_data.clone(),
            },
            key_data,
        ))
    }

    /// Gets play info using server-side authentication (V1 API)
    /// This method doesn't require a JS engine
    ///
    /// # Arguments
    /// * `rid` - Room ID
    /// * `cdn` - CDN to request
    /// * `rate` - Quality rate (0 = original)
    /// * `did` - Device ID (optional, defaults to DOUYU_DEFAULT_DID)
    pub async fn get_play_info_fallback(
        &self,
        rid: u64,
        cdn: &str,
        rate: i64,
        did: Option<&str>,
    ) -> Result<DouyuH5PlayData, ExtractorError> {
        let did = did.unwrap_or(DOUYU_DEFAULT_DID);
        self.get_play_info_fallback_at(Self::WEB_ORIGIN, rid, cdn, rate, did)
            .await
    }

    async fn get_play_info_fallback_at(
        &self,
        origin: &str,
        rid: u64,
        cdn: &str,
        rate: i64,
        did: &str,
    ) -> Result<DouyuH5PlayData, ExtractorError> {
        // Allow at most one clock-skew calibration retry and one encryption-key
        // refresh retry so sequential `-9` and auth failures both recover cleanly.
        let mut synced_clock = false;
        let mut refreshed_key = false;
        let mut retry_ts: Option<u64> = None;

        for attempt in 0..3 {
            let (sign_result, key_data) = self
                .fallback_sign_with_key_at(origin, rid, did, retry_ts.take())
                .await?;

            let mut form_data: HashMap<&str, String> = HashMap::new();
            form_data.insert("enc_data", sign_result.enc_data);
            form_data.insert("tt", sign_result.ts.to_string());
            form_data.insert("did", did.to_string());
            form_data.insert("auth", sign_result.auth);
            form_data.insert("cdn", cdn.to_string());
            form_data.insert("rate", rate.to_string());
            form_data.insert("ver", "Douyu_new".to_string());
            form_data.insert("iar", "0".to_string());
            form_data.insert("ive", "0".to_string());
            form_data.insert("rid", rid.to_string());
            form_data.insert("hevc", Self::form_bool(self.codec == DouyuCodec::Hevc));
            form_data.insert("fa", Self::form_bool(self.only_audio));
            form_data.insert("sov", "0".to_string());

            // Fallback auth always uses V1 API with POST
            debug!(rid, attempt, "Requesting Douyu getH5PlayV1");

            let api_response = self
                .h5_play_request_at(origin, rid, &key_data.user_agent, &form_data)
                .send()
                .await?;

            let status = api_response.status();
            let server_date = parse_server_date(api_response.headers().get(reqwest::header::DATE));
            let body = api_response.text().await?;
            debug!(%status, response_bytes = body.len(), ?server_date, "Received Douyu getH5PlayV1 response");

            if is_douyu_auth_failed(status, &body) {
                if !refreshed_key {
                    refreshed_key = true;
                    debug!(
                        rid,
                        "Refreshing Douyu encryption key after authentication failure"
                    );
                    self.invalidate_encryption_key(did);
                    continue;
                }
                return Err(ExtractorError::ValidationError(format!(
                    "getH5PlayV1 auth failed (status {}): {}",
                    status,
                    normalize_douyu_error_body(&body)
                )));
            }

            let resp: DouyuH5PlayResponse = serde_json::from_str(&body).map_err(|e| {
                ExtractorError::ValidationError(format!(
                    "Failed to parse getH5PlayV1 response: {} - body: {}",
                    e,
                    &body[..body.floor_char_boundary(500)]
                ))
            })?;

            if resp.error != 0 {
                // Some failures are auth-related but returned as JSON.
                if is_douyu_auth_failed(status, &resp.msg) && !refreshed_key {
                    refreshed_key = true;
                    debug!(
                        rid,
                        "Refreshing Douyu encryption key after JSON authentication failure"
                    );
                    self.invalidate_encryption_key(did);
                    continue;
                }
                // Handle specific Douyu error codes
                match resp.error {
                    -5..=-3 => {
                        // Codes -3/-4/-5 mean the room is unavailable / streamer is offline;
                        // `parse_web_response` matches on `NoStreamsFound` to recover the
                        // went-offline race without inspecting message text.
                        debug!(
                            code = resp.error,
                            "Douyu getH5PlayV1 reports room unavailable"
                        );
                        return Err(ExtractorError::NoStreamsFound);
                    }
                    -9 => {
                        // Timestamp mismatch: calibrate from HTTP `Date` when available so
                        // the retry and subsequent calls use server time; fall back to
                        // refreshing the encryption key when `Date` is absent.
                        if !synced_clock {
                            synced_clock = true;
                            if let Some(server_ts) = server_date {
                                debug!(
                                    rid,
                                    server_ts,
                                    "Timestamp mismatch (error -9), retrying with server Date"
                                );
                                self.update_encryption_key_clock_offset(did, server_ts);
                                retry_ts = Some(server_ts);
                            } else {
                                debug!(
                                    rid,
                                    "Timestamp mismatch (error -9) without HTTP Date, retrying"
                                );
                                if !refreshed_key {
                                    refreshed_key = true;
                                    self.invalidate_encryption_key(did);
                                }
                            }
                            continue;
                        }
                        return Err(ExtractorError::ValidationError(format!(
                            "Timestamp/clock skew error (error -9): {}",
                            resp.msg
                        )));
                    }
                    126 => {
                        return Err(ExtractorError::RegionLockedContent);
                    }
                    _ => {
                        return Err(ExtractorError::ValidationError(format!(
                            "Failed to get play info (fallback): code={}, msg={}",
                            resp.error, resp.msg
                        )));
                    }
                }
            }

            return resp.data.ok_or_else(|| {
                ExtractorError::ValidationError(
                    "Failed to get play info (fallback): no data".to_string(),
                )
            });
        }

        Err(ExtractorError::ValidationError(
            "getH5PlayV1 auth failed after retry".to_string(),
        ))
    }

    /// Checks if a CDN type starts with "scdn" (problematic CDN to avoid)
    pub fn is_scdn(cdn: &str) -> bool {
        cdn.starts_with("scdn")
    }

    fn form_bool(enabled: bool) -> String {
        (if enabled { "1" } else { "0" }).to_string()
    }

    fn stream_codec(is_h265: bool, only_audio: bool) -> &'static str {
        if only_audio {
            "aac"
        } else if is_h265 {
            "hevc,aac"
        } else {
            "avc,aac"
        }
    }

    fn stream_url(
        play_info: &DouyuH5PlayData,
        is_h265: bool,
        only_audio: bool,
    ) -> Result<SelectedStreamUrl, ExtractorError> {
        select_stream_url(
            StreamUrlSource {
                is_mixed: play_info.is_mixed,
                mixed_url: &play_info.mixed_url,
                mixed_live: &play_info.mixed_live,
                player_1: play_info.player_1.as_deref(),
                rtmp_url: &play_info.rtmp_url,
                rtmp_live: &play_info.rtmp_live,
            },
            is_h265,
            only_audio,
        )
    }

    /// Labels a resolved stream with the rate Douyu served rather than the
    /// one requested, from the response's `(name, rate, bitrate)` table.
    pub(super) fn apply_served_rate<'a>(
        stream: &mut StreamInfo,
        served: Option<u64>,
        rates: impl IntoIterator<Item = (&'a str, u64, u64)>,
    ) {
        let Some(served) = served else {
            return;
        };
        match rates.into_iter().find(|&(_, rate, _)| rate == served) {
            Some((name, _, bitrate)) => {
                stream.quality = name.to_owned();
                stream.bitrate = bitrate;
            }
            None => {
                stream.quality = format!("Rate {served}");
                stream.bitrate = 0;
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "arguments map the Douyu response into one MediaInfo value"
    )]
    pub(super) fn create_media_info(
        &self,
        title: &str,
        artist: &str,
        cover_url: Option<String>,
        avatar_url: Option<String>,
        is_live: bool,
        streams: Vec<StreamInfo>,
        rid: Option<u64>,
    ) -> MediaInfo {
        let extras = rid.map(|r| {
            let mut map = FxHashMap::default();
            map.insert("rid".to_string(), r.to_string());
            map
        });
        let mut info = MediaInfo::new(
            self.extractor.url.clone(),
            title.to_string(),
            artist.to_string(),
            cover_url,
            avatar_url,
            is_live,
            streams,
            Some(self.extractor.get_platform_headers_map()),
            extras,
        );
        info.platform_metadata =
            rid.and_then(|real_rid| super::metadata::metadata(&self.extractor.url, real_rid));
        info
    }

    pub(crate) async fn parse_web_response(
        &self,
        response: Arc<str>,
    ) -> Result<MediaInfo, ExtractorError> {
        if response.is_empty() {
            return Err(ExtractorError::ValidationError(
                "Empty response".to_string(),
            ));
        }
        if response.contains("该房间目前没有开放") || response.contains("房间不存在")
        {
            return Err(ExtractorError::StreamerNotFound);
        }

        if response.contains("房间已被关闭") {
            return Ok(self.create_media_info("Douyu", "", None, None, false, vec![], None));
        }

        let mut rid = match self.extract_rid(&response) {
            Ok(rid) => rid,
            Err(_) => {
                // If RID extraction fails, resolve the authoritative ID via m.douyu.com
                // rather than assuming a numeric URL segment is not a vanity alias.
                debug!("Failed to extract RID from HTML, trying mobile room ID resolution");
                self.resolve_mobile_room_id(&self.extractor.url).await?
            }
        };

        // Prefer checking live status from HTML first (avoid calling betard for
        // offline/loop rooms). If parsing fails, we'll fall back to betard.
        let live_from_html = match (
            self.extract_room_status(&response),
            self.extract_video_loop(&response),
        ) {
            (Ok(room_status), Ok(video_loop)) => Some(room_status == 1 && video_loop == 0),
            _ => None,
        };

        if let Some(false) = live_from_html {
            // Not live (or is playing a recording loop). Try RoomApi for metadata,
            // but don't fail extraction if it errors.
            let mut title = "Douyu".to_string();
            let mut artist = String::new();
            let mut cover_url = None;
            let mut avatar_url = None;

            match self
                .get_room_info(rid)
                .await
                .and_then(|body| self.parse_room_info(&body))
            {
                Ok(room_info) => {
                    title = room_info.data.room_name;
                    artist = room_info.data.owner_name;
                    cover_url = Some(room_info.data.room_thumb);
                    avatar_url = Some(room_info.data.avatar);
                }
                Err(e) => {
                    debug!(
                        "Failed to fetch RoomApi metadata for {}: {}",
                        rid,
                        e.category()
                    );
                }
            }

            return Ok(self.create_media_info(
                &title,
                &artist,
                cover_url,
                avatar_url,
                false,
                vec![],
                Some(rid),
            ));
        }

        // Use betard API for more reliable room info including VIP status
        let betard_info = self.get_betard_room_info(rid).await;
        // debug!("betard_info: {:#?}", betard_info);

        // Determine live status - prefer betard API, fallback to HTML parsing
        let (is_live, is_vip, title, artist, cover_url, avatar_url) = match betard_info {
            Ok(info) => {
                let room = &info.room;
                if room.room_id > 0 {
                    rid = room.room_id;
                }
                let live = room.show_status == 1 && room.video_loop == 0;
                let vip = room.is_vip == 1;

                if vip {
                    debug!("Room {} is a VIP room", rid);
                }

                (
                    live,
                    vip,
                    room.room_name.clone(),
                    room.owner_name.clone(),
                    if room.room_thumb.is_empty() {
                        None
                    } else {
                        Some(room.room_thumb.clone())
                    },
                    room.avatar.get_best(),
                )
            }
            Err(e) => {
                debug!("Betard API failed, falling back: {}", e.category());

                let live = live_from_html.unwrap_or(true);

                match self
                    .get_room_info(rid)
                    .await
                    .and_then(|body| self.parse_room_info(&body))
                {
                    Ok(room_info) => (
                        live,
                        false, // Cannot determine VIP status without betard API
                        room_info.data.room_name,
                        room_info.data.owner_name,
                        Some(room_info.data.room_thumb),
                        Some(room_info.data.avatar),
                    ),
                    Err(e) => {
                        debug!("RoomApi failed for {}: {}", rid, e.category());
                        (live, false, "Douyu".to_string(), String::new(), None, None)
                    }
                }
            }
        };

        if !is_live {
            return Ok(self.create_media_info(
                &title,
                &artist,
                cover_url,
                avatar_url,
                false,
                vec![],
                Some(rid),
            ));
        }

        // Check for interactive game if filtering is enabled
        if self.disable_interactive_game {
            match self.has_interactive_game(rid).await {
                Ok(true) => {
                    debug!(
                        "Room {} is running an interactive game, treating as not live",
                        rid
                    );
                    return Ok(self.create_media_info(
                        &title,
                        &artist,
                        cover_url,
                        avatar_url,
                        false,
                        vec![],
                        Some(rid),
                    ));
                }
                Ok(false) => {
                    // No interactive game, continue
                }
                Err(e) => {
                    // Log the error but continue - don't fail the whole extraction
                    debug!("Failed to check interactive game status: {}", e.category());
                }
            }
        }

        // streamer is live
        let streams = match self.get_streams_with_stable_auth(rid, is_vip).await {
            Ok(streams) => streams,
            Err(ExtractorError::NoStreamsFound) => {
                // Room went offline between status check and stream fetch
                debug!("Room went offline during stream fetch (rid {})", rid);
                return Ok(self.create_media_info(
                    &title,
                    &artist,
                    cover_url,
                    avatar_url,
                    false,
                    vec![],
                    Some(rid),
                ));
            }
            Err(e) => return Err(e),
        };

        Ok(self.create_media_info(
            &title,
            &artist,
            cover_url,
            avatar_url,
            true,
            streams,
            Some(rid),
        ))
    }

    /// Gets streams using stable server-side authentication
    async fn get_streams_with_stable_auth(
        &self,
        rid: u64,
        _is_vip: bool,
    ) -> Result<Vec<StreamInfo>, ExtractorError> {
        let mut stream_infos = vec![];

        // Use stable server-side authentication to get play info (with scdn avoidance)
        let (data, actual_cdn) = self
            .get_play_info_fallback_with_scdn_avoidance(rid, &self.cdn, self.rate, self.web_did())
            .await?;

        // Prepare the list of CDNs to process
        let mut cdns_to_process = data.cdns.clone();

        let force_requested_hs = self.should_build_huos_url(&self.cdn);
        if force_requested_hs && !cdns_to_process.iter().any(|c| is_hs_cdn(&c.cdn)) {
            cdns_to_process.insert(
                0,
                crate::extractor::platforms::douyu::models::CdnsWithName {
                    name: "Huoshan".to_owned(),
                    cdn: self.cdn.clone(),
                    is_h265: self.codec == DouyuCodec::Hevc,
                    re_weight: None,
                },
            );
        }

        let preferred_cdn = if force_requested_hs {
            self.cdn.as_str()
        } else {
            actual_cdn.as_str()
        };
        let preferred_rate = self.rate as u64;
        let sample_live = if data.is_mixed && !self.only_audio && !data.mixed_live.trim().is_empty()
        {
            data.mixed_live.as_str()
        } else {
            data.rtmp_live.as_str()
        };

        for cdn in cdns_to_process {
            for rate in &data.multirates {
                let stream_url = "".to_string();

                let is_hls = sample_live.to_ascii_lowercase().contains(".m3u8");
                let format = if is_hls {
                    StreamFormat::Hls
                } else {
                    StreamFormat::Flv
                };
                let media_format = if is_hls {
                    MediaFormat::Ts
                } else {
                    MediaFormat::Flv
                };

                let is_h265 = (cdn.is_h265 || (self.force_hs && is_hs_cdn(&cdn.cdn)))
                    && self.codec == DouyuCodec::Hevc;
                let codec = Self::stream_codec(is_h265, self.only_audio);

                let is_preferred_cdn =
                    cdn.cdn == preferred_cdn || (force_requested_hs && is_hs_cdn(&cdn.cdn));
                let mut priority = if is_preferred_cdn && rate.rate == preferred_rate {
                    0
                } else {
                    10
                };
                if self.codec == DouyuCodec::Hevc && !is_h265 && !self.only_audio {
                    priority += 1;
                }

                let extras = serde_json::json!({
                    "cdn": cdn.cdn.clone(),
                    "rate": rate.rate.to_string(),
                    "rid": rid.to_string(),
                    "is_h265": is_h265,
                    "only_audio": self.only_audio,
                });

                stream_infos.push(
                    StreamInfo::builder(stream_url, format, media_format)
                        .quality(rate.name.to_string())
                        .bitrate(rate.bit)
                        .priority(priority)
                        .extras(extras)
                        .codec(codec)
                        .is_headers_needed(true)
                        .is_audio_only(self.only_audio)
                        .build(),
                );
            }
        }

        Ok(stream_infos)
    }

    /// Maximum number of retries when avoiding scdn
    const MAX_SCDN_RETRIES: u32 = 2;

    /// Gets play info (fallback auth) with automatic scdn avoidance.
    /// If the returned CDN starts with "scdn", it will retry with a fallback CDN from the list.
    async fn get_play_info_fallback_with_scdn_avoidance(
        &self,
        rid: u64,
        cdn: &str,
        rate: i64,
        did: Option<&str>,
    ) -> Result<(DouyuH5PlayData, String), ExtractorError> {
        let mut current_cdn = cdn.to_string();

        for attempt in 0..Self::MAX_SCDN_RETRIES {
            let resp = self
                .get_play_info_fallback(rid, &current_cdn, rate, did)
                .await?;

            if Self::is_scdn(&resp.rtmp_cdn) {
                debug!(
                    "Attempt {}: Got scdn '{}' (requested '{}'), trying to avoid",
                    attempt + 1,
                    resp.rtmp_cdn,
                    current_cdn
                );

                if let Some(fallback) = Self::find_non_scdn_fallback(&resp.cdns) {
                    debug!("Switching from scdn to fallback CDN: {}", fallback);
                    current_cdn = fallback;
                    continue;
                }

                debug!("No non-scdn fallback available, using scdn");
                return Ok((resp, current_cdn));
            }

            debug!("Using CDN: {} (rtmp_cdn: {})", current_cdn, resp.rtmp_cdn);
            return Ok((resp, current_cdn));
        }

        let resp = self
            .get_play_info_fallback(rid, &current_cdn, rate, did)
            .await?;
        Ok((resp, current_cdn))
    }

    /// Finds a non-scdn fallback CDN from the available CDN list
    /// Prefers the last CDN in the list
    fn find_non_scdn_fallback(
        cdns: &[crate::extractor::platforms::douyu::models::CdnsWithName],
    ) -> Option<String> {
        // First, try to find any non-scdn CDN from the end of the list
        for cdn in cdns.iter().rev() {
            if !Self::is_scdn(&cdn.cdn) {
                return Some(cdn.cdn.clone());
            }
        }
        // If all are scdn, return the last one anyway
        cdns.last().map(|c| c.cdn.clone())
    }
}

#[async_trait]
impl PlatformExtractor for Douyu {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        self.validate_configuration()?;
        if self.uses_app() {
            return self.extract_app().await;
        }
        debug!("Using deprecated Douyu web extraction");
        let response = self.get_web_response().await?;
        let response_arc: Arc<str> = response.into();
        let media_info = self.parse_web_response(response_arc).await?;
        Ok(media_info)
    }

    async fn get_url(&self, stream_info: &mut StreamInfo) -> Result<(), ExtractorError> {
        self.validate_configuration()?;
        if !stream_info.url.is_empty() {
            return Ok(());
        }

        if self.uses_app() {
            return self.resolve_app_stream(stream_info).await;
        }

        let extras = stream_info.extras.as_ref().ok_or_else(|| {
            ExtractorError::ValidationError("Missing extras in stream info".to_string())
        })?;

        let rid = extras["rid"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| ExtractorError::ValidationError("Missing rid in extras".to_string()))?;

        let cdn = extras["cdn"]
            .as_str()
            .ok_or_else(|| ExtractorError::ValidationError("Missing cdn in extras".to_string()))?;

        let rate = extras["rate"]
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or_else(|| ExtractorError::ValidationError("Missing rate in extras".to_string()))?;

        let is_h265 = extras_get_bool(Some(extras), "is_h265").unwrap_or(false);
        let only_audio = extras_get_bool(Some(extras), "only_audio")
            .or_else(|| extras_get_bool(Some(extras), "onlyAudio"))
            .unwrap_or(self.only_audio);

        debug!("Resolving Douyu stream URL for rid: {}", rid);
        let (resp, _actual_cdn) = self
            .get_play_info_fallback_with_scdn_avoidance(rid, cdn, rate, self.web_did())
            .await?;

        let selected = Self::stream_url(&resp, is_h265, only_audio)?;
        validate_stream_url(&selected.url)?;

        let (resolved_url, huos_rewritten) = if self.should_build_huos_url(cdn) {
            let did = self
                .web_did()
                .or_else(|| {
                    self.extractor
                        .cookies
                        .get("acf_did")
                        .map(String::as_str)
                        .filter(|did| super::app_device::is_valid_did(did))
                })
                .unwrap_or(DOUYU_DEFAULT_DID);
            let cookie_header = self.douyucdn_cookie(did).or_else(|_| {
                reqwest::header::HeaderValue::from_str(&format!("acf_did={did}"))
                    .map_err(|_| ExtractorError::ValidationError("Invalid Douyu device ID".into()))
            });
            match cookie_header {
                Ok(cookie_header) => {
                    maybe_build_huos_url(&self.extractor.client, selected.url, &cookie_header).await
                }
                Err(_) => (selected.url, false),
            }
        } else {
            (selected.url, false)
        };

        let (final_url, fallback_url) = apply_ws_expire_override(resolved_url);
        let parsed = validate_stream_url(&final_url)?;

        stream_info.url = final_url;
        stream_info.fallback_urls = fallback_url.into_iter().collect();
        stream_info.codec = Self::stream_codec(selected.is_hevc, only_audio).to_string();
        stream_info.is_audio_only = only_audio;
        if parsed.path().to_ascii_lowercase().ends_with(".m3u8") {
            stream_info.stream_format = StreamFormat::Hls;
            stream_info.media_format = MediaFormat::Ts;
        } else {
            stream_info.stream_format = StreamFormat::Flv;
            stream_info.media_format = MediaFormat::Flv;
        }
        Self::apply_served_rate(
            stream_info,
            resp.rate,
            resp.multirates
                .iter()
                .map(|rate| (rate.name.as_str(), rate.rate, rate.bit)),
        );
        if let Some(extras) = stream_info
            .extras
            .as_mut()
            .and_then(|extras| extras.as_object_mut())
        {
            if huos_rewritten {
                extras.insert("cdn".into(), serde_json::json!("hs"));
            } else if !resp.rtmp_cdn.is_empty() {
                extras.insert("cdn".into(), serde_json::json!(resp.rtmp_cdn));
            }
            extras.insert("is_h265".into(), serde_json::json!(selected.is_hevc));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tracing::Level;

    use crate::extractor::{
        default::default_client, platform_extractor::PlatformExtractor, platforms::douyu::Douyu,
    };
    use crate::media::{MediaFormat, StreamFormat, StreamInfo};

    #[tokio::test]
    #[ignore]
    async fn test_douyu_extractor() {
        tracing_subscriber::fmt()
            .with_max_level(Level::DEBUG)
            .try_init()
            .unwrap();

        let url = "https://www.douyu.com/309763";

        let extractor = Douyu::new(url.to_string(), default_client(), None, None);
        let media_info = extractor.extract().await.unwrap();
        println!("{media_info:?}");
    }

    use crate::extractor::platforms::douyu::models::{DouyuH5PlayData, DouyuH5PlayResponse};

    #[test]
    fn test_douyu_extractor_reads_audio_only_option() {
        let extractor = Douyu::new(
            "https://www.douyu.com/309763".to_string(),
            default_client(),
            None,
            Some(json!({
                "onlyAudio": true
            })),
        );

        assert!(extractor.only_audio);
        assert!(!extractor.uses_app());
        assert_eq!(extractor.cdn, "ws-h5");
    }

    #[test]
    fn test_douyu_method_defaults_and_legacy_selection() {
        use crate::extractor::platform_configs::{DouyuApiMode, DouyuCodec};
        let default = Douyu::new(
            "https://www.douyu.com/100".into(),
            default_client(),
            None,
            None,
        );
        assert!(default.uses_app());
        assert_eq!(default.api_mode, DouyuApiMode::App);
        assert_eq!(default.codec, DouyuCodec::Avc);
        assert_eq!(default.cdn, "hw");
        let web = Douyu::new(
            "https://www.douyu.com/100".into(),
            default_client(),
            None,
            Some(json!({"api_mode":"web","codec":"hevc","rate":"2"})),
        );
        assert!(!web.uses_app());
        assert_eq!(web.codec, DouyuCodec::Hevc);
        assert_eq!(web.cdn, "ws-h5");
        assert_eq!(web.rate, 2);
    }

    #[tokio::test]
    async fn test_invalid_playback_options_fail_before_network_requests() {
        for extras in [
            json!({"api_mode":"invalid"}),
            json!({"codec":"av1"}),
            json!({"rate":-1}),
            json!({"rate":1.5}),
        ] {
            let douyu = Douyu::new("invalid".into(), default_client(), None, Some(extras));
            assert!(matches!(
                douyu.extract().await,
                Err(crate::extractor::error::ExtractorError::ValidationError(_))
            ));
        }
    }

    #[test]
    fn test_stream_url_prefers_mixed_and_uses_player_1_only_for_h265_video() {
        let play_info: DouyuH5PlayData = serde_json::from_value(json!({
            "room_id": 1,
            "rtmp_cdn": "ws-h5",
            "rtmp_url": "https://example.com/live",
            "rtmp_live": "stream.flv",
            "player_1": "https://example.com/hevc.flv",
            "cdnsWithName": [],
            "multirates": []
        }))
        .unwrap();

        let hevc = Douyu::stream_url(&play_info, true, false).unwrap();
        assert_eq!(hevc.url, "https://example.com/hevc.flv");
        assert!(hevc.is_hevc);

        let avc = Douyu::stream_url(&play_info, false, false).unwrap();
        assert_eq!(avc.url, "https://example.com/live/stream.flv");
        assert!(!avc.is_hevc);

        let audio = Douyu::stream_url(&play_info, true, true).unwrap();
        assert_eq!(audio.url, "https://example.com/live/stream.flv");
        assert!(!audio.is_hevc);

        let mixed_info: DouyuH5PlayData = serde_json::from_value(json!({
            "room_id": 1,
            "rtmp_cdn": "ws-h5",
            "rtmp_url": "https://example.com/live",
            "rtmp_live": "stream.flv",
            "player_1": "https://example.com/hevc.flv",
            "is_mixed": true,
            "mixed_url": "https://mixed.example/live/",
            "mixed_live": "/pk.flv",
            "cdnsWithName": [],
            "multirates": []
        }))
        .unwrap();
        let mixed = Douyu::stream_url(&mixed_info, true, false).unwrap();
        assert_eq!(mixed.url, "https://mixed.example/live/pk.flv");
        assert!(mixed.is_mixed);
        assert!(!mixed.is_hevc);
        // Audio-only skips mixed video.
        assert_eq!(
            Douyu::stream_url(&mixed_info, true, true).unwrap().url,
            "https://example.com/live/stream.flv"
        );

        // Blank/slash-only mixed components fall through to HEVC `player_1`.
        let empty_mixed = DouyuH5PlayData {
            mixed_live: " / ".to_owned(),
            ..mixed_info
        };
        let fallback_hevc = Douyu::stream_url(&empty_mixed, true, false).unwrap();
        assert_eq!(fallback_hevc.url, "https://example.com/hevc.flv");
        assert!(fallback_hevc.is_hevc);
        assert!(!fallback_hevc.is_mixed);
    }

    #[test]
    fn a_resolved_web_stream_reports_the_rate_served_not_requested() {
        let play_info: DouyuH5PlayData = serde_json::from_value(json!({
            "room_id": 1,
            "rtmp_cdn": "ws-h5",
            "rtmp_url": "https://example.com/live",
            "rtmp_live": "stream_4000.flv",
            "cdnsWithName": [],
            "multirates": [
                {"name": "原画1080P60", "rate": 0, "highBit": 1, "bit": 10000, "diamondFan": 0},
                {"name": "蓝光4M", "rate": 4, "highBit": 0, "bit": 4000, "diamondFan": 0}
            ],
            "rate": 4
        }))
        .unwrap();
        let rates = || {
            play_info
                .multirates
                .iter()
                .map(|rate| (rate.name.as_str(), rate.rate, rate.bit))
        };
        let requested = || {
            StreamInfo::builder("", StreamFormat::Flv, MediaFormat::Flv)
                .quality("原画1080P60")
                .bitrate(10000)
                .build()
        };

        let mut stream = requested();
        Douyu::apply_served_rate(&mut stream, play_info.rate, rates());
        assert_eq!((stream.quality.as_str(), stream.bitrate), ("蓝光4M", 4000));

        let mut stream = requested();
        Douyu::apply_served_rate(&mut stream, Some(9), rates());
        assert_eq!((stream.quality.as_str(), stream.bitrate), ("Rate 9", 0));

        // A response without `rate` keeps the requested label.
        let mut stream = requested();
        Douyu::apply_served_rate(&mut stream, None, rates());
        assert_eq!(
            (stream.quality.as_str(), stream.bitrate),
            ("原画1080P60", 10000)
        );
    }

    #[test]
    fn test_stream_url_falls_back_when_player_1_is_missing_or_false() {
        for player_1 in [json!(null), json!(false)] {
            let play_info: DouyuH5PlayData = serde_json::from_value(json!({
                "room_id": 1,
                "rtmp_cdn": "ws-h5",
                "rtmp_url": "https://example.com/live",
                "rtmp_live": "stream.flv",
                "player_1": player_1,
                "cdnsWithName": [],
                "multirates": []
            }))
            .unwrap();

            let selected = Douyu::stream_url(&play_info, true, false).unwrap();
            assert_eq!(selected.url, "https://example.com/live/stream.flv");
            assert!(!selected.is_hevc);
        }
    }

    #[test]
    fn a_signed_in_account_sends_its_cookies_and_device_on_web_play_requests() {
        let did = "b0123456789abcdefghijklmnopqrstu";
        let douyu = |cookies: &str| {
            Douyu::new(
                "https://www.douyu.com/100".into(),
                default_client(),
                Some(cookies.to_owned()),
                Some(json!({"api_mode":"web"})),
            )
        };
        let form = std::collections::HashMap::from([("rid", "100".to_owned())]);

        let signed_in = douyu(&format!("dy_did={did}; acf_uid=42; acf_auth=session"));
        assert_eq!(signed_in.web_did(), Some(did));
        let request = signed_in
            .h5_play_request_at(Douyu::WEB_ORIGIN, 100, "agent", &form)
            .build()
            .unwrap();
        let cookie = request.headers()[reqwest::header::COOKIE].clone();
        assert!(cookie.is_sensitive());
        assert_eq!(
            cookie,
            format!("acf_auth=session; acf_uid=42; dy_did={did}").as_str()
        );
        // The signing key must come from the same session.
        let key_request = signed_in
            .encryption_key_request_at(Douyu::WEB_ORIGIN, did, "agent")
            .build()
            .unwrap();
        assert_eq!(key_request.headers()[reqwest::header::COOKIE], cookie);
        // Keys are never shared between sessions or with anonymous extraction,
        // even on the same device.
        let renewed = douyu(&format!("dy_did={did}; acf_uid=42; acf_auth=renewed"));
        let anonymous = douyu(&format!("dy_did={did}; acf_uid=42"));
        let ids = [&signed_in, &renewed, &anonymous].map(|douyu| douyu.encryption_key_id(did));
        assert!(ids[0] != ids[1] && ids[0] != ids[2] && ids[1] != ids[2]);

        // Without a session nothing of the account is sent and the default
        // device signs.
        for anonymous in [
            douyu(&format!("dy_did={did}; acf_did={did}; acf_uid=42")),
            Douyu::new(
                "https://www.douyu.com/100".into(),
                default_client(),
                None,
                Some(json!({"api_mode":"web"})),
            ),
        ] {
            assert_eq!(anonymous.web_did(), None);
            let request = anonymous
                .h5_play_request_at(Douyu::WEB_ORIGIN, 100, "agent", &form)
                .build()
                .unwrap();
            assert!(request.headers().get(reqwest::header::COOKIE).is_none());
            let key_request = anonymous
                .encryption_key_request_at(Douyu::WEB_ORIGIN, super::DOUYU_DEFAULT_DID, "agent")
                .build()
                .unwrap();
            assert!(key_request.headers().get(reqwest::header::COOKIE).is_none());
        }
    }

    #[test]
    fn test_request_retries_extras_zero_clamped_to_one() {
        let extractor = Douyu::new(
            "https://www.douyu.com/309763".to_string(),
            default_client(),
            None,
            Some(json!({
                "request_retries": 0
            })),
        );

        assert_eq!(extractor.request_retries, 1);
    }

    #[test]
    fn test_parse_h5play_response_without_play_data() {
        for (json, error, msg) in [
            (
                r#"{"error":-5,"msg":"closeRoom","data":""}"#,
                -5,
                "closeRoom",
            ),
            (
                r#"{"error":-9,"msg":"room_bus_checksevertime","data":""}"#,
                -9,
                "room_bus_checksevertime",
            ),
            (
                r#"{"error":126,"msg":"版权原因，该地域不允许播放","data":""}"#,
                126,
                "版权原因，该地域不允许播放",
            ),
            (
                r#"{"error":1,"msg":"some error","data":""}"#,
                1,
                "some error",
            ),
            (r#"{"error":0,"msg":"ok","data":null}"#, 0, "ok"),
        ] {
            let resp: DouyuH5PlayResponse = serde_json::from_str(json).unwrap();
            assert_eq!(resp.error, error, "{json}");
            assert_eq!(resp.msg, msg, "{json}");
            assert!(resp.data.is_none(), "{json}");
        }
    }

    #[test]
    fn mobile_rid_parser_extracts_vanity_alias_and_rejects_zero() {
        assert_eq!(
            Douyu::extract_mobile_rid(r#"prefix"roomInfo":{"rid":6979222,"vipId":6657}suffix"#),
            Some(6_979_222)
        );
        assert_eq!(Douyu::extract_mobile_rid(r#""roomInfo":{"rid":0}"#), None);
        assert_eq!(Douyu::extract_mobile_rid("<html>error</html>"), None);
        assert_eq!(
            Douyu::url_room_path("https://www.douyu.com/6657#top"),
            "6657"
        );
        assert!(Douyu::is_betard_html_unavailable(
            &crate::extractor::error::ExtractorError::ValidationError("房间已被关闭".to_owned())
        ));
        assert!(!Douyu::is_betard_html_unavailable(
            &crate::extractor::error::ExtractorError::ValidationError("network reset".to_owned())
        ));
    }

    async fn serve_web_capture(
        responses: Vec<(&'static str, &'static str, &'static str)>,
    ) -> (String, tokio::task::JoinHandle<Vec<(String, String)>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let mut captured = Vec::with_capacity(responses.len());
            for (status, extra_headers, body) in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut raw = Vec::new();
                let header_end = loop {
                    let mut buf = [0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(pos) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
                let content_length = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                while raw.len() < header_end + content_length {
                    let mut buf = [0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let req_body =
                    String::from_utf8_lossy(&raw[header_end..header_end + content_length])
                        .into_owned();
                captured.push((head, req_body));

                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra_headers}Connection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(reply.as_bytes()).await.unwrap();
            }
            captured
        });
        (format!("http://{addr}"), handle)
    }

    fn parse_form_body(body: &str) -> std::collections::HashMap<String, String> {
        url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect()
    }

    fn expected_fallback_auth(
        rand_str: &str,
        key: &str,
        enc_time: u32,
        rid: u64,
        ts: u64,
    ) -> String {
        use md5::{Digest, Md5};

        let mut secret = rand_str.to_owned();
        for _ in 0..enc_time {
            let mut hasher = Md5::new();
            hasher.update(format!("{secret}{key}").as_bytes());
            secret = crate::digest_to_hex(&hasher.finalize());
        }
        let mut hasher = Md5::new();
        hasher.update(format!("{secret}{key}{rid}{ts}").as_bytes());
        crate::digest_to_hex(&hasher.finalize())
    }

    fn local_web_douyu() -> Douyu {
        let client = crate::extractor::default::create_client_builder(None)
            .no_proxy()
            .build()
            .unwrap();
        Douyu::new(
            "https://www.douyu.com/100".to_owned(),
            client,
            None,
            Some(json!({"api_mode": "web"})),
        )
    }

    #[test]
    fn cached_encryption_key_uses_server_time_for_ttl_and_clock_offset() {
        let make_data = |expire_at| super::super::models::DouyuEncryptionData {
            rand_str: "rand".to_owned(),
            enc_time: 1,
            expire_at,
            key: "secret".to_owned(),
            is_special: false,
            enc_data: "enc".to_owned(),
            cpp: None,
        };

        // Host clock 10 hours behind server; server TTL is 1 hour.
        let slow_host = super::CachedEncryptionKey::new_with_server_time_at(
            make_data(1_700_039_600),
            "ua".to_owned(),
            Some(1_700_036_000),
            1_700_000_000,
        );
        assert_eq!(slow_host.clock_offset_secs, 36_000);
        assert_eq!(slow_host.expire_at, 1_700_003_600);

        // Host clock 10 hours ahead of server; server TTL is 1 hour.
        let fast_host = super::CachedEncryptionKey::new_with_server_time_at(
            make_data(1_700_003_600),
            "ua".to_owned(),
            Some(1_700_000_000),
            1_700_036_000,
        );
        assert_eq!(fast_host.clock_offset_secs, -36_000);
        assert_eq!(fast_host.expire_at, 1_700_039_600);

        // Updating clock offset later aligns both offset and server-derived TTL.
        let mut uncalibrated = super::CachedEncryptionKey::new_with_server_time_at(
            make_data(1_700_003_600),
            "ua".to_owned(),
            None,
            1_700_036_000,
        );
        assert_eq!(uncalibrated.clock_offset_secs, 0);
        uncalibrated.update_clock_offset_at(1_700_000_000, 1_700_036_000);
        assert_eq!(uncalibrated.clock_offset_secs, -36_000);
        assert_eq!(uncalibrated.expire_at, 1_700_039_600);
    }

    #[tokio::test]
    async fn web_playback_calibrates_and_recovers_clock_from_http_date_headers() {
        // Tue, 14 Nov 2023 22:13:20 GMT == 1_700_000_000.
        // Mon, 28 Sep 2026 07:41:10 GMT == 1_790_581_270.
        // Key `expire_at` is 1 hour after the 2023 server clock; calibration must still keep
        // the cached entry valid across subsequent calls.
        let enc_body = r#"{
            "error": 0,
            "data": {
                "rand_str": "rand_enc",
                "enc_time": 2,
                "expire_at": 1700003600,
                "key": "key_enc",
                "is_special": 0,
                "enc_data": "enc_payload"
            }
        }"#;
        let skew_body = r#"{"error":-9,"msg":"room_bus_checksevertime","data":""}"#;
        let play_body = r#"{
            "error": 0,
            "msg": "ok",
            "data": {
                "room_id": 100,
                "rtmp_url": "https://ws1a.douyucdn.cn/live",
                "rtmp_live": "100.flv?expire=300",
                "rtmp_cdn": "ws-h5",
                "cdnsWithName": [],
                "multirates": []
            }
        }"#;
        let (origin, captured) = serve_web_capture(vec![
            // Call 1: cold cache calibrates from `getEncryption`'s `Date` header.
            (
                "200 OK",
                "Date: Tue, 14 Nov 2023 22:13:20 GMT\r\n",
                enc_body,
            ),
            ("200 OK", "", play_body),
            // Call 2: warm cache hits `-9` with a new `Date` header, recalibrates in-place
            // without re-fetching `getEncryption`, and retries with the server timestamp.
            (
                "200 OK",
                "Date: Mon, 28 Sep 2026 07:41:10 GMT\r\n",
                skew_body,
            ),
            ("200 OK", "", play_body),
            // Call 3: reuses the persisted offset, hits `-9` without a `Date` header,
            // invalidates and re-fetches `getEncryption` with a fresh `Date`, and recovers.
            ("200 OK", "", skew_body),
            (
                "200 OK",
                "Date: Tue, 14 Nov 2023 22:13:20 GMT\r\n",
                enc_body,
            ),
            ("200 OK", "", play_body),
        ])
        .await;

        let douyu = local_web_douyu();
        let did = "test_clock_sync_web_date_0000001";
        douyu.invalidate_encryption_key(did);

        for call in 0..3 {
            let play = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                douyu.get_play_info_fallback_at(&origin, 100, "ws-h5", 0, did),
            )
            .await
            .expect("local web playback timed out")
            .unwrap();
            assert_eq!(play.room_id, 100, "call {call}");
        }
        douyu.invalidate_encryption_key(did);

        let requests = captured.await.unwrap();
        assert_eq!(requests.len(), 7);
        assert!(
            requests[0]
                .0
                .starts_with("GET /wgapi/livenc/liveweb/websec/getEncryption?")
        );
        assert!(
            requests[5]
                .0
                .starts_with("GET /wgapi/livenc/liveweb/websec/getEncryption?")
        );

        let assert_play_tt = |idx: usize, expected_range: std::ops::RangeInclusive<u64>| {
            assert!(
                requests[idx]
                    .0
                    .starts_with("POST /lapi/live/getH5PlayV1/100 "),
                "request {idx}: {}",
                requests[idx].0
            );
            let form = parse_form_body(&requests[idx].1);
            let tt: u64 = form["tt"].parse().unwrap();
            assert!(
                expected_range.contains(&tt),
                "request {idx}: expected tt in {expected_range:?}, got {tt}"
            );
            assert_eq!(
                form["auth"],
                expected_fallback_auth("rand_enc", "key_enc", 2, 100, tt),
                "request {idx}"
            );
        };

        assert_play_tt(1, 1_700_000_000..=1_700_000_005);
        assert_play_tt(2, 1_700_000_000..=1_700_000_005);
        assert_play_tt(3, 1_790_581_270..=1_790_581_270);
        assert_play_tt(4, 1_790_581_270..=1_790_581_275);
        assert_play_tt(6, 1_700_000_000..=1_700_000_005);
    }
}
