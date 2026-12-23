use std::sync::LazyLock;

use async_trait::async_trait;
use jiff::Timestamp;
use regex::Regex;
use reqwest::{Client, StatusCode};
use rustc_hash::FxHashMap;
use serde::de::DeserializeOwned;
use tracing::debug;
use url::Url;

use crate::extractor::hls_extractor::HlsExtractor;
use crate::extractor::platforms::pandatv::models::{PandaTvBjResponse, PandaTvLiveResponse};
use crate::{
    extractor::{
        error::ExtractorError,
        platform_extractor::{Extractor, PlatformExtractor},
        utils::capture_group_1_owned,
    },
    media::MediaInfo,
};

pub static URL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:https?://)?(?:www\.)?pandalive\.co\.kr/play/([a-zA-Z0-9_-]+)").unwrap()
});

pub struct PandaTV {
    extractor: Extractor,
    _extras: Option<serde_json::Value>,
}

fn is_live_broadcast(is_live: bool, on_air_type: Option<&str>, live_type: Option<&str>) -> bool {
    // Recorded broadcasts can still have isLive set to true.
    is_live && on_air_type != Some("rec") && live_type != Some("rec")
}

/// Parses a start time such as `2026-12-23 19:09:08`, which is Korean time
/// although the API does not say so.
fn parse_start_time(value: &str) -> Option<Timestamp> {
    let local: jiff::civil::DateTime = value.parse().ok()?;
    jiff::tz::offset(9).to_timestamp(local).ok()
}

/// Decodes a PandaTV API reply. The API reports expected failures (unknown
/// user, ended broadcast, wrong password) as HTTP 400 with a `result: false`
/// JSON body, so a 400 is decoded like a success and the caller's `result`
/// check reports the platform's own message.
async fn decode_api_response<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, ExtractorError> {
    let response = if response.status() == StatusCode::BAD_REQUEST {
        response
    } else {
        ExtractorError::check_response(response)?
    };
    Ok(response.json::<T>().await?)
}

impl PandaTV {
    const BASE_URL: &str = "https://www.pandalive.co.kr";

    const BJ_API_URL: &str = "https://api.pandalive.co.kr/v1/member/bj";

    const LIVE_API_URL: &str = "https://api.pandalive.co.kr/v1/live/play";

    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Self {
        let mut extractor = Extractor::new("pandatv", url, client);
        extractor.set_origin_and_referer_static(Self::BASE_URL);
        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&cookies);
        }
        Self {
            extractor,
            _extras: extras,
        }
    }

    fn extract_room_id(&self) -> Result<String, ExtractorError> {
        capture_group_1_owned(&URL_REGEX, &self.extractor.url)
            .ok_or_else(|| ExtractorError::InvalidUrl(self.extractor.url.clone()))
    }

    async fn get_room_info(&self, room_id: &str) -> Result<PandaTvBjResponse, ExtractorError> {
        let mut params = FxHashMap::default();
        params.insert("userId", room_id);
        params.insert("info", "media fanGrade");

        let response: PandaTvBjResponse = decode_api_response(
            self.extractor
                .post(Self::BJ_API_URL)
                .form(&params)
                .send()
                .await?,
        )
        .await?;

        // debug!("Response: {:?}", response);

        if !response.result {
            let msg = response.message.unwrap_or("Unknown error".to_string());
            return Err(ExtractorError::ValidationError(msg));
        }

        Ok(response)
    }

    async fn parse_live_info(
        &self,
        response: PandaTvBjResponse,
    ) -> Result<MediaInfo, ExtractorError> {
        let bj_info = response.bj_info.ok_or(ExtractorError::ValidationError(
            "Bj info field is missing".to_string(),
        ))?;

        let title = bj_info.channel_title.to_string();
        let artist = bj_info.nick.to_string();

        let Some(media) = response.media else {
            return Ok(MediaInfo::builder(Self::BASE_URL, title, artist)
                .is_live(false)
                .build());
        };

        if !is_live_broadcast(
            media.is_live,
            media.on_air_type.as_deref(),
            media.live_type.as_deref(),
        ) {
            return Ok(MediaInfo::builder(Self::BASE_URL, title, artist)
                .is_live(false)
                .build());
        }

        // is live
        let artist_url = media.user_img.to_string();
        let cover_url = Some(media.thumb_url.to_string());

        let url = Url::parse(&self.extractor.url)
            .map_err(|_| ExtractorError::InvalidUrl(self.extractor.url.clone()))?;

        let pwd = url
            .query_pairs()
            .find(|(key, _)| key == "pwd")
            .map(|(_, value)| value.to_string());

        if media.is_pw && pwd.is_none() {
            return Err(ExtractorError::PrivateContent);
        }

        let cookies = self.extractor.get_cookies();

        if cookies.is_empty() && media.is_adult {
            return Err(ExtractorError::AgeRestrictedContent);
        }

        let live_info = self.get_live_info(&media.user_id, pwd).await?;

        // get_live_info only returns Ok when result == true, so the success
        // payload (media/PlayList/chat_server) is present; surface a clear
        // ValidationError if the API ever diverges from that contract.
        let live_media = live_info.media.ok_or(ExtractorError::ValidationError(
            "Live media field is missing".to_string(),
        ))?;
        if !is_live_broadcast(
            live_media.is_live,
            Some(&live_media.on_air_type),
            Some(&live_media.live_type),
        ) {
            return Ok(MediaInfo::builder(Self::BASE_URL, title, artist)
                .is_live(false)
                .build());
        }

        let play_list = live_info.play_list.ok_or(ExtractorError::ValidationError(
            "PlayList field is missing".to_string(),
        ))?;
        let chat_server = live_info
            .chat_server
            .ok_or(ExtractorError::ValidationError(
                "Chat server field is missing".to_string(),
            ))?;

        let category = (!live_media.category.is_empty()).then(|| vec![live_media.category.clone()]);
        let live_start_time = parse_start_time(&live_media.start_time);

        // debug!("Live info: {:?}", live_info);

        let hls_url = play_list
            .hls
            .first()
            .ok_or(ExtractorError::ValidationError(
                "HLS stream not found".to_string(),
            ))?
            .url
            .clone();

        let mut extras = FxHashMap::default();
        // "token" is the chat server's token, not the one of the live stream.
        extras.insert("t".to_string(), chat_server.t.to_string());
        extras.insert("token".to_string(), chat_server.token);
        extras.insert("rid".to_string(), bj_info.id.to_string());
        // extras.extend(self.extractor.get_platform_headers_map());

        let headers = self.extractor.get_platform_headers().clone();
        let streams = self
            .extract_hls_stream(&self.extractor.client, Some(headers), &hls_url, None, None)
            .await?;

        let builder = MediaInfo::builder(Self::BASE_URL, title, artist)
            .category_opt(category)
            .artist_url(artist_url)
            .cover_url_opt(cover_url)
            .live_start_time_opt(live_start_time)
            .viewer_count_opt(live_media.user)
            .is_live(true)
            .streams(streams)
            .headers(self.extractor.get_platform_headers_map())
            .extras(extras);

        Ok(builder.build())
    }

    async fn get_live_info(
        &self,
        room_id: &str,
        pwd: Option<String>,
    ) -> Result<PandaTvLiveResponse, ExtractorError> {
        let mut params = FxHashMap::default();
        let pwd = pwd.unwrap_or_default();
        params.insert("userId", room_id);
        params.insert("action", "watch");
        params.insert("password", pwd.as_str());

        let response: PandaTvLiveResponse = decode_api_response(
            self.extractor
                .post(Self::LIVE_API_URL)
                .form(&params)
                .send()
                .await?,
        )
        .await?;

        if !response.result {
            let msg = response
                .message
                .unwrap_or_else(|| "Unknown error".to_string());
            return Err(ExtractorError::ValidationError(msg));
        }

        Ok(response)
    }
}

impl HlsExtractor for PandaTV {}

#[async_trait]
impl PlatformExtractor for PandaTV {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        let rid = self.extract_room_id()?;

        debug!("Room ID: {}", rid);

        let api_response = self.get_room_info(&rid).await?;

        let media_info = self.parse_live_info(api_response).await?;

        Ok(media_info)
    }
}

#[cfg(test)]
mod tests {
    use tracing::{Level, debug};

    use crate::extractor::{
        default::default_client,
        platform_extractor::PlatformExtractor,
        platforms::pandatv::{
            builder::{PandaTV, parse_start_time},
            models::PandaTvBjResponse,
        },
    };

    const TEST_URL: &str = "https://www.pandalive.co.kr/play/codud23";

    #[tokio::test]
    async fn recorded_room_is_offline_without_requesting_playback() {
        let response: PandaTvBjResponse = serde_json::from_value(serde_json::json!({
            "result": true,
            "bjInfo": {
                "id": "test", "nick": "Test", "thumbUrl": "",
                "channelTitle": "Recorded broadcast", "channelDesc": "", "isBJ": "Y",
                "playTime": {"monthTime": 0, "totalTime": 0, "month": "", "total": ""}
            },
            "media": {
                "title": "Recording", "userId": "test", "userIdx": 1, "userNick": "Test",
                "isAdult": true, "isPw": true, "isLive": true,
                "onAirType": "rec", "liveType": "rec", "thumbUrl": "", "userImg": ""
            }
        }))
        .unwrap();
        let extractor = PandaTV::new(TEST_URL.to_string(), default_client(), None, None);
        let info = extractor.parse_live_info(response).await.unwrap();
        assert!(!info.is_live);
        assert!(info.streams.is_empty());
    }

    #[test]
    fn start_time_is_read_as_korean_time() {
        assert_eq!(
            parse_start_time("2026-12-23 19:09:08"),
            Some("2026-12-23T10:09:08Z".parse().unwrap())
        );
        assert_eq!(parse_start_time("0000-00-00 00:00:00"), None);
    }

    #[tokio::test]
    #[ignore]
    async fn test_live_integration() {
        tracing_subscriber::fmt()
            .with_max_level(Level::DEBUG)
            .init();

        let extractor = PandaTV::new(TEST_URL.to_string(), default_client(), None, None);
        let media_info = extractor.extract().await.unwrap();
        debug!(
            stream_count = media_info.streams.len(),
            "Decoded PandaTV media info"
        );
    }
}
