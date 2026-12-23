use std::{sync::LazyLock, time::Duration};

use async_trait::async_trait;
use regex::Regex;
use reqwest::{Client, header};
use tracing::debug;

use crate::{
    extractor::{
        error::ExtractorError,
        platform_extractor::{Extractor, PlatformExtractor},
        platforms::acfun::{
            models::{LiveInfo, StartPlayResponse, VideoPlayRes, VisitorLoginResponse},
            utils::get_random_name,
        },
        utils::{capture_group_1_or_invalid_url, category_names},
    },
    media::{MediaFormat, MediaInfo, StreamFormat, StreamInfo},
};

pub static URL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:https?://)?(?:(?:www|m|live)\.)?acfun\.cn/(?:live/)?(\d+)").unwrap()
});

pub struct Acfun {
    pub extractor: Extractor,
}

impl Acfun {
    const VISITOR_LOGIN_URL: &str = "https://id.app.acfun.cn/rest/app/visitor/login";
    const START_PLAY_URL: &str = "https://api.kuaishouzt.com/rest/zt/live/web/startPlay";
    const LIVE_INFO_URL: &str = "https://live.acfun.cn/api/live/info";
    /// Short, because the recording waits for the room details.
    const LIVE_INFO_TIMEOUT: Duration = Duration::from_secs(5);
    /// `startPlay` result for a broadcaster who is not live or does not exist.
    const RESULT_NOT_LIVE: i32 = 129004;

    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        _extras: Option<serde_json::Value>,
    ) -> Self {
        let mut extractor = Extractor::new("Acfun", url, client);
        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&cookies);
        }
        Self { extractor }
    }

    fn extract_rid(&self) -> Result<&str, ExtractorError> {
        capture_group_1_or_invalid_url(&URL_REGEX, &self.extractor.url)
    }

    fn parse_start_play(&self, response: StartPlayResponse) -> Result<MediaInfo, ExtractorError> {
        match response.result {
            1 => {}
            Self::RESULT_NOT_LIVE => {
                return Ok(MediaInfo::builder(self.extractor.url.clone(), "", "")
                    .is_live(false)
                    .build());
            }
            result => {
                let detail = response.error_msg.unwrap_or_default();
                return Err(ExtractorError::ValidationError(format!(
                    "AcFun API returned result {result}: {detail}"
                )));
            }
        }

        let data = response.data.ok_or_else(|| {
            ExtractorError::ValidationError("No data found in start play response".to_string())
        })?;

        let video_play_res: VideoPlayRes = serde_json::from_str(&data.video_play_res)?;

        let streams = video_play_res
            .live_adaptive_manifest
            .into_iter()
            .flat_map(|manifest| manifest.adaptation_set.representation)
            .map(|rep| {
                StreamInfo::builder(rep.url, StreamFormat::Flv, MediaFormat::Flv)
                    .quality(rep.name)
                    .bitrate(rep.bitrate as u64)
                    .priority(rep.level)
                    .codec(rep.media_type)
                    .build()
            })
            .collect::<Vec<_>>();

        if streams.is_empty() {
            return Err(ExtractorError::NoStreamsFound);
        }

        Ok(
            MediaInfo::builder(self.extractor.url.clone(), data.caption, "")
                .is_live(true)
                .live_start_time_unix(data.live_start_time)
                .streams(streams)
                .build(),
        )
    }

    async fn fetch_live_info(&self, rid: &str) -> Result<LiveInfo, ExtractorError> {
        let response = self
            .extractor
            .client
            .get(Self::LIVE_INFO_URL)
            .query(&[("authorId", rid)])
            .timeout(Self::LIVE_INFO_TIMEOUT)
            .send()
            .await?;
        Ok(ExtractorError::check_response(response)?.json().await?)
    }

    /// Adds what `startPlay` leaves out.
    fn add_live_info(info: &mut MediaInfo, details: LiveInfo) {
        if let Some(user) = details.user {
            info.artist = user.name.unwrap_or_default();
            info.artist_url = user.head_url.filter(|url| !url.is_empty());
        }
        info.cover_url = details
            .cover_urls
            .and_then(|urls| urls.into_iter().find(|url| !url.is_empty()));
        info.category = details
            .category
            .and_then(|c| category_names([c.category_name.as_str(), c.name.as_str()]));
        info.viewer_count = details.online_count;
    }
}

#[async_trait]
impl PlatformExtractor for Acfun {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        let rid = self.extract_rid()?;

        let did = format!("web_{}", get_random_name(16));

        let response = ExtractorError::check_response(
            self.extractor
                .client
                .post(Self::VISITOR_LOGIN_URL)
                .form(&[("sid", "acfun.api.visitor")])
                .header(header::COOKIE, format!("_did={did};"))
                .send()
                .await?,
        )?
        .json::<VisitorLoginResponse>()
        .await?;

        if response.result != 0 {
            let detail = response
                .error_msg
                .unwrap_or_else(|| response.result.to_string());
            return Err(ExtractorError::ValidationError(format!(
                "Failed to login: {detail}"
            )));
        }

        let user_id = response.user_id.ok_or_else(|| {
            ExtractorError::ValidationError("Visitor login response missing userId".to_string())
        })?;
        let visitor_st = response.visitor_st.ok_or_else(|| {
            ExtractorError::ValidationError(
                "Visitor login response missing acfun.api.visitor_st".to_string(),
            )
        })?;

        let params = [
            ("subBiz", "mainApp".to_string()),
            ("kpn", "ACFUN_APP".to_string()),
            ("kpf", "PC_WEB".to_string()),
            ("userId", user_id.to_string()),
            ("did", did),
            ("acfun.api.visitor_st", visitor_st),
        ];
        let start_play_response = ExtractorError::check_response(
            self.extractor
                .client
                .post(Self::START_PLAY_URL)
                .header(header::REFERER, "https://live.acfun.cn/")
                .query(&params)
                .form(&[
                    ("authorId", rid.to_string()),
                    ("pullStreamType", "FLV".to_string()),
                ])
                .send()
                .await?,
        )?
        .json::<StartPlayResponse>()
        .await?;

        let mut info = self.parse_start_play(start_play_response)?;
        if info.is_live {
            match self.fetch_live_info(rid).await {
                Ok(details) => Self::add_live_info(&mut info, details),
                Err(error) => debug!(%error, "AcFun room details are unavailable"),
            }
        }
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_not_live_result_counts_as_offline() {
        let extractor = Acfun::new(
            "https://live.acfun.cn/live/1".to_string(),
            Client::new(),
            None,
            None,
        );
        let parse = |body: &str| extractor.parse_start_play(serde_json::from_str(body).unwrap());

        let info = parse(r#"{"result":129004,"error_msg":"直播已关播","host":"node"}"#).unwrap();
        assert!(!info.is_live);

        let error = parse(r#"{"result":7,"error_msg":"操作太快了","host":"node"}"#).unwrap_err();
        assert!(
            matches!(&error, ExtractorError::ValidationError(message) if message.contains("操作太快了")),
            "{error:?}"
        );
    }

    #[test]
    fn room_details_are_optional_one_by_one() {
        let details = |body: &str| {
            let mut info = MediaInfo::builder("https://live.acfun.cn/live/1", "Title", "")
                .is_live(true)
                .build();
            Acfun::add_live_info(&mut info, serde_json::from_str(body).unwrap());
            info
        };

        let info = details(
            r#"{"result":0,"onlineCount":65,"user":{"id":"1","name":"Host","headUrl":"https://a.example.com/h.png"},
                "coverUrls":["https://a.example.com/c.jpg","https://b.example.com/c.jpg"],
                "type":{"id":101,"name":"主机单机","categoryId":1,"categoryName":"游戏直播"}}"#,
        );
        assert_eq!(info.artist, "Host");
        assert_eq!(
            info.artist_url.as_deref(),
            Some("https://a.example.com/h.png")
        );
        assert_eq!(
            info.cover_url.as_deref(),
            Some("https://a.example.com/c.jpg")
        );
        assert_eq!(
            info.category,
            Some(vec!["游戏直播".to_string(), "主机单机".to_string()])
        );
        assert_eq!(info.viewer_count, Some(65));

        let info = details(
            r#"{"result":0,"onlineCount":"65","user":{"id":"1","headUrl":""},"type":[4,402],
                "coverUrls":["https://a.example.com/c.jpg"]}"#,
        );
        assert_eq!(info.title, "Title");
        assert_eq!(info.artist, "");
        assert_eq!(info.artist_url, None);
        assert_eq!(
            info.cover_url.as_deref(),
            Some("https://a.example.com/c.jpg")
        );
        assert_eq!(info.category, None);
        assert_eq!(info.viewer_count, None);
    }

    #[tokio::test]
    #[ignore]
    async fn test_extract() {
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_test_writer()
            .try_init();
        let client = Client::new();
        let extractor = Acfun::new(
            "https://live.acfun.cn/live/265502".to_string(),
            client,
            None,
            None,
        );
        let media_info = extractor.extract().await.unwrap();
        println!("{media_info:?}");
    }
}
