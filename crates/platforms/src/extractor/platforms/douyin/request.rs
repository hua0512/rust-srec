//! Per-extraction HTTP request state, cookie/signature setup, and PC/App response parsing
//! for the Douyin extractor.

use std::borrow::Cow;
use std::collections::HashMap;

use reqwest::RequestBuilder;
use rustc_hash::FxHashMap;
use tracing::debug;

use crate::extractor::default::{DEFAULT_MOBILE_UA, DEFAULT_UA};
use crate::extractor::error::ExtractorError;
use crate::media::media_info::{MediaInfo, UnrecordableInfo, UnrecordableReason};
use crate::media::stream_info::StreamInfo;

use super::abogus::ABogus;
use super::apis::{
    APP_REFLOW_URL, LIVE_DOUYIN_URL, UNION_REGISTER_URL, WEBCAST_ENTER_URL,
    WEBCAST_INFO_BY_USER_URL,
};
use super::builder::{Douyin, TtwidManagementMode};
use super::models::{
    DouyinAppResponse, DouyinAvatarThumb, DouyinPcData, DouyinPcResponse, DouyinUserInfo,
    DouyinUserRoomEnvelope, DouyinUserRoomResponse,
};
use super::sign::gen_verify_fp;
use super::streams::extract_streams;
use super::utils::{
    GlobalTtwidManager, append_encoded_a_bogus, encode_sorted_query, fetch_ttwid_from,
    generate_odin_ttid, get_common_params,
};

#[derive(Debug, Clone)]
pub(super) struct DouyinEndpoints {
    pub enter_url: Cow<'static, str>,
    pub info_by_user_url: Cow<'static, str>,
    pub reflow_url: Cow<'static, str>,
    pub ttwid_register_url: Cow<'static, str>,
}

impl Default for DouyinEndpoints {
    fn default() -> Self {
        Self {
            enter_url: Cow::Borrowed(WEBCAST_ENTER_URL),
            info_by_user_url: Cow::Borrowed(WEBCAST_INFO_BY_USER_URL),
            reflow_url: Cow::Borrowed(APP_REFLOW_URL),
            ttwid_register_url: Cow::Borrowed(UNION_REGISTER_URL),
        }
    }
}

#[derive(Debug, Clone)]
struct CachedUser {
    nickname: String,
    avatar_url: Option<String>,
}

impl CachedUser {
    fn from_user_info(user: &DouyinUserInfo<'_>) -> Self {
        Self {
            nickname: user.nickname.clone(),
            avatar_url: first_avatar_url(user.avatar_thumb.as_ref()),
        }
    }
}

enum PcOutcome {
    MediaInfo(Box<MediaInfo>),
    FallbackUserRoom,
    FallbackReflow,
}

/// Handles the state and logic for a single `extract` call.
pub(super) struct DouyinRequest<'a> {
    pub(super) config: &'a Douyin,
    pub(super) web_rid: String,
    pub(super) cookies: FxHashMap<String, String>,
    pub(super) id_str: Option<String>,
    pub(super) user_id: Option<String>,
    pub(super) sec_rid: Option<String>,
    cached_user: Option<CachedUser>,
    /// Only the PC response has category names.
    category: Option<Vec<String>>,
    pc_is_app_only: bool,
    pc_is_web_offline: bool,
    pc_is_restricted: bool,
    auto_fetched_ttwid: Option<String>,
    pub(super) platform_metadata: Option<crate::media::PlatformMetadata>,
    endpoints: DouyinEndpoints,
}

impl<'a> DouyinRequest<'a> {
    /// Creates a new request handler.
    pub(super) fn new(
        cookies: FxHashMap<String, String>,
        config: &'a Douyin,
        web_rid: String,
    ) -> Self {
        Self {
            config,
            web_rid,
            cookies,
            id_str: None,
            user_id: None,
            sec_rid: None,
            cached_user: None,
            category: None,
            pc_is_app_only: false,
            pc_is_web_offline: false,
            pc_is_restricted: false,
            auto_fetched_ttwid: None,
            platform_metadata: None,
            endpoints: DouyinEndpoints::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn with_endpoints(mut self, endpoints: DouyinEndpoints) -> Self {
        self.endpoints = endpoints;
        self
    }

    /// The main entry point for the extraction logic.
    pub(super) async fn extract(&mut self) -> Result<MediaInfo, ExtractorError> {
        self.ensure_all_requirements().await?;

        // Force mobile API if configured; PC API is still queried first for broadcaster identity
        // and room_id. App-only rooms and responses lacking reflow keys fall back to info_by_user.
        if self.config.force_mobile_api {
            let pc_response = self.get_pc_response().await?;
            if let Err(e) = self.extract_user_info_from_pc_response(&pc_response) {
                debug!(
                    category = e.category(),
                    "Failed to extract user info from Douyin PC response"
                );
                return Err(e);
            }
            if !self.pc_is_app_only && self.can_query_reflow() {
                let app_response = self.get_app_response().await?;
                return self.parse_app_response(&app_response);
            }
            if self.pc_is_restricted {
                return Ok(restricted(self.offline_from_cached_user()));
            }
            if !self.pc_is_app_only && self.pc_is_web_offline {
                return Ok(self.offline_from_cached_user());
            }
            let user_room_response = self.get_user_room_response().await?;
            return self.parse_user_room_response(&user_room_response);
        }

        let pc_response = self.get_pc_response().await?;
        match self.parse_pc_outcome(&pc_response)? {
            PcOutcome::MediaInfo(media_info) => {
                if media_info.is_live
                    && is_degraded_web_enter_streams(&media_info.streams)
                    && let Some(upgraded) = self.retry_pc_after_degraded_ttwid().await
                {
                    return Ok(upgraded);
                }
                Ok(*media_info)
            }
            PcOutcome::FallbackUserRoom => {
                let user_room_response = self.get_user_room_response().await?;
                self.parse_user_room_response(&user_room_response)
            }
            PcOutcome::FallbackReflow => {
                let app_response = self.get_app_response().await?;
                self.parse_app_response(&app_response)
            }
        }
    }

    /// Extracts only the user info (`user_id`, `sec_uid`, and `room_id`) from PC response.
    pub(super) fn extract_user_info_from_pc_response(
        &mut self,
        body: &str,
    ) -> Result<(), ExtractorError> {
        if body.is_empty() {
            return Err(ExtractorError::ValidationError(
                "Empty response from API".to_string(),
            ));
        }

        let trimmed = body.trim_start();
        if trimmed.starts_with("<!") || trimmed.starts_with("<html") {
            return Err(ExtractorError::ValidationError(
                "Received HTML error page instead of JSON".to_string(),
            ));
        }

        let response: DouyinPcResponse = serde_json::from_str(body)?;
        self.pc_is_restricted = response
            .data
            .prompts
            .as_deref()
            .is_some_and(is_restricted_prompt);

        if let Some(user) = &response.data.user {
            if user.is_cancelled() {
                return Err(ExtractorError::StreamerNotFound);
            }
            self.record_user_info(user);
            if response.is_success() {
                self.platform_metadata = super::metadata::metadata(&self.web_rid, user.id_str);
            }
        } else if self.pc_is_restricted {
            return Ok(());
        } else {
            let msg = response
                .data
                .prompts
                .as_deref()
                .or(response.data.message.as_deref())
                .unwrap_or("Unknown error");
            return Err(ExtractorError::ValidationError(format!("API error: {msg}")));
        }

        self.id_str = normalize_room_id(response.data.enter_room_id);
        self.category = response.data.category();
        self.pc_is_app_only = response.data.is_app_only();
        self.pc_is_web_offline = response.data.is_web_offline();

        Ok(())
    }

    fn can_query_reflow(&self) -> bool {
        self.id_str.is_some() && self.sec_rid.is_some()
    }

    fn record_user_info(&mut self, user: &DouyinUserInfo<'_>) {
        self.user_id = super::metadata::canonical_user_id(user.id_str);
        let sec_uid = user.sec_uid.trim();
        self.sec_rid = (!sec_uid.is_empty()).then(|| sec_uid.to_string());
        self.cached_user = Some(CachedUser::from_user_info(user));
    }

    fn request(&self, method: reqwest::Method, url: &str) -> RequestBuilder {
        if self.cookies.is_empty() {
            return self.config.extractor.request(method, url);
        }

        let cookie_string = self
            .cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ");
        self.config
            .extractor
            .request_with_cookie(method, url, &cookie_string)
    }

    fn get_a_bogus_params(&self, params: &HashMap<&str, &str>, user_agent: &str) -> String {
        let query = encode_sorted_query(params);
        debug!(
            parameter_count = params.len(),
            "Signing Douyin request parameters"
        );
        let mut abogus = ABogus::new(None, Some(user_agent), None);
        let (_, token, _, _) = abogus.generate_abogus(&query, "");
        append_encoded_a_bogus(&query, &token)
    }

    async fn get_pc_response(&mut self) -> Result<String, ExtractorError> {
        let mut params = get_common_params();
        params.insert("web_rid", &self.web_rid);
        params.insert("cookie_enabled", "true");
        let abogus = self.get_a_bogus_params(&params, DEFAULT_UA);
        let url = format!("{}?{abogus}", self.endpoints.enter_url);
        debug!("Prepared Douyin API request");

        let response =
            ExtractorError::check_response(self.request(reqwest::Method::GET, &url).send().await?)?;

        self.read_response_body(response, "PC").await
    }

    async fn get_user_room_response(&mut self) -> Result<String, ExtractorError> {
        // `info_by_user` requires the web gateway `aid=6383`; `aid=1128` returns an empty body.
        let mut query = vec![("aid", "6383"), ("device_platform", "web")];
        if let Some(user_id) = self.user_id.as_deref() {
            query.push(("user_id", user_id));
        } else if let Some(sec_uid) = self.sec_rid.as_deref() {
            query.push(("sec_user_id", sec_uid));
        } else {
            return Err(ExtractorError::ValidationError(
                "Missing user_id and sec_user_id".to_string(),
            ));
        }

        debug!("Prepared Douyin info_by_user API request");
        let response = ExtractorError::check_response(
            self.request(reqwest::Method::GET, &self.endpoints.info_by_user_url)
                .query(&query)
                .send()
                .await?,
        )?;

        self.read_response_body(response, "user room").await
    }

    async fn get_app_response(&mut self) -> Result<String, ExtractorError> {
        let room_id = self
            .id_str
            .as_deref()
            .ok_or_else(|| ExtractorError::ValidationError("Missing room_id".to_string()))?;
        let sec_rid = self
            .sec_rid
            .as_deref()
            .ok_or_else(|| ExtractorError::ValidationError("Missing sec_user_id".to_string()))?;
        let mut params = HashMap::new();
        params.insert("room_id", room_id);
        params.insert("sec_user_id", sec_rid);
        params.insert("type_id", "0");
        params.insert("live_id", "1");
        params.insert("version_code", "99.99.99");
        params.insert("app_id", "1128");
        params.insert("aid", "6383");

        let verify_fp = gen_verify_fp();
        params.insert("verifyFp", verify_fp.as_str());

        let abogus = self.get_a_bogus_params(&params, DEFAULT_MOBILE_UA);

        let url = format!("{}?{abogus}", self.endpoints.reflow_url);
        debug!("Prepared Douyin API request");

        // Build request directly so `platform_params` do not alter signed query params.
        let mut builder = self
            .config
            .extractor
            .client
            .request(reqwest::Method::GET, &url)
            .header(reqwest::header::REFERER, LIVE_DOUYIN_URL)
            .header(reqwest::header::ORIGIN, LIVE_DOUYIN_URL)
            .header(reqwest::header::USER_AGENT, DEFAULT_MOBILE_UA);

        if !self.cookies.is_empty() {
            let cookie_string = self
                .cookies
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join("; ");
            if let Ok(mut val) = reqwest::header::HeaderValue::from_str(&cookie_string) {
                val.set_sensitive(true);
                builder = builder.header(reqwest::header::COOKIE, val);
            }
        }
        debug!("Prepared Douyin request headers");
        let response = ExtractorError::check_response(builder.send().await?)?;

        self.read_response_body(response, "APP").await
    }

    async fn read_response_body(
        &mut self,
        response: reqwest::Response,
        api_label: &str,
    ) -> Result<String, ExtractorError> {
        let has_verify_challenge = ["bdturing-verify", "x-vc-bdturing-parameters"]
            .into_iter()
            .any(|name| {
                response
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| !value.trim().is_empty())
            });
        self.parse_and_store_cookies(response.headers());

        let body = response.text().await.map_err(ExtractorError::from)?;
        if has_verify_challenge {
            debug!(
                api = api_label,
                response_bytes = body.len(),
                "Douyin verification challenge triggered"
            );
            return Err(ExtractorError::ValidationError(format!(
                "Verification challenge triggered by Douyin {api_label} API"
            )));
        }
        Ok(body)
    }

    fn parse_and_store_cookies(&mut self, headers: &reqwest::header::HeaderMap) {
        for value in headers.get_all("set-cookie").iter() {
            if let Ok(cookie_str) = value.to_str()
                && let Some(cookie_part) = cookie_str.split(';').next()
                && let Some((name, value)) = cookie_part.split_once('=')
            {
                let name = name.trim();
                let value = value.trim();
                if name.is_empty() || value.is_empty() {
                    continue;
                }
                self.cookies.insert(name.to_owned(), value.to_owned());
            }
        }
    }

    async fn ensure_all_requirements(&mut self) -> Result<(), ExtractorError> {
        self.ensure_ttwid().await?;
        self.ensure_odin_ttid();
        Ok(())
    }

    pub(super) async fn ensure_ttwid(&mut self) -> Result<(), ExtractorError> {
        if self.cookies.contains_key("ttwid") {
            return Ok(());
        }

        if let Some(ttwid) = &self.config.ttwid {
            self.cookies.insert("ttwid".to_string(), ttwid.clone());
            return Ok(());
        }

        let ttwid = match self.config.ttwid_management_mode {
            TtwidManagementMode::Global => {
                GlobalTtwidManager::ensure_global_ttwid_from(
                    &self.config.extractor.client,
                    &self.endpoints.ttwid_register_url,
                )
                .await?
            }
            TtwidManagementMode::PerExtractor => {
                fetch_ttwid_from(
                    &self.config.extractor.client,
                    &self.endpoints.ttwid_register_url,
                )
                .await?
            }
        };
        self.auto_fetched_ttwid = Some(ttwid.clone());
        self.cookies.insert("ttwid".to_string(), ttwid);
        Ok(())
    }

    fn has_auth_cookies(&self) -> bool {
        [
            "sessionid",
            "sessionid_ss",
            "sid_tt",
            "sid_guard",
            "uid_tt",
            "uid_tt_ss",
        ]
        .iter()
        .any(|name| self.cookies.contains_key(*name))
    }

    /// Rotates an auto-fetched anonymous `ttwid` once when `web/enter` lands in Douyin's
    /// 720p `_hd.` downgrade bucket, returning the upgraded `MediaInfo` if the retry succeeds.
    async fn retry_pc_after_degraded_ttwid(&mut self) -> Option<MediaInfo> {
        if self.has_auth_cookies() {
            return None;
        }
        let stale_ttwid = self.auto_fetched_ttwid.take()?;
        let refreshed = match self.config.ttwid_management_mode {
            TtwidManagementMode::Global => {
                GlobalTtwidManager::refresh_global_ttwid_if_matches(
                    &self.config.extractor.client,
                    &self.endpoints.ttwid_register_url,
                    &stale_ttwid,
                )
                .await
            }
            TtwidManagementMode::PerExtractor => fetch_ttwid_from(
                &self.config.extractor.client,
                &self.endpoints.ttwid_register_url,
            )
            .await
            .map(Some),
        };
        let fresh_ttwid = match refreshed {
            Ok(Some(ttwid)) if !ttwid.is_empty() && ttwid != stale_ttwid => ttwid,
            Ok(_) => return None,
            Err(err) => {
                debug!(
                    category = err.category(),
                    "Failed to refresh degraded Douyin ttwid; keeping base streams"
                );
                return None;
            }
        };

        debug!("Detected degraded web/enter ttwid bucket; retrying once with refreshed ttwid");
        // Reset per-request cookies so any cookies set by the degraded response do not carry over.
        self.cookies = self.config.extractor.cookies.clone();
        self.cookies.insert("ttwid".to_string(), fresh_ttwid);
        self.ensure_odin_ttid();
        let retry_body = match self.get_pc_response().await {
            Ok(body) => body,
            Err(err) => {
                debug!(
                    category = err.category(),
                    "Degraded ttwid retry request failed; keeping base streams"
                );
                return None;
            }
        };
        match self.parse_pc_outcome(&retry_body) {
            Ok(PcOutcome::MediaInfo(retry_info))
                if retry_info.is_live
                    && !retry_info.streams.is_empty()
                    && is_upgraded_web_enter_streams(&retry_info.streams) =>
            {
                Some(*retry_info)
            }
            _ => None,
        }
    }

    fn ensure_odin_ttid(&mut self) {
        if self.cookies.contains_key("odin_ttid") {
            return;
        }
        let odin_ttid = generate_odin_ttid();
        self.cookies.insert("odin_ttid".to_string(), odin_ttid);
    }

    #[cfg(test)]
    pub(super) fn parse_pc_response(&mut self, body: &str) -> Result<MediaInfo, ExtractorError> {
        match self.parse_pc_outcome(body)? {
            PcOutcome::MediaInfo(info) => Ok(*info),
            PcOutcome::FallbackUserRoom | PcOutcome::FallbackReflow => Err(
                ExtractorError::ValidationError("No room data available".to_string()),
            ),
        }
    }

    fn parse_pc_outcome(&mut self, body: &str) -> Result<PcOutcome, ExtractorError> {
        if body.is_empty() {
            return Err(ExtractorError::ValidationError(
                "Empty response from API".to_string(),
            ));
        }

        let trimmed = body.trim_start();
        if trimmed.starts_with("<!") || trimmed.starts_with("<html") {
            debug!(
                response_bytes = body.len(),
                "Received HTML instead of Douyin JSON"
            );
            return Err(ExtractorError::ValidationError(
                "Received HTML error page instead of JSON - API may be rate limiting or blocking requests".to_string(),
            ));
        }

        let response: DouyinPcResponse = match serde_json::from_str(body) {
            Ok(resp) => resp,
            Err(e) => {
                debug!(category = ?e.classify(), response_bytes = body.len(), "Failed to parse Douyin JSON response");
                return Err(ExtractorError::JsonError(e));
            }
        };

        if response.is_success()
            && let Some(user) = response
                .data
                .user
                .as_ref()
                .filter(|user| !user.is_cancelled())
        {
            self.platform_metadata = super::metadata::metadata(&self.web_rid, user.id_str);
        }

        if let Some(prompts) = &response.data.prompts
            && is_offline_prompt(prompts)
        {
            debug!(prompts = %prompts, "Douyin refused the room");
            let title = response
                .data
                .data
                .as_ref()
                .and_then(|d| d.first())
                .map(|d| d.title.as_str())
                .unwrap_or("");

            let user = response.data.user.as_ref();
            let artist = user
                .map(|u| u.nickname.as_str())
                .unwrap_or("Douyin Streamer");

            let cover_url = response
                .data
                .data
                .as_ref()
                .and_then(|d| d.first())
                .and_then(|d| d.cover.as_ref())
                .and_then(|cover| cover.url_list.first())
                .map(|url| url.to_string());
            let avatar_url = user.and_then(|u| first_avatar_url(u.avatar_thumb.as_ref()));

            return Ok(PcOutcome::MediaInfo(Box::new(refused(
                prompts,
                self.create_offline_media_info(title, artist, cover_url, avatar_url),
            ))));
        }

        self.validate_response(&response)?;

        let user = response.data.user.as_ref().ok_or_else(|| {
            ExtractorError::ValidationError("User data not available".to_string())
        })?;
        self.id_str = normalize_room_id(response.data.enter_room_id);
        self.category = response.data.category();
        self.record_user_info(user);

        let room = response.data.data.as_ref().and_then(|data| data.first());
        if response.data.is_app_only() && room.is_none_or(|room| room.stream_url.is_none()) {
            return Ok(PcOutcome::FallbackUserRoom);
        }

        let Some(data) = room else {
            if response.data.is_web_offline() {
                let (artist, avatar_url) = streamer_identity(Some(user), None);
                let artist = artist.unwrap_or("Douyin Streamer");
                return Ok(PcOutcome::MediaInfo(Box::new(
                    self.create_offline_media_info("", artist, None, avatar_url),
                )));
            }
            return Ok(if self.can_query_reflow() {
                PcOutcome::FallbackReflow
            } else {
                PcOutcome::FallbackUserRoom
            });
        };

        Ok(PcOutcome::MediaInfo(Box::new(
            self.build_media_info(data, Some(user))?,
        )))
    }

    pub(super) fn parse_user_room_response(
        &mut self,
        body: &str,
    ) -> Result<MediaInfo, ExtractorError> {
        if body.is_empty() {
            return Err(ExtractorError::ValidationError(
                "Empty response from user room API".to_string(),
            ));
        }

        let trimmed = body.trim_start();
        if trimmed.starts_with("<!") || trimmed.starts_with("<html") {
            debug!(
                response_bytes = body.len(),
                "Received HTML instead of Douyin user room JSON"
            );
            return Err(ExtractorError::ValidationError(
                "Received HTML error page from user room API".to_string(),
            ));
        }

        let envelope: DouyinUserRoomEnvelope = match serde_json::from_str(body) {
            Ok(resp) => resp,
            Err(e) => {
                debug!(
                    category = ?e.classify(),
                    response_bytes = body.len(),
                    "Failed to parse Douyin user room JSON envelope"
                );
                return Err(ExtractorError::JsonError(e));
            }
        };

        if let Some(prompts) = envelope.data.as_ref().and_then(|d| d.prompts.as_deref()) {
            if is_offline_prompt(prompts) {
                debug!(prompts = %prompts, "Douyin refused the room");
                return Ok(refused(prompts, self.offline_from_cached_user()));
            }
            return Err(ExtractorError::ValidationError(format!(
                "API error: {prompts}"
            )));
        }

        if !envelope.is_success() {
            let msg = envelope
                .data
                .as_ref()
                .and_then(|d| d.message.as_deref())
                .unwrap_or("Unknown error");
            return Err(ExtractorError::ValidationError(format!("API error: {msg}")));
        }

        let Some(probe) = envelope.data.as_ref() else {
            return Err(ExtractorError::ValidationError(
                "Missing data in user room API response".to_string(),
            ));
        };

        if probe.is_empty {
            return Ok(self.offline_from_cached_user());
        }

        let response: DouyinUserRoomResponse = match serde_json::from_str(body) {
            Ok(resp) => resp,
            Err(e) => {
                debug!(
                    category = ?e.classify(),
                    response_bytes = body.len(),
                    "Failed to parse Douyin user room JSON response"
                );
                return Err(ExtractorError::JsonError(e));
            }
        };

        self.build_media_info(&response.data, None)
    }

    pub(super) fn parse_app_response(&mut self, body: &str) -> Result<MediaInfo, ExtractorError> {
        if body.is_empty() {
            return Err(ExtractorError::ValidationError(
                "Empty response from APP API".to_string(),
            ));
        }

        let trimmed = body.trim_start();
        if trimmed.starts_with("<!") || trimmed.starts_with("<html") {
            debug!(
                response_bytes = body.len(),
                "Received HTML instead of Douyin APP JSON"
            );
            return Err(ExtractorError::ValidationError(
                "Received HTML error page from APP API".to_string(),
            ));
        }

        let response: DouyinAppResponse = match serde_json::from_str(body) {
            Ok(resp) => resp,
            Err(e) => {
                debug!(category = ?e.classify(), response_bytes = body.len(), "Failed to parse Douyin APP JSON response");
                return Err(ExtractorError::JsonError(e));
            }
        };
        if let Some(prompts) = &response.data.prompts {
            if is_offline_prompt(prompts) {
                debug!(prompts = %prompts, "Douyin refused the room");
                let user = response.data.user.as_ref();
                let title = response
                    .data
                    .room
                    .as_ref()
                    .map(|r| r.title.as_str())
                    .unwrap_or("");
                let (artist, avatar_url) = streamer_identity(user, response.data.room.as_ref());
                let artist = artist.unwrap_or("Douyin Streamer");
                let cover_url = response
                    .data
                    .room
                    .as_ref()
                    .and_then(|r| r.cover.as_ref())
                    .and_then(|cover| cover.url_list.first())
                    .map(|url| url.to_string());

                return Ok(refused(
                    prompts,
                    self.create_offline_media_info(title, artist, cover_url, avatar_url),
                ));
            }

            return Err(ExtractorError::ValidationError(format!(
                "API error: {prompts}",
            )));
        }

        if let Some(user) = &response.data.user {
            if user.is_cancelled() {
                return Err(ExtractorError::StreamerNotFound);
            }
        } else {
            let msg = response
                .data
                .message
                .as_ref()
                .unwrap_or(&Cow::Borrowed("Unknown error"));
            return Err(ExtractorError::ValidationError(format!("API error: {msg}")));
        }

        let data = &response.data.room;
        let user = response.data.user.as_ref().ok_or_else(|| {
            ExtractorError::ValidationError("User data not available".to_string())
        })?;

        self.build_media_info(
            data.as_ref().ok_or_else(|| {
                ExtractorError::ValidationError("Room data not available".to_string())
            })?,
            Some(user),
        )
    }

    fn validate_response(&self, response: &DouyinPcResponse) -> Result<(), ExtractorError> {
        if let Some(prompts) = &response.data.prompts {
            return Err(ExtractorError::ValidationError(format!(
                "API error: {prompts}"
            )));
        }
        if let Some(user) = &response.data.user {
            if user.is_cancelled() {
                return Err(ExtractorError::StreamerNotFound);
            }
        } else {
            let msg = response.data.message.as_deref().unwrap_or("Unknown error");
            return Err(ExtractorError::ValidationError(format!("API error: {msg}")));
        }
        Ok(())
    }

    fn build_media_info(
        &self,
        data: &DouyinPcData,
        user: Option<&DouyinUserInfo>,
    ) -> Result<MediaInfo, ExtractorError> {
        // Reflow and info_by_user rooms can keep status=2 and playable streams after the
        // broadcast ends or while serving a replay, so `status` alone does not mean live.
        let is_live = data.status == 2 && !data.has_ended() && data.is_replay != Some(true);

        let title = &data.title;
        let (artist, avatar_url) = match user {
            Some(user) => streamer_identity(Some(user), Some(data)),
            None => cached_or_owner_identity(self.cached_user.as_ref(), Some(data)),
        };
        let artist = artist.unwrap_or_default();
        let cover_url = data
            .cover
            .as_ref()
            .and_then(|cover| cover.url_list.first())
            .map(|url| url.to_string());

        if !is_live {
            return Ok(self.create_offline_media_info(title, artist, cover_url, avatar_url));
        }

        if self.config.skip_interactive_games && data.is_interactive_game_stream() {
            debug!("Skipping interactive game stream for room: {}", data.id_str);
            return Ok(self.create_offline_media_info(title, artist, cover_url, avatar_url));
        }

        let stream_url = data
            .stream_url
            .as_ref()
            .ok_or_else(|| ExtractorError::ValidationError("Stream is not live".to_string()))?;
        let mut streams = extract_streams(self.config, stream_url)?;
        let had_streams = !streams.is_empty();
        streams.retain(|stream| !stream.url.is_empty());
        if had_streams && streams.is_empty() {
            return Ok(self.create_offline_media_info(title, artist, cover_url, avatar_url));
        }
        let mut extras = FxHashMap::default();
        if let Some(id) = normalize_room_id(Some(data.id_str)).or_else(|| self.id_str.clone()) {
            extras.insert("id_str".to_string(), id);
        }

        let mut info = MediaInfo::new(
            self.config.extractor.url.clone(),
            title.to_string(),
            artist.to_string(),
            cover_url,
            avatar_url,
            is_live,
            streams,
            Some(self.config.extractor.get_platform_headers_map()),
            Some(extras),
        );
        info.category = self.category.clone();
        info.live_start_time = data.start_time();
        info.viewer_count = data.viewer_count();
        info.platform_metadata = self.platform_metadata.clone();
        Ok(info)
    }

    fn offline_from_cached_user(&self) -> MediaInfo {
        let artist = self
            .cached_user
            .as_ref()
            .map(|user| user.nickname.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Douyin Streamer");
        let avatar_url = self
            .cached_user
            .as_ref()
            .and_then(|user| user.avatar_url.clone());
        self.create_offline_media_info("", artist, None, avatar_url)
    }

    fn create_offline_media_info(
        &self,
        title: &str,
        artist: &str,
        cover_url: Option<String>,
        avatar_url: Option<String>,
    ) -> MediaInfo {
        let mut info = MediaInfo::new(
            self.config.extractor.url.clone(),
            title.to_string(),
            artist.to_string(),
            cover_url,
            avatar_url,
            false,
            Vec::new(),
            None,
            None,
        );
        info.platform_metadata = self.platform_metadata.clone();
        info
    }
}

/// Whether the prompt that replaces a room says there is nothing to watch, as
/// opposed to a failed request.
fn is_offline_prompt(prompts: &str) -> bool {
    prompts.contains("直播已结束") || is_restricted_prompt(prompts)
}

/// "You are not among the viewers the streamer allowed": a private room, seen
/// by a guest or by an account that was not let in.
fn is_restricted_prompt(prompts: &str) -> bool {
    prompts.contains("你不在主播设置的可见范围内")
}

/// The result for a room replaced by an offline prompt.
fn refused(prompts: &str, info: MediaInfo) -> MediaInfo {
    if is_restricted_prompt(prompts) {
        restricted(info)
    } else {
        info
    }
}

fn restricted(mut info: MediaInfo) -> MediaInfo {
    info.unrecordable = Some(UnrecordableInfo::new(
        UnrecordableReason::PermissionRestricted,
        None,
    ));
    info
}

fn normalize_room_id(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != "0")
        .map(ToOwned::to_owned)
}

fn first_avatar_url(avatar: Option<&DouyinAvatarThumb<'_>>) -> Option<String> {
    avatar
        .and_then(|avatar| avatar.url_list.first())
        .filter(|url| !url.is_empty())
        .map(|url| url.to_string())
}

/// Returns the streamer's name and avatar URL, preferring `primary_name` / `primary_avatar`
/// when non-empty and otherwise falling back to `room.owner`.
fn resolve_identity<'d>(
    primary_name: Option<&'d str>,
    primary_avatar: Option<String>,
    room: Option<&'d DouyinPcData<'_>>,
) -> (Option<&'d str>, Option<String>) {
    let owner = room.and_then(|room| room.owner.as_ref());
    let name = primary_name.filter(|name| !name.is_empty()).or_else(|| {
        owner
            .and_then(|owner| owner.nickname.as_deref())
            .filter(|name| !name.is_empty())
    });
    let avatar = primary_avatar
        .or_else(|| first_avatar_url(owner.and_then(|owner| owner.avatar_thumb.as_ref())));
    (name, avatar)
}

/// Returns the streamer's name and avatar URL, taking each from `user` when it is set
/// and otherwise from the room owner.
fn streamer_identity<'d>(
    user: Option<&'d DouyinUserInfo<'_>>,
    room: Option<&'d DouyinPcData<'_>>,
) -> (Option<&'d str>, Option<String>) {
    resolve_identity(
        user.map(|user| user.nickname.as_str()),
        first_avatar_url(user.and_then(|user| user.avatar_thumb.as_ref())),
        room,
    )
}

/// Returns the streamer's name and avatar URL from cached `web/enter` user info,
/// falling back to `room.owner` when a field is absent.
fn cached_or_owner_identity<'d>(
    cached: Option<&'d CachedUser>,
    room: Option<&'d DouyinPcData<'_>>,
) -> (Option<&'d str>, Option<String>) {
    resolve_identity(
        cached.map(|user| user.nickname.as_str()),
        cached.and_then(|user| user.avatar_url.clone()),
        room,
    )
}

fn url_path_is_hd_variant(url: &str) -> bool {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let Some(slash) = after_scheme.find('/') else {
        return false;
    };
    let path = after_scheme[slash..].split(['?', '#']).next().unwrap_or("");
    path.contains("_hd.") || path.contains("_hd/")
}

struct WebEnterStreamClassification {
    has_degraded_origin: bool,
    has_healthy_origin: bool,
    has_high_tier: bool,
}

fn classify_web_enter_streams(streams: &[StreamInfo]) -> WebEnterStreamClassification {
    let mut has_degraded_origin = false;
    let mut has_healthy_origin = false;
    let mut has_high_tier = false;

    for stream in streams {
        let Some(sdk_key) = stream
            .extras
            .as_ref()
            .and_then(|e| e.get("sdk_key"))
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        if sdk_key == "origin" && !stream.is_audio_only {
            if url_path_is_hd_variant(&stream.url) {
                has_degraded_origin = true;
            } else {
                has_healthy_origin = true;
            }
        } else if matches!(sdk_key, "uhd" | "xuhd") {
            has_high_tier = true;
        }
    }

    WebEnterStreamClassification {
        has_degraded_origin,
        has_healthy_origin,
        has_high_tier,
    }
}

/// Detects Douyin's anonymous `web/enter` 720p downgrade bucket: all `origin` video
/// streams are `_hd.`/`_hd/` variants and `uhd`/`xuhd` tiers are omitted.
fn is_degraded_web_enter_streams(streams: &[StreamInfo]) -> bool {
    let class = classify_web_enter_streams(streams);
    class.has_degraded_origin && !class.has_healthy_origin && !class.has_high_tier
}

/// Returns `true` only when a retry actually obtained an upgraded video tier
/// (`uhd`/`xuhd` or a non-degraded `origin` video stream), preventing silent downgrades
/// to `sd`/`ld`/`ao`.
fn is_upgraded_web_enter_streams(streams: &[StreamInfo]) -> bool {
    let class = classify_web_enter_streams(streams);
    class.has_high_tier || class.has_healthy_origin
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::formats::{MediaFormat, StreamFormat};
    use serde_json::json;

    fn make_stream(sdk_key: &str, url: &str) -> StreamInfo {
        StreamInfo::builder(url, StreamFormat::Flv, MediaFormat::Flv)
            .extras(json!({"sdk_key": sdk_key}))
            .is_audio_only(sdk_key == "ao")
            .build()
    }

    #[test]
    fn degraded_and_upgraded_stream_classification_handles_path_hls_and_tier_boundaries() {
        // Degraded FLV and HLS directory variants without uhd/xuhd.
        assert!(is_degraded_web_enter_streams(&[make_stream(
            "origin",
            "https://pull-flv.example.com/third/stream-1_hd.flv?expire=1"
        )]));
        assert!(is_degraded_web_enter_streams(&[make_stream(
            "origin",
            "https://pull-hls.example.com/third/stream-1_hd/index.m3u8"
        )]));

        // Not degraded: uhd present, _or4 origin, healthy primary + _hd backup, or _hd in host/query.
        assert!(!is_degraded_web_enter_streams(&[
            make_stream("origin", "https://pull-flv.example.com/stream_hd.flv"),
            make_stream("uhd", "https://pull-flv.example.com/stream_uhd.flv"),
        ]));
        assert!(!is_degraded_web_enter_streams(&[make_stream(
            "origin",
            "https://pull-flv.example.com/stream_or4.flv"
        )]));
        assert!(!is_degraded_web_enter_streams(&[
            make_stream("origin", "https://pull-flv.example.com/stream.flv"),
            make_stream("origin", "https://pull-flv-bak.example.com/stream_hd.flv"),
        ]));
        assert!(!is_degraded_web_enter_streams(&[make_stream(
            "origin",
            "https://cdn_hd.example.com/stream.flv?tag=_hd.1"
        )]));

        // Retry acceptance requires uhd/xuhd or non-degraded origin (rejects sd/ao-only downgrades).
        assert!(!is_upgraded_web_enter_streams(&[
            make_stream("sd", "https://pull-flv.example.com/stream_sd.flv"),
            make_stream("ao", "https://pull-flv.example.com/stream.flv?only_audio=1"),
        ]));
        assert!(is_upgraded_web_enter_streams(&[make_stream(
            "origin",
            "https://pull-flv.example.com/stream_or4.flv"
        )]));
        assert!(is_upgraded_web_enter_streams(&[make_stream(
            "uhd",
            "https://pull-flv.example.com/stream_uhd.flv"
        )]));
    }
}
