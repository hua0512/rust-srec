use crate::{
    extractor::{
        error::ExtractorError,
        hls_extractor::HlsExtractor,
        platform_extractor::{Extractor, PlatformExtractor},
        platforms::twitcasting::models::{StreamContainer, TwitcastingData},
        utils::{capture_group_1_or_invalid_url, extras_get_str},
    },
    media::{MediaInfo, stream_info::StreamInfo},
};
use async_trait::async_trait;
use md5::{Digest, Md5};
use regex::Regex;
use reqwest::Client;
use rustc_hash::FxHashMap;
use std::sync::LazyLock;
use tracing::warn;
use url::Url;

// Constants
const BASE_URL: &str = "https://twitcasting.tv";
const STREAM_SERVER_API: &str = "https://twitcasting.tv/streamserver.php";
const DEFAULT_PARAMS: &[(&str, &str)] = &[("mode", "client"), ("player", "pc_web")];

// Stream quality constants
const QUALITY_HIGH: &str = "High";
const QUALITY_MEDIUM: &str = "Medium";
const QUALITY_LOW: &str = "Low";

// Accounts created through another service have a prefixed ID, such as `c:name` or `g:123`.
pub static URL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:https?://)?(?:www\.)?twitcasting\.tv/([a-zA-Z0-9_:-]+)").unwrap()
});

pub struct Twitcasting {
    pub extractor: Extractor,
    /// Room password from the platform option; a `password` query parameter on the URL wins.
    stream_password: Option<String>,
}

impl Twitcasting {
    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Self {
        let mut extractor = Extractor::new("Twitcasting", url, client);
        let stream_password = extras_get_str(extras.as_ref(), "password")
            .filter(|password| !password.is_empty())
            .map(str::to_owned);

        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&cookies);
        }
        extractor.add_header_typed(reqwest::header::ACCEPT_LANGUAGE, "en-US, en;q=0.9");
        extractor.set_referer_static(BASE_URL);

        Self {
            extractor,
            stream_password,
        }
    }

    /// Extract room ID from URL without cloning
    pub fn extract_room_id(&self) -> Result<&str, ExtractorError> {
        capture_group_1_or_invalid_url(&URL_REGEX, &self.extractor.url)
    }

    /// Build query parameters for API request
    fn build_query_params<'a>(
        &self,
        rid: &'a str,
        pass_hash: Option<&'a str>,
    ) -> Vec<(&'a str, &'a str)> {
        let mut params = Vec::with_capacity(DEFAULT_PARAMS.len() + 2);
        params.push(("target", rid));
        params.extend_from_slice(DEFAULT_PARAMS);

        if let Some(hash) = pass_hash {
            params.push(("word", hash));
        }

        params
    }

    /// MD5 hex of the room password, taken from the URL's `password` query parameter or else the
    /// platform option.
    fn extract_password_hash(&self) -> Result<Option<String>, ExtractorError> {
        let url = Url::parse(&self.extractor.url)
            .map_err(|e| ExtractorError::InvalidUrl(format!("Failed to parse URL: {e}")))?;

        let query_params = url.query_pairs().collect::<FxHashMap<_, _>>();
        let password = query_params
            .get("password")
            .map(|password| password.as_ref())
            .filter(|password| !password.is_empty())
            .or(self.stream_password.as_deref());

        Ok(password.map(|password| {
            let mut md5 = Md5::new();
            md5.update(password.as_bytes());
            crate::digest_to_hex(&md5.finalize())
        }))
    }

    /// Fetch live data from Twitcasting API
    async fn fetch_live_data(&self, rid: &str) -> Result<TwitcastingData, ExtractorError> {
        let pass_hash = self.extract_password_hash()?;
        let params = self.build_query_params(rid, pass_hash.as_deref());

        let response = self
            .extractor
            .get(STREAM_SERVER_API)
            .query(&params)
            .send()
            .await?;
        let response = ExtractorError::check_response(response)?;
        let body = response.text().await?;

        serde_json::from_str::<TwitcastingData>(&body).map_err(ExtractorError::JsonError)
    }

    /// Create MediaInfo for non-live stream
    fn create_offline_media_info(&self, rid: &str) -> MediaInfo {
        MediaInfo::builder(self.extractor.url.clone(), "", rid.to_string())
            .is_live(false)
            .build()
    }

    /// Extract all available HLS streams
    async fn extract_all_hls_streams(
        &self,
        stream_container: &StreamContainer,
    ) -> Result<Vec<StreamInfo>, ExtractorError> {
        let streams = &stream_container.streams;
        let mut stream_info = Vec::new();
        let mut last_error = None;

        // Define stream qualities and their corresponding URLs
        let stream_configs = [
            (streams.high.as_deref(), QUALITY_HIGH),
            (streams.medium.as_deref(), QUALITY_MEDIUM),
            (streams.low.as_deref(), QUALITY_LOW),
        ];

        for (url, quality) in stream_configs {
            if let Some(stream_url) = url {
                // A single stale variant playlist (e.g. a 404 on `low`) must not
                // discard the higher-quality variants already collected, so log
                // and skip rather than propagating the per-variant error.
                match self
                    .extract_hls_stream(
                        &self.extractor.client,
                        None,
                        stream_url,
                        Some(quality),
                        None,
                    )
                    .await
                {
                    Ok(info) => stream_info.extend(info),
                    Err(e) => {
                        warn!(
                            quality,
                            category = e.category(),
                            "twitcasting variant playlist fetch failed; skipping"
                        );
                        last_error = Some(e);
                    }
                }
            }
        }

        // `fetch_live_data` already reported `movie.live == true`, so ending up
        // with no streams because every variant fetch failed is a transient
        // fetch failure, not an offline stream; propagate it so `get_live_info`
        // callers retry instead of receiving a live MediaInfo with no streams.
        if stream_info.is_empty()
            && let Some(e) = last_error
        {
            return Err(e);
        }

        Ok(stream_info)
    }

    /// Get live stream information
    pub async fn get_live_info(&self, rid: &str) -> Result<MediaInfo, ExtractorError> {
        let data = self.fetch_live_data(rid).await?;

        // Without a movie the account may exist but have never broadcast, so it is offline rather
        // than `StreamerNotFound`, which would end monitoring for good.
        if !data.movie.is_some_and(|movie| movie.live) {
            return Ok(self.create_offline_media_info(rid));
        }

        let hls_container = data.tc_hls.ok_or_else(|| ExtractorError::NoStreamsFound)?;

        let streams_info = self.extract_all_hls_streams(&hls_container).await?;

        // TODO: Support wss streams (fmp4) - could be added here in the future

        Ok(
            MediaInfo::builder(self.extractor.url.clone(), "", rid.to_string())
                .is_live(true)
                .streams(streams_info)
                .headers(self.extractor.get_platform_headers_map())
                .build(),
        )
    }
}

impl HlsExtractor for Twitcasting {}

#[async_trait]
impl PlatformExtractor for Twitcasting {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        let rid = self.extract_room_id()?;
        self.get_live_info(rid).await
    }
}

#[cfg(test)]
mod tests {
    use tracing::Level;

    use crate::extractor::{
        default::default_client,
        platform_extractor::PlatformExtractor,
        platforms::twitcasting::{
            Twitcasting,
            models::{StreamContainer, TwitcastingData},
        },
    };

    fn test_extractor() -> Twitcasting {
        Twitcasting::new(
            "https://twitcasting.tv/nodasori2525".to_string(),
            default_client(),
            None,
            None,
        )
    }

    fn container(high: Option<&str>, medium: Option<&str>, low: Option<&str>) -> StreamContainer {
        serde_json::from_value(serde_json::json!({
            "streams": {
                "high": high,
                "medium": medium,
                "low": low,
            }
        }))
        .unwrap()
    }

    /// Serves one HTTP request with a minimal HLS media playlist, returning the URL to fetch.
    async fn serve_media_playlist_once() -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let body =
                    "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg0.ts\n";
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/vnd.apple.mpegurl\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len(),
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        format!("http://{addr}/playlist.m3u8")
    }

    #[tokio::test]
    async fn test_extract_all_hls_streams_errors_when_every_variant_fails() {
        let extractor = test_extractor();
        // Invalid URLs make `extract_hls_stream` fail at `Url::parse` without network access.
        let container = container(Some("not a url"), Some("also not a url"), None);

        let result = extractor.extract_all_hls_streams(&container).await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_extract_all_hls_streams_keeps_successful_variant_when_another_fails() {
        let extractor = test_extractor();
        let good_url = serve_media_playlist_once().await;
        let container = container(Some("not a url"), Some(&good_url), None);

        let streams = extractor.extract_all_hls_streams(&container).await.unwrap();

        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].url, good_url);
    }

    #[tokio::test]
    async fn test_extract_all_hls_streams_empty_when_no_variants_present() {
        let extractor = test_extractor();
        let container = container(None, None, None);

        let streams = extractor.extract_all_hls_streams(&container).await.unwrap();

        assert!(streams.is_empty());
    }

    #[tokio::test]
    #[ignore]
    async fn test_twitcasting_extractor() {
        let _ = tracing_subscriber::fmt()
            .with_max_level(Level::DEBUG)
            .with_test_writer()
            .try_init();

        let url = "https://twitcasting.tv/nodasori2525";
        let extractor = Twitcasting::new(url.to_string(), default_client(), None, None);
        let media_info = extractor.extract().await.unwrap();
        println!("{media_info:?}");
    }

    #[test]
    fn room_id_keeps_the_account_type_prefix() {
        for id in ["someone", "c:some_one-1", "g:113240166771305892360"] {
            let extractor = Twitcasting::new(
                format!("https://twitcasting.tv/{id}?password=secret"),
                default_client(),
                None,
                None,
            );
            assert_eq!(extractor.extract_room_id().unwrap(), id);
        }
    }

    #[test]
    fn an_account_without_broadcasts_parses() {
        let data: TwitcastingData = serde_json::from_str("{}").unwrap();
        assert!(data.movie.is_none());
    }

    #[test]
    fn password_comes_from_the_url_or_else_the_platform_option() {
        let md5_hex = |password: &str| {
            use md5::{Digest, Md5};
            crate::digest_to_hex(&Md5::digest(password.as_bytes()))
        };
        let option = Some(serde_json::json!({ "password": "from-option" }));

        let from_option = Twitcasting::new(
            "https://twitcasting.tv/someone".to_string(),
            default_client(),
            None,
            option.clone(),
        );
        assert_eq!(
            from_option.extract_password_hash().unwrap(),
            Some(md5_hex("from-option"))
        );

        let from_url = Twitcasting::new(
            "https://twitcasting.tv/someone?password=from-url".to_string(),
            default_client(),
            None,
            option,
        );
        assert_eq!(
            from_url.extract_password_hash().unwrap(),
            Some(md5_hex("from-url"))
        );

        let schemeless = Twitcasting::new(
            "twitcasting.tv/someone?password=from-schemeless".to_string(),
            default_client(),
            None,
            None,
        );
        assert_eq!(
            schemeless.extractor.url,
            "https://twitcasting.tv/someone?password=from-schemeless"
        );
        assert_eq!(
            schemeless.extract_password_hash().unwrap(),
            Some(md5_hex("from-schemeless"))
        );
    }
}
