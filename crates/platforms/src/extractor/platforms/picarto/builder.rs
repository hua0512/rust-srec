use regex::Regex;
use reqwest::Client;
use std::sync::LazyLock;
use tracing::debug;

pub static URL_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:https?://)?(?:www\.)?picarto\.tv/([a-zA-Z0-9_-]+)").unwrap());

use crate::{
    extractor::{
        error::ExtractorError,
        hls_extractor::HlsExtractor,
        platform_extractor::{Extractor, PlatformExtractor},
        platforms::picarto::models::PicartoResponse,
        utils::{capture_group_1_or_invalid_url, category_names},
    },
    media::{MediaFormat, MediaInfo, StreamFormat, StreamInfo},
};

pub struct Picarto {
    pub extractor: Extractor,
}

impl Picarto {
    const BASE_URL: &'static str = "https://picarto.tv";

    const API_URL_LIVE: &'static str = "https://ptvintern.picarto.tv/api/channel/detail/";

    const HLS_URL: &'static str = "{netloc}/stream/hls/{file_name}/index.m3u8";

    const MP4_URL: &'static str = "{netloc}/stream/{file_name}.mp4?secret=";

    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        _extras: Option<serde_json::Value>,
    ) -> Self {
        let mut extractor = Extractor::new("Picarto", url, client);
        extractor.set_origin_and_referer_static(Self::BASE_URL);
        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&cookies);
        }
        Self { extractor }
    }

    pub fn extract_room_id(&self) -> Result<&str, ExtractorError> {
        capture_group_1_or_invalid_url(&URL_REGEX, &self.extractor.url)
    }

    pub async fn get_live_info(&self, rid: &str) -> Result<MediaInfo, ExtractorError> {
        let api_url = format!("{}{}", Self::API_URL_LIVE, rid);
        let response = ExtractorError::check_response(self.extractor.get(&api_url).send().await?)?;

        let data = response.json::<PicartoResponse>().await?;

        debug!("Decoded Picarto response");

        let Some(channel) = data.channel else {
            return Err(ExtractorError::StreamerNotFound);
        };
        let id = channel.id;
        let categories = channel.categories.iter().flatten();
        let category = category_names(categories.map(|category| category.name.as_str()));

        let artist = channel.name;
        let title = channel.title;
        let avatar_url = channel.avatar;
        let is_live = channel.streaming;

        if !is_live {
            return Ok(
                MediaInfo::builder(self.extractor.url.clone(), title, artist)
                    .artist_url(avatar_url)
                    .is_live(false)
                    .build(),
            );
        }

        let load_balancer = data.load_balancer.ok_or_else(|| {
            ExtractorError::ValidationError("Load balancer not found".to_string())
        })?;

        let get_multi_streams = data.get_multi_streams.ok_or_else(|| {
            ExtractorError::ValidationError("Get multi streams not found".to_string())
        })?;

        let stream = get_multi_streams
            .streams
            .into_iter()
            .find(|stream| stream.id == id)
            .ok_or_else(|| ExtractorError::NoStreamsFound)?;

        let mp4_url = Self::MP4_URL
            .replace("{netloc}", &load_balancer.url)
            .replace("{file_name}", &stream.stream_name);
        let mp4_url = mp4_url.replace("http://", "https://");

        let hls_url = Self::HLS_URL
            .replace("{netloc}", &load_balancer.url)
            .replace("{file_name}", &stream.stream_name);
        let hls_url = hls_url.replace("http://", "https://");

        debug!("Resolved Picarto HLS stream");

        let headers = self.extractor.get_platform_headers().clone();
        let mut streams = self
            .extract_hls_stream(&self.extractor.client, Some(headers), &hls_url, None, None)
            .await?;

        streams.push(
            StreamInfo::builder(mp4_url, StreamFormat::Mp4, MediaFormat::Mp4)
                .quality("Source")
                .build(),
        );

        Ok(
            MediaInfo::builder(self.extractor.url.clone(), title, artist)
                .artist_url(avatar_url)
                .cover_url_opt(stream.thumbnail_image.filter(|url| !url.is_empty()))
                .category_opt(category)
                .viewer_count_opt(stream.viewers)
                .is_live(is_live)
                .streams(streams)
                .headers(self.extractor.get_platform_headers_map())
                .build(),
        )
    }
}

impl HlsExtractor for Picarto {}

#[async_trait::async_trait]
impl PlatformExtractor for Picarto {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        // Implement the extraction logic here
        let room_id = self.extract_room_id()?;
        debug!("Extracted room ID: {}", room_id);

        let media_info = self.get_live_info(room_id).await?;
        Ok(media_info)
    }
}

#[cfg(test)]
mod tests {

    use tracing::Level;

    use crate::extractor::{
        default::default_client, platform_extractor::PlatformExtractor, platforms::picarto::Picarto,
    };

    #[test]
    fn test_extract_room_id_ignores_trailing_slash_and_query() {
        for url in [
            "https://picarto.tv/RaptorARTStudios",
            "https://picarto.tv/RaptorARTStudios/",
            "https://picarto.tv/RaptorARTStudios?tab=about",
            "https://www.picarto.tv/RaptorARTStudios/videos",
        ] {
            let picarto = Picarto::new(url.to_string(), default_client(), None, None);
            assert_eq!(
                picarto.extract_room_id().unwrap(),
                "RaptorARTStudios",
                "url: {url}"
            );
        }
    }

    #[tokio::test]
    #[ignore]
    async fn test_picarto_extractor() {
        tracing_subscriber::fmt()
            .with_max_level(Level::DEBUG)
            .init();

        let picarto = Picarto::new(
            "https://picarto.tv/RaptorARTStudios".to_string(),
            default_client(),
            None,
            None,
        );

        let media_info = picarto.extract().await;
        println!("{media_info:?}");
    }
}
