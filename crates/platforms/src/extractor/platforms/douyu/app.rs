use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::{RequestBuilder, header};
use serde::Deserialize;
use serde_json::json;
use tracing::debug;

use crate::{
    extractor::{
        error::ExtractorError,
        platform_configs::DouyuCodec,
        utils::{category_names, extras_get_u64},
    },
    media::{MediaFormat, MediaInfo, StreamFormat, StreamInfo, media_info::start_time_from_unix},
};

use super::{
    app_sign::{self, Params},
    builder::Douyu,
    models::{deserialize_bool_or_int, deserialize_optional_string, deserialize_string_or_any},
    stream_url::{
        StreamUrlSource, apply_ws_expire_override, maybe_build_huos_url, select_stream_url,
        validate_stream_url,
    },
};

#[derive(Debug, Deserialize)]
struct AppResponse {
    error: i32,
    // Parse data only after checking the error: offline responses use "".
    #[serde(default)]
    data: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct AppPlayData {
    #[serde(default)]
    rtmp_cdn: String,
    #[serde(default)]
    rtmp_url: String,
    #[serde(default)]
    rtmp_live: String,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    player_1: Option<String>,
    #[serde(default)]
    rate: Option<u64>,
    #[serde(default, rename = "cdnsWithName")]
    cdns: Vec<AppCdn>,
    #[serde(default, rename = "rateSetting", alias = "multirates")]
    rates: Vec<AppRate>,
    #[serde(default, deserialize_with = "deserialize_bool_or_int")]
    is_mixed: bool,
    #[serde(default, deserialize_with = "deserialize_string_or_any")]
    mixed_url: String,
    #[serde(default, deserialize_with = "deserialize_string_or_any")]
    mixed_live: String,
}

#[derive(Debug, Deserialize)]
struct AppCdn {
    cdn: String,
}

#[derive(Debug, Deserialize)]
struct AppRate {
    name: String,
    rate: u64,
    #[serde(default)]
    bit: u64,
}

impl AppResponse {
    fn into_data(self) -> Result<AppPlayData, ExtractorError> {
        match self.error {
            0 => Ok(serde_json::from_value(self.data)?),
            -5..=-3 => Err(ExtractorError::NoStreamsFound),
            126 => Err(ExtractorError::RegionLockedContent),
            -9 => Err(ExtractorError::ValidationError(
                "Douyu app clock skew (error -9)".into(),
            )),
            code => Err(ExtractorError::ValidationError(format!(
                "Douyu app playback error {code}"
            ))),
        }
    }
}

fn app_cdn(cdn: &str) -> &str {
    cdn.strip_suffix("-h5").unwrap_or(cdn)
}

impl Douyu {
    async fn app_request(
        &self,
        rid: u64,
        cdn: &str,
        rate: u64,
        timestamp: u64,
    ) -> Result<RequestBuilder, ExtractorError> {
        let device = self
            .app_device
            .as_ref()
            .map_err(|error| ExtractorError::ValidationError(error.clone()))?;
        let identity = device.identity(&self.extractor.client).await?;
        let token = self.app_token();
        let mut params: Params = [
            ("txdw", "0"),
            ("cdn", app_cdn(cdn)),
            ("token", token.as_str()),
            (
                "hevc",
                if self.codec == DouyuCodec::Hevc {
                    "1"
                } else {
                    "0"
                },
            ),
            ("ilow", "0"),
            ("iar", "0"),
            ("net", "WIFI"),
            ("device", identity.query_device.as_str()),
        ]
        .into_iter()
        .map(|(key, value)| (key.into(), value.into()))
        .collect();
        params.insert("rate".into(), rate.to_string());
        let auth = app_sign::sign(rid, &identity.did, timestamp, &mut params);
        let cookie = if self.signed_in() {
            self.douyucdn_cookie(&identity.did)?
        } else {
            identity.cookie.clone()
        };
        Ok(self
            .extractor
            .client
            .get(format!(
                "https://playclient.douyucdn.cn/lapi/live/appGetPlayer/stream/{rid}"
            ))
            .query(&params)
            .header("User-Device", identity.user_device.clone())
            .header("aid", "android1")
            .header("channel", "447")
            .header(header::USER_AGENT, identity.user_agent.clone())
            .header("time", timestamp.to_string())
            .header("auth", auth)
            .header(header::COOKIE, cookie))
    }

    /// The app's login `token` parameter, which is what lets Douyu serve the
    /// qualities it reserves for logged-in viewers; the session cookies alone do
    /// not. The app joins `uid_biz_short-token_client-type_long-token-id`, and a
    /// main-site login carries the same fields as `acf_uid`, `acf_biz`,
    /// `acf_stk`, `acf_ct`, and `acf_ltkid`. Without all of them the token is
    /// empty, as the signed-out app sends it.
    fn app_token(&self) -> String {
        if !self.signed_in() {
            return String::new();
        }
        let cookies = &self.extractor.cookies;
        ["acf_uid", "acf_biz", "acf_stk", "acf_ct", "acf_ltkid"]
            .into_iter()
            .map(|name| {
                cookies
                    .get(name)
                    .map(String::as_str)
                    .filter(|value| !value.is_empty())
            })
            .collect::<Option<Vec<_>>>()
            .map(|fields| fields.join("_"))
            .unwrap_or_default()
    }

    async fn get_app_play_info(
        &self,
        rid: u64,
        cdn: &str,
        rate: u64,
    ) -> Result<AppPlayData, ExtractorError> {
        let mut server_time = None;
        for attempt in 0..self.request_retries {
            let timestamp = server_time.unwrap_or(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|e| {
                        ExtractorError::ValidationError(format!("Invalid system time: {e}"))
                    })?
                    .as_secs(),
            );
            let result = async {
                let response = self
                    .app_request(rid, cdn, rate, timestamp)
                    .await?
                    .send()
                    .await?
                    .error_for_status()?;
                let date = response
                    .headers()
                    .get(header::DATE)
                    .and_then(|date| date.to_str().ok())
                    .and_then(|date| {
                        jiff::fmt::rfc2822::DateTimeParser::new()
                            .parse_timestamp(date)
                            .ok()
                    })
                    .and_then(|date| u64::try_from(date.as_second()).ok());
                let response: AppResponse = response.json().await?;
                if response.error == -9 {
                    server_time = date;
                }
                response.into_data()
            }
            .await;
            match result {
                Ok(data) => return Ok(data),
                Err(e @ (ExtractorError::NoStreamsFound | ExtractorError::RegionLockedContent)) => {
                    return Err(e);
                }
                Err(e) if attempt + 1 == self.request_retries => return Err(e),
                Err(_) => debug!(
                    rid,
                    attempt = attempt + 1,
                    "Retrying Douyu app playback request"
                ),
            }
        }
        Err(ExtractorError::ValidationError(
            "Douyu app request retries must be positive".into(),
        ))
    }

    pub(super) async fn extract_app(&self) -> Result<MediaInfo, ExtractorError> {
        let url_rid = self.get_real_room_id(&self.extractor.url).await?;
        let room = match self.get_betard_room_info(url_rid).await {
            Ok(info) => info.room,
            Err(err) if Self::is_betard_html_unavailable(&err) => {
                // Numeric vanity/short room IDs (e.g. 6657 -> 6979222) return an HTML
                // unavailable page from betard; resolve the authoritative ID via m.douyu.com.
                match self.resolve_mobile_room_id(&self.extractor.url).await {
                    Ok(real_rid) if real_rid != url_rid => {
                        self.get_betard_room_info(real_rid).await?.room
                    }
                    _ => return Err(err),
                }
            }
            Err(err) => return Err(err),
        };
        let mut is_live = room.show_status == 1 && room.video_loop == 0;
        if is_live && self.disable_interactive_game {
            match self.has_interactive_game(room.room_id).await {
                Ok(true) => is_live = false,
                Ok(false) => {}
                Err(e) => debug!(
                    rid = room.room_id,
                    category = e.category(),
                    "Could not check Douyu interactive game status"
                ),
            }
        }
        let streams = if is_live {
            match self
                .get_app_play_info(room.room_id, &self.cdn, self.rate as u64)
                .await
            {
                Ok(data) => self.app_streams(room.room_id, &data).await?,
                Err(ExtractorError::NoStreamsFound) => {
                    is_live = false;
                    vec![]
                }
                Err(e) => return Err(e),
            }
        } else {
            vec![]
        };
        let mut info = self.create_media_info(
            &room.room_name,
            &room.owner_name,
            (!room.room_pic.is_empty()).then_some(room.room_pic),
            room.avatar.get_best(),
            is_live,
            streams,
            Some(room.room_id),
        );
        info.category = category_names([room.second_lvl_name.as_str()]);
        if is_live {
            info.live_start_time = room.show_time.and_then(start_time_from_unix);
        }
        Ok(info)
    }

    async fn app_streams(
        &self,
        rid: u64,
        data: &AppPlayData,
    ) -> Result<Vec<StreamInfo>, ExtractorError> {
        let preferred_cdn = app_cdn(&self.cdn);
        let mut cdns: Vec<&str> = data
            .cdns
            .iter()
            .map(|cdn| cdn.cdn.as_str())
            .filter(|cdn| !cdn.is_empty())
            .collect();
        if !cdns.contains(&preferred_cdn) {
            cdns.insert(0, preferred_cdn);
        }
        let fallback_rate = AppRate {
            name: format!("Rate {}", self.rate),
            rate: self.rate as u64,
            bit: 0,
        };
        let mut rates: Vec<&AppRate> = data.rates.iter().collect();
        if !rates.iter().any(|rate| rate.rate == self.rate as u64) {
            rates.insert(0, &fallback_rate);
        }
        let mut streams = Vec::new();
        for cdn in cdns {
            for rate in &rates {
                // Resolve only the selected candidate; dispatch can downgrade
                // rate/CDN/codec, so resolve_app_stream replaces its metadata.
                streams.push(StreamInfo::builder("", StreamFormat::Flv, MediaFormat::Flv)
                    .quality(&rate.name).bitrate(rate.bit)
                    .priority(if cdn == preferred_cdn && rate.rate == self.rate as u64 { 0 } else { 10 })
                    .codec(if self.codec == DouyuCodec::Hevc { "hevc,aac" } else { "avc,aac" })
                    .extras(json!({"api_mode":"app", "rid":rid.to_string(), "cdn":cdn, "rate":rate.rate.to_string()}))
                    .is_headers_needed(true).build());
            }
        }
        // This response already resolves the requested CDN/rate. Reuse it so
        // the normal extraction path needs only one signed playback request.
        // Other candidates remain deferred and are fetched only if selected.
        if let Some(preferred) = streams.iter_mut().find(|stream| stream.priority == 0) {
            self.apply_app_play_info(preferred, data, preferred_cdn)
                .await?;
        }
        Ok(streams)
    }

    pub(super) async fn resolve_app_stream(
        &self,
        stream: &mut StreamInfo,
    ) -> Result<(), ExtractorError> {
        let extras = stream.extras.as_ref();
        let rid = extras_get_u64(extras, "rid")
            .ok_or_else(|| ExtractorError::ValidationError("Missing Douyu room ID".into()))?;
        let rate = extras_get_u64(extras, "rate")
            .ok_or_else(|| ExtractorError::ValidationError("Missing Douyu rate".into()))?;
        let cdn = extras
            .and_then(|e| e["cdn"].as_str())
            .ok_or_else(|| ExtractorError::ValidationError("Missing Douyu CDN".into()))?
            .to_owned();
        let data = self.get_app_play_info(rid, &cdn, rate).await?;
        self.apply_app_play_info(stream, &data, &cdn).await
    }

    async fn apply_app_play_info(
        &self,
        stream: &mut StreamInfo,
        data: &AppPlayData,
        requested_cdn: &str,
    ) -> Result<(), ExtractorError> {
        let selected = select_stream_url(
            StreamUrlSource {
                is_mixed: data.is_mixed,
                mixed_url: &data.mixed_url,
                mixed_live: &data.mixed_live,
                player_1: data.player_1.as_deref(),
                rtmp_url: &data.rtmp_url,
                rtmp_live: &data.rtmp_live,
            },
            self.codec == DouyuCodec::Hevc,
            false,
        )?;
        validate_stream_url(&selected.url)?;

        let (resolved_url, huos_rewritten) = if self.should_build_huos_url(requested_cdn) {
            let device = self
                .app_device
                .as_ref()
                .map_err(|error| ExtractorError::ValidationError(error.clone()))?;
            let identity = device.identity(&self.extractor.client).await?;
            let cookie_header = self
                .douyucdn_cookie(&identity.did)
                .unwrap_or_else(|_| identity.cookie.clone());
            maybe_build_huos_url(&self.extractor.client, selected.url, &cookie_header).await
        } else {
            (selected.url, false)
        };

        let (final_url, fallback_url) = apply_ws_expire_override(resolved_url);
        let url = validate_stream_url(&final_url)?;

        stream.url = final_url;
        stream.fallback_urls = fallback_url.into_iter().collect();
        stream.codec = if selected.is_hevc {
            "hevc,aac"
        } else {
            "avc,aac"
        }
        .into();
        stream.is_audio_only = false;
        if url.path().to_ascii_lowercase().ends_with(".m3u8") {
            stream.stream_format = StreamFormat::Hls;
            stream.media_format = MediaFormat::Ts;
        } else {
            stream.stream_format = StreamFormat::Flv;
            stream.media_format = MediaFormat::Flv;
        }
        Self::apply_served_rate(
            stream,
            data.rate,
            data.rates
                .iter()
                .map(|rate| (rate.name.as_str(), rate.rate, rate.bit)),
        );
        if let Some(extras) = stream
            .extras
            .as_mut()
            .and_then(|extras| extras.as_object_mut())
        {
            if huos_rewritten {
                extras.insert("cdn".into(), json!("hs"));
            } else if !data.rtmp_cdn.is_empty() {
                extras.insert("cdn".into(), json!(data.rtmp_cdn));
            }
            if let Some(rate) = data.rate {
                extras.insert("rate".into(), json!(rate.to_string()));
            }
            extras.insert("is_h265".into(), json!(selected.is_hevc));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extractor::platform_extractor::PlatformExtractor;
    use base64::{Engine, engine::general_purpose::STANDARD};

    fn extractor(options: serde_json::Value) -> Douyu {
        Douyu::new(
            "https://www.douyu.com/100".into(),
            crate::extractor::default::default_client(),
            None,
            Some(options),
        )
    }

    fn data(extra: serde_json::Value) -> AppPlayData {
        let mut data = json!({
            "rtmp_url":"https://example.com/live/", "rtmp_live":"/avc.flv?token=abc&expire=0",
            "rtmp_cdn":"ws", "rate":3,
            "rateSetting":[{"name":"HD","rate":3,"bit":2000}],
            "cdnsWithName":[{"cdn":"ws"}]
        });
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(data).unwrap()
    }

    #[tokio::test]
    async fn signed_request_uses_preferences_and_consistent_device() {
        let douyu = Douyu::new(
            "https://www.douyu.com/100".into(),
            crate::extractor::default::default_client(),
            Some("acf_did=0123456789abcdef0123456789abcdef; secret=private".into()),
            Some(json!({"codec":"hevc", "device_name":"OnePlus 12", "os_version":"15"})),
        );
        let request = douyu
            .app_request(100, "tct-h5", 2, 1790312470)
            .await
            .unwrap()
            .build()
            .unwrap();
        let mut params: Params = request
            .url()
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(params["cdn"], "tct");
        assert_eq!(params["rate"], "2");
        assert_eq!(params["hevc"], "1");
        assert_eq!(params["device"], "OnePlus-12");
        assert_eq!(
            request.headers()[header::USER_AGENT],
            "android/8.2.2.0 (android 15; ; OnePlus+12)"
        );
        assert_eq!(request.headers()["time"], "1790312470");
        assert_eq!(
            request.headers()["Cookie"],
            "acf_did=0123456789abcdef0123456789abcdef"
        );
        assert_eq!(
            STANDARD
                .decode(request.headers()["User-Device"].as_bytes())
                .unwrap(),
            b"0123456789abcdef0123456789abcdef|v8.2.2.0"
        );
        assert_eq!(
            request.headers()["auth"],
            app_sign::sign(
                100,
                "0123456789abcdef0123456789abcdef",
                1790312470,
                &mut params
            )
        );
    }

    #[tokio::test]
    async fn a_signed_in_account_sends_its_session_on_app_play_requests() {
        let did = "b0123456789abcdefghijklmnopqrstu";
        let request = |cookies: String, options: serde_json::Value| async move {
            Douyu::new(
                "https://www.douyu.com/100".into(),
                crate::extractor::default::default_client(),
                Some(cookies),
                Some(options),
            )
            .app_request(100, "hw", 0, 1790312470)
            .await
            .unwrap()
            .build()
            .unwrap()
        };
        let token = |request: &reqwest::Request| {
            request
                .url()
                .query_pairs()
                .find(|(key, _)| key == "token")
                .map(|(_, value)| value.into_owned())
        };
        let signed_in = format!(
            "dy_did={did}; acf_did={did}; acf_uid=42; acf_auth=session; acf_nickname=n; LTP0=passport"
        );
        let built = request(signed_in.clone(), json!({})).await;
        assert_eq!(
            built.headers()[header::COOKIE],
            format!("acf_did={did}; dy_did={did}; acf_uid=42; acf_auth=session").as_str()
        );
        assert!(built.headers()[header::COOKIE].is_sensitive());
        assert_eq!(
            STANDARD
                .decode(built.headers()["User-Device"].as_bytes())
                .unwrap(),
            format!("{did}|v8.2.2.0").as_bytes()
        );
        // Without every token field the app request stays signed out.
        assert_eq!(token(&built).as_deref(), Some(""));

        let built = request(
            format!("{signed_in}; acf_biz=1; acf_stk=0123456789abcdef; acf_ct=0; acf_ltkid=77"),
            json!({}),
        )
        .await;
        assert_eq!(token(&built).as_deref(), Some("42_1_0123456789abcdef_0_77"));

        // `dy_did` goes along only when it is the device that signs.
        let other = "0123456789abcdef0123456789abcdef";
        let built = request(signed_in, json!({"device_id": other})).await;
        assert_eq!(
            built.headers()[header::COOKIE],
            format!("acf_did={other}; acf_uid=42; acf_auth=session").as_str()
        );

        // Without a session the request is the anonymous one.
        let built = request(
            format!(
                "dy_did={did}; acf_did={did}; acf_uid=42; acf_biz=1; acf_stk=s; acf_ct=0; acf_ltkid=7"
            ),
            json!({}),
        )
        .await;
        assert_eq!(
            built.headers()[header::COOKIE],
            format!("acf_did={did}").as_str()
        );
        assert_eq!(token(&built).as_deref(), Some(""));
    }

    #[tokio::test]
    async fn selects_hevc_mixed_ws_expire_and_falls_back_with_correct_metadata() {
        let douyu = extractor(json!({"codec":"hevc", "cdn":"hw-h5", "rate":0}));
        let data = data(json!({"player_1":"https://example.com/hevc.flv?token=x&expire=0"}));
        let mut stream = douyu.app_streams(100, &data).await.unwrap().remove(0);
        assert_eq!(stream.priority, 0);
        assert!(!stream.url.is_empty());
        assert_eq!(stream.codec, "hevc,aac");
        assert_eq!(stream.url, data.player_1.clone().unwrap());
        assert_eq!(stream.quality, "HD");
        assert_eq!(stream.extras.as_ref().unwrap()["cdn"], "ws");
        assert_eq!(stream.extras.as_ref().unwrap()["rate"], "3");

        // Mixed/PK stream wins over HEVC player_1 and reports AVC codec.
        let mixed = AppPlayData {
            is_mixed: true,
            mixed_url: "https://ws1a.douyucdn.cn/live/".into(),
            mixed_live: "/pk.flv?wsAuth=a&expire=300&fcdn=ws".into(),
            ..data
        };
        douyu
            .apply_app_play_info(&mut stream, &mixed, "hw")
            .await
            .unwrap();
        assert_eq!(stream.codec, "avc,aac");
        assert_eq!(
            stream.url,
            "https://ws1a.douyucdn.cn/live/pk.flv?wsAuth=a&expire=300&fcdn=ws&expire=0"
        );
        assert_eq!(
            stream.fallback_urls,
            vec!["https://ws1a.douyucdn.cn/live/pk.flv?wsAuth=a&expire=300&fcdn=ws"]
        );
        assert_eq!(stream.extras.as_ref().unwrap()["is_h265"], false);

        let fallback = AppPlayData {
            is_mixed: false,
            player_1: Some(String::new()),
            ..mixed
        };
        douyu
            .apply_app_play_info(&mut stream, &fallback, "hw")
            .await
            .unwrap();
        assert_eq!(stream.codec, "avc,aac");
        assert_eq!(
            stream.url,
            "https://example.com/live/avc.flv?token=abc&expire=0"
        );
        assert!(stream.fallback_urls.is_empty());
        assert_eq!(stream.extras.as_ref().unwrap()["is_h265"], false);
    }

    #[tokio::test]
    async fn avc_preference_ignores_hevc_and_rejects_empty_urls() {
        let douyu = extractor(json!({}));
        let mut data = data(json!({"player_1":"https://example.com/hevc.flv"}));
        let mut stream = douyu.app_streams(100, &data).await.unwrap().remove(0);
        assert_eq!(stream.codec, "avc,aac");
        data.rtmp_live.clear();
        assert!(
            douyu
                .apply_app_play_info(&mut stream, &data, "hw")
                .await
                .is_err()
        );
    }

    #[test]
    fn playback_errors_allow_empty_data() {
        for code in [-5, -4, -3, -9, 126, 2005, 2006] {
            let response: AppResponse =
                serde_json::from_value(json!({"error":code,"data":""})).unwrap();
            let error = response.into_data().unwrap_err();
            match code {
                -5..=-3 => assert!(matches!(error, ExtractorError::NoStreamsFound)),
                126 => assert!(matches!(error, ExtractorError::RegionLockedContent)),
                _ => assert!(matches!(error, ExtractorError::ValidationError(_))),
            }
        }
    }

    /// Resolves the preferred stream of a live room.
    async fn resolve_live(douyu: &Douyu) -> StreamInfo {
        let info = douyu.extract().await.unwrap();
        assert!(info.is_live);
        let mut stream = info
            .streams
            .into_iter()
            .min_by_key(|stream| stream.priority)
            .unwrap();
        douyu.get_url(&mut stream).await.unwrap();
        assert!(!stream.url.is_empty());
        stream
    }

    fn live_douyu(url: &str, cookies: Option<&str>, options: serde_json::Value) -> Douyu {
        let client = crate::extractor::default::create_client_builder(None)
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap();
        Douyu::new(
            url.into(),
            client,
            cookies.map(str::to_owned),
            Some(options),
        )
    }

    #[tokio::test]
    #[ignore = "live Douyu integration; requires room 100 to be broadcasting"]
    async fn live_app_playback() {
        tokio::time::timeout(std::time::Duration::from_secs(45), async {
            for (codec, device_id_mode) in [("avc", "local"), ("hevc", "server")] {
                let douyu = live_douyu(
                    "https://www.douyu.com/100",
                    None,
                    json!({"codec":codec, "device_id_mode":device_id_mode}),
                );
                let stream = resolve_live(&douyu).await;
                assert!(matches!(stream.codec.as_str(), "avc,aac" | "hevc,aac"));
                let mut response = douyu
                    .extractor
                    .get(&stream.url)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap();
                let mut magic = Vec::new();
                while magic.len() < 4 {
                    let chunk = response.chunk().await.unwrap().unwrap();
                    magic.extend_from_slice(&chunk[..chunk.len().min(4 - magic.len())]);
                }
                assert_eq!(&magic[..3], b"FLV");
            }
        })
        .await
        .unwrap();
    }

    /// A signed-in account unlocks the qualities Douyu holds back from
    /// anonymous App playback, through both the App and the Web method.
    #[tokio::test]
    #[ignore = "live Douyu integration; set DOUYU_COOKIES to a signed-in account and DOUYU_LIVE_URL to a live room offering more than 超清"]
    async fn live_signed_in_playback() {
        let cookies = std::env::var("DOUYU_COOKIES").expect("DOUYU_COOKIES");
        let url = std::env::var("DOUYU_LIVE_URL").expect("DOUYU_LIVE_URL");
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            let anonymous = resolve_live(&live_douyu(&url, None, json!({"rate":0}))).await;
            for mode in ["app", "web"] {
                let douyu = live_douyu(&url, Some(&cookies), json!({"api_mode":mode, "rate":0}));
                assert!(
                    !douyu.app_token().is_empty(),
                    "DOUYU_COOKIES lacks acf_auth, acf_uid, acf_biz, acf_stk, acf_ct, or acf_ltkid"
                );
                let stream = resolve_live(&douyu).await;
                assert!(
                    stream.bitrate > anonymous.bitrate,
                    "{mode}: signed in got {} ({} kbps), anonymous App got {} ({} kbps)",
                    stream.quality,
                    stream.bitrate,
                    anonymous.quality,
                    anonymous.bitrate,
                );
            }
        })
        .await
        .unwrap();
    }
}
