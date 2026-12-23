use crate::extractor::error::ExtractorError;
use crate::extractor::platform_extractor::{Extractor, PlatformExtractor};
use crate::extractor::utils::extras_get_str;
use crate::media::{MediaFormat, MediaInfo, StreamFormat, StreamInfo};
use crate::proxy::ProxyTarget;
use async_trait::async_trait;
use parking_lot::Mutex;
use reqwest::Client;
use rustc_hash::FxHashMap;
use serde::Deserialize;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use tracing::debug;

static DEFAULT_STREAMLINK_PATH: &str = "streamlink";
static DEFAULT_STREAMLINK_QUALITY: &str = "best";

/// How long a `--version` probe result is trusted before the binary is checked again.
///
/// `StreamlinkExtractor::new` runs on every monitor tick for a streamer whose extractor is forced
/// to streamlink, so the probe must not spawn a process each time. Caching with a TTL rather than
/// forever also means a binary installed while the process is running becomes visible.
const PROBE_TTL: Duration = Duration::from_secs(300);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const STREAMLINK_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

static PROBE_CACHE: LazyLock<Mutex<FxHashMap<String, (bool, Instant)>>> =
    LazyLock::new(|| Mutex::new(FxHashMap::default()));

fn run_version_probe(binary_path: &str) -> bool {
    let mut cmd = process_utils::std_command(binary_path);
    cmd.arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };

    let deadline = Instant::now() + PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                debug!(binary_path, "Streamlink version probe timed out");
                break;
            }
            Err(error) => {
                debug!(binary_path, %error, "Failed to poll the streamlink version probe");
                break;
            }
        }
    }

    // Kill and reap the probe so it does not outlive the check as a zombie.
    if let Err(error) = child.kill().and_then(|()| child.wait()) {
        debug!(binary_path, %error, "Failed to stop the streamlink version probe");
    }
    false
}

/// Whether `binary_path` responds to `--version`, memoized for [`PROBE_TTL`].
fn probe_streamlink(binary_path: &str) -> bool {
    if let Some(&(available, checked_at)) = PROBE_CACHE.lock().get(binary_path)
        && checked_at.elapsed() < PROBE_TTL
    {
        return available;
    }

    let available = match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(|| run_version_probe(binary_path))
        }
        _ => run_version_probe(binary_path),
    };

    PROBE_CACHE
        .lock()
        .insert(binary_path.to_owned(), (available, Instant::now()));
    available
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct StreamlinkConfig {
    #[serde(default)]
    binary_path: Option<String>,
    #[serde(default)]
    quality: Option<String>,
    #[serde(default)]
    extra_args: Vec<String>,
}

impl StreamlinkConfig {
    fn from_extras(extras: Option<&serde_json::Value>) -> Self {
        let Some(extras) = extras else {
            return Self::default();
        };
        let Some(v) = extras.get("streamlink") else {
            return Self::default();
        };

        // Parse manually to avoid cloning large JSON values.
        let Some(obj) = v.as_object() else {
            return Self::default();
        };

        let mut cfg = Self::default();
        if let Some(binary_path) = obj.get("binary_path").and_then(|v| v.as_str()) {
            cfg.binary_path = Some(binary_path.to_owned());
        }
        if let Some(quality) = obj.get("quality").and_then(|v| v.as_str()) {
            cfg.quality = Some(quality.to_owned());
        }
        if let Some(args) = obj.get("extra_args").and_then(|v| v.as_array()) {
            cfg.extra_args = args
                .iter()
                .filter_map(|v| v.as_str())
                .map(ToOwned::to_owned)
                .collect();
        }

        cfg
    }

    fn binary_path(&self) -> String {
        self.binary_path
            .clone()
            .or_else(|| std::env::var("STREAMLINK_PATH").ok())
            .unwrap_or_else(|| DEFAULT_STREAMLINK_PATH.to_string())
    }

    fn quality(&self) -> String {
        self.quality
            .clone()
            .unwrap_or_else(|| DEFAULT_STREAMLINK_QUALITY.to_string())
    }
}

/// A Twitch OAuth token, kept out of `Debug` output.
#[derive(Clone)]
struct TwitchToken(String);

impl std::fmt::Debug for TwitchToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TwitchToken([redacted])")
    }
}

#[derive(Clone)]
pub struct StreamlinkExtractor {
    extractor: Extractor,
    config: StreamlinkConfig,
    cookie_string: Option<String>,
    /// The `oauth_token` extra the native Twitch extractor reads, kept only
    /// for a Twitch URL: Streamlink's Twitch plugin takes it as an API header,
    /// not as a cookie.
    twitch_token: Option<TwitchToken>,
    /// Streamlink runs as its own process, so the HTTP client's proxy does
    /// not reach it; its requests take this path instead.
    proxy: ProxyTarget,
}

impl std::fmt::Debug for StreamlinkExtractor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamlinkExtractor")
            .field("extractor", &self.extractor)
            .field("config", &self.config)
            .field(
                "cookie_string",
                &self.cookie_string.as_ref().map(|_| "[redacted]"),
            )
            .field("twitch_token", &self.twitch_token)
            .field("proxy", &self.proxy)
            .finish()
    }
}

impl StreamlinkExtractor {
    pub fn is_available() -> bool {
        probe_streamlink(DEFAULT_STREAMLINK_PATH)
    }

    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Result<Self, ExtractorError> {
        let config = StreamlinkConfig::from_extras(extras.as_ref());
        let binary_path = config.binary_path();

        if !probe_streamlink(&binary_path) {
            return Err(ExtractorError::UnsupportedExtractor);
        }

        let twitch_token = twitch_token(&url, cookies.as_deref(), extras.as_ref());
        Ok(Self {
            extractor: Extractor::new("Streamlink", url, client),
            config,
            cookie_string: cookies,
            twitch_token,
            proxy: ProxyTarget::System,
        })
    }

    /// The path Streamlink's requests take.
    pub fn with_proxy(mut self, proxy: ProxyTarget) -> Self {
        self.proxy = proxy;
        self
    }

    fn build_proxy_args(&self) -> Vec<String> {
        match self.proxy.endpoint() {
            Some(endpoint) => vec!["--http-proxy".to_owned(), endpoint.url_with_login()],
            None => Vec::new(),
        }
    }

    /// Applies the proxy to a Streamlink command: a flag for an explicit
    /// proxy, and no inherited proxy variables for a direct connection.
    fn apply_proxy(&self, cmd: &mut tokio::process::Command) {
        cmd.args(self.build_proxy_args());
        self.proxy.apply_environment(cmd);
    }

    /// Account arguments for both the `--json` and `--stream-url` runs.
    fn build_auth_args(&self) -> Vec<String> {
        let mut args = self
            .cookie_string
            .as_deref()
            .map(Self::build_cookie_args)
            .unwrap_or_default();
        if let Some(TwitchToken(token)) = &self.twitch_token {
            args.push("--twitch-api-header".to_owned());
            args.push(format!("Authorization=OAuth {token}"));
        }
        args
    }

    fn build_cookie_args(cookie_string: &str) -> Vec<String> {
        // Streamlink expects repeated `--http-cookie name=value`.
        let pairs = cookie_string
            .split(&[';', '\n'][..])
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.trim(), v.trim())))
            .filter(|(k, v)| !k.is_empty() && !v.is_empty())
            .collect::<Vec<_>>();

        let mut args = Vec::with_capacity(pairs.len() * 2);
        for (k, v) in pairs {
            args.push("--http-cookie".to_owned());
            args.push(format!("{k}={v}"));
        }
        args
    }

    async fn run_streamlink_json(&self) -> Result<StreamlinkJson, ExtractorError> {
        let binary_path = self.config.binary_path();
        let mut cmd = process_utils::tokio_command(binary_path);
        cmd.arg("--json");
        cmd.args(self.build_auth_args());
        self.apply_proxy(&mut cmd);
        cmd.args(&self.config.extra_args);
        cmd.arg(format!("--url={}", self.extractor.url));
        cmd.kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let out = tokio::time::timeout(STREAMLINK_COMMAND_TIMEOUT, cmd.output())
            .await
            .map_err(|_| {
                ExtractorError::Other(format!(
                    "Streamlink timed out after {}s",
                    STREAMLINK_COMMAND_TIMEOUT.as_secs()
                ))
            })?
            .map_err(|e| ExtractorError::Other(format!("Failed to spawn streamlink: {e}")))?;

        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();

        // Streamlink prints JSON to stdout in `--json` mode (including errors).
        let parsed: Result<StreamlinkJson, _> = serde_json::from_str(&stdout);
        match parsed {
            Ok(v) => Ok(v),
            Err(e) => Err(ExtractorError::Other(format!(
                "Failed to parse streamlink JSON output: {e}; stderr: {stderr}"
            ))),
        }
    }

    /// Whether the presentation at `url` has ended, as `has_ended` reads its
    /// body. One that cannot be fetched counts as not ended, so a failed
    /// request leaves the check as Streamlink saw it.
    async fn presentation_has_ended(
        &self,
        url: &str,
        headers: Option<&FxHashMap<String, String>>,
        has_ended: fn(&str) -> bool,
    ) -> bool {
        let mut request = self.extractor.client.get(url);
        for (name, value) in headers.into_iter().flatten() {
            request = request.header(name, value);
        }
        let body = match request.send().await.and_then(|r| r.error_for_status()) {
            Ok(response) => response.text().await,
            Err(error) => Err(error),
        };
        match body {
            Ok(body) => has_ended(&body),
            Err(error) => {
                debug!(%error, "could not fetch the presentation to check for its end");
                false
            }
        }
    }

    async fn resolve_stream_url(&self, quality: &str) -> Result<String, ExtractorError> {
        let binary_path = self.config.binary_path();
        let mut cmd = process_utils::tokio_command(binary_path);
        cmd.arg("--stream-url");
        cmd.args(self.build_auth_args());
        self.apply_proxy(&mut cmd);
        cmd.args(&self.config.extra_args);
        // Streamlink reads its first positional argument as the URL even
        // when `--url` is given, so the quality goes in as an option too.
        cmd.arg(format!("--url={}", self.extractor.url))
            .arg(format!("--default-stream={quality}"));
        cmd.kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let out = tokio::time::timeout(STREAMLINK_COMMAND_TIMEOUT, cmd.output())
            .await
            .map_err(|_| {
                ExtractorError::Other(format!(
                    "Streamlink timed out after {}s",
                    STREAMLINK_COMMAND_TIMEOUT.as_secs()
                ))
            })?
            .map_err(|e| ExtractorError::Other(format!("Failed to spawn streamlink: {e}")))?;

        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(map_streamlink_error(&stderr));
        }

        let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if url.is_empty() {
            return Err(ExtractorError::Other(
                "Streamlink returned empty URL".to_string(),
            ));
        }
        Ok(url)
    }
}

#[async_trait]
impl PlatformExtractor for StreamlinkExtractor {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        let json = self.run_streamlink_json().await?;
        if let Some(err) = json.error.as_deref() {
            return Err(map_streamlink_error(err));
        }

        let plugin = json.plugin.unwrap_or_else(|| "unknown".to_string());
        // Streamlink's generic HLS and DASH plugins offer any reachable
        // playlist or manifest as a stream, including one that has ended.
        let has_ended: Option<fn(&str) -> bool> = match plugin.as_str() {
            "hls" => Some(hls_playlist_has_ended),
            "dash" => Some(dash_manifest_has_ended),
            _ => None,
        };
        let metadata = json.metadata.unwrap_or_default();
        let streams = json.streams.ok_or_else(|| ExtractorError::NoStreamsFound)?;
        let recorded_video = is_recorded_video(&plugin, &streams);

        let title = metadata.title.unwrap_or_default();
        let artist = metadata.author.unwrap_or_default();
        let category = metadata.category.filter(|name| !name.is_empty());

        let mut media_extras = FxHashMap::default();
        media_extras.insert("streamlink_plugin".to_string(), plugin);
        if let Some(id) = metadata.id {
            media_extras.insert("id".to_string(), id);
        }
        if let Some(category) = category.as_ref() {
            media_extras.insert("category".to_string(), category.clone());
        }

        let mut best_headers: Option<HashMap<String, String>> = None;
        let mut first_headers: Option<HashMap<String, String>> = None;

        let mut stream_infos = Vec::with_capacity(streams.len());
        let mut idx = 0usize;
        for (name, s) in streams.into_iter() {
            let StreamlinkStream {
                stream_type,
                url,
                headers,
                master,
            } = s;
            let Some(url) = url else { continue };

            if name == "best" && best_headers.is_none() {
                best_headers = headers;
            } else if first_headers.is_none() {
                first_headers = headers;
            }

            let stream_format = infer_stream_format(stream_type.as_deref(), &url);
            let media_format = infer_media_format(stream_format, &url);
            let priority = match name.as_str() {
                "best" => 0,
                "worst" => 1000,
                _ => 10 + idx as u32,
            };
            idx += 1;

            stream_infos.push(
                StreamInfo::builder(url, stream_format, media_format)
                    .quality(name)
                    .priority(priority)
                    .extras_opt(
                        Some(
                            serde_json::json!({
                                "streamlink_type": stream_type.unwrap_or_default(),
                                "master": master,
                            })
                            .as_object()
                            .cloned()
                            .map(serde_json::Value::Object)
                            .unwrap_or(serde_json::Value::Null),
                        )
                        .filter(|v| !v.is_null()),
                    )
                    .build(),
            );
        }

        if stream_infos.is_empty() {
            return Err(ExtractorError::NoStreamsFound);
        }

        let media_headers = best_headers
            .or(first_headers)
            .map(|h| h.into_iter().collect::<FxHashMap<String, String>>());

        // Every HLS variant ends together and every DASH stream shares one
        // manifest, so the best stream tells whether the broadcast is over.
        let is_live = match has_ended {
            _ if recorded_video => false,
            Some(has_ended) => {
                let url = stream_infos
                    .iter()
                    .min_by_key(|s| s.priority)
                    .map(|s| s.url.as_str())
                    .unwrap_or_default();
                !self
                    .presentation_has_ended(url, media_headers.as_ref(), has_ended)
                    .await
            }
            None => true,
        };

        Ok(
            MediaInfo::builder(self.extractor.url.clone(), title, artist)
                .category_one_opt(category)
                .is_live(is_live)
                .streams(stream_infos)
                .headers_opt(media_headers)
                .extras_opt(Some(media_extras).filter(|m| !m.is_empty()))
                .build(),
        )
    }

    async fn get_url(&self, stream_info: &mut StreamInfo) -> Result<(), ExtractorError> {
        if !stream_info.url.is_empty() {
            return Ok(());
        }
        let quality = if stream_info.quality.is_empty() {
            self.config.quality()
        } else {
            stream_info.quality.clone()
        };
        let url = self.resolve_stream_url(&quality).await?;
        stream_info.url = url;
        Ok(())
    }
}

/// The token the native Twitch extractor would send, when `url` is a Twitch channel.
fn twitch_token(
    url: &str,
    cookies: Option<&str>,
    extras: Option<&serde_json::Value>,
) -> Option<TwitchToken> {
    if !crate::extractor::platforms::twitch::URL_REGEX.is_match(url) {
        return None;
    }
    crate::extractor::platforms::twitch::resolve_oauth_token(
        extras_get_str(extras, "oauth_token"),
        cookies,
    )
    .map(TwitchToken)
}

fn infer_stream_format(stream_type: Option<&str>, url: &str) -> StreamFormat {
    let lower = url.to_lowercase();
    match stream_type.unwrap_or_default().to_lowercase().as_str() {
        "hls" => StreamFormat::Hls,
        // Streamlink reports the MPD as the URL of every DASH stream.
        "dash" => StreamFormat::Dash,
        "http" => {
            if lower.contains(".m3u8") {
                StreamFormat::Hls
            } else if lower.contains(".flv") {
                StreamFormat::Flv
            } else {
                StreamFormat::Mp4
            }
        }
        "rtmp" => StreamFormat::Flv,
        _ => {
            if lower.contains(".m3u8") {
                StreamFormat::Hls
            } else if lower.contains(".mpd") {
                StreamFormat::Dash
            } else if lower.contains(".flv") {
                StreamFormat::Flv
            } else if lower.contains(".mp4") {
                StreamFormat::Mp4
            } else {
                StreamFormat::Flv
            }
        }
    }
}

fn infer_media_format(stream_format: StreamFormat, _url: &str) -> MediaFormat {
    match stream_format {
        StreamFormat::Hls => MediaFormat::Ts,
        StreamFormat::Flv => MediaFormat::Flv,
        StreamFormat::Mp4 => MediaFormat::Mp4,
        StreamFormat::Wss => MediaFormat::Flv,
        StreamFormat::Dash => MediaFormat::Fmp4,
    }
}

/// Whether `streams` can only be a recorded video. Streamlink's YouTube plugin
/// offers a live broadcast as HLS, but still offers an uploaded or finished
/// video as progressive files, which would otherwise read as live.
fn is_recorded_video(plugin: &str, streams: &HashMap<String, StreamlinkStream>) -> bool {
    plugin == "youtube"
        && !streams.values().any(|stream| {
            stream
                .stream_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("hls"))
        })
}

/// Whether an HLS playlist carries `#EXT-X-ENDLIST`, which a live playlist
/// never does.
fn hls_playlist_has_ended(playlist: &str) -> bool {
    playlist.lines().any(|line| line.trim() == "#EXT-X-ENDLIST")
}

/// Whether a DASH manifest describes a finished presentation: only a
/// `dynamic` MPD is live, and `static` is the default type. A body that is
/// not an MPD counts as not ended.
fn dash_manifest_has_ended(manifest: &str) -> bool {
    match roxmltree::Document::parse(manifest) {
        Ok(document) => {
            let root = document.root_element();
            root.has_tag_name("MPD") && root.attribute("type") != Some("dynamic")
        }
        Err(error) => {
            debug!(%error, "could not parse the DASH manifest to check for its end");
            false
        }
    }
}

fn map_streamlink_error(msg: &str) -> ExtractorError {
    let lower = msg.to_lowercase();
    if lower.contains("no plugin can handle url") {
        return ExtractorError::UnsupportedExtractor;
    }
    if lower.contains("no streams found") || lower.contains("no playable streams") {
        return ExtractorError::NoStreamsFound;
    }
    ExtractorError::Other(msg.to_string())
}

#[derive(Debug, Clone, Deserialize)]
struct StreamlinkJson {
    #[serde(default)]
    plugin: Option<String>,
    #[serde(default)]
    metadata: Option<StreamlinkMetadata>,
    #[serde(default)]
    streams: Option<HashMap<String, StreamlinkStream>>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct StreamlinkMetadata {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct StreamlinkStream {
    #[serde(rename = "type", default)]
    stream_type: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
    #[serde(default)]
    master: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::ProxyEndpoint;

    #[test]
    fn dash_streams_are_labelled_dash_and_fragmented_mp4() {
        for url in [
            "https://cdn.example/live/manifest.mpd",
            "https://cdn.example/live/manifest.mpd?token=1",
            "https://cdn.example/live/stream?format=dash",
        ] {
            let format = infer_stream_format(Some("dash"), url);
            assert_eq!(format, StreamFormat::Dash, "{url}");
            assert_eq!(infer_media_format(format, url), MediaFormat::Fmp4);
        }
        assert_eq!(
            infer_stream_format(Some("DASH"), "https://cdn.example/a.flv"),
            StreamFormat::Dash
        );
        assert_eq!(
            infer_stream_format(None, "https://cdn.example/live/manifest.mpd?x=1"),
            StreamFormat::Dash
        );
    }

    #[test]
    fn other_stream_types_keep_their_labels() {
        use StreamFormat::{Flv, Hls, Mp4};
        let cases = [
            (Some("hls"), "https://cdn.example/a", Hls),
            (Some("http"), "https://cdn.example/a.m3u8", Hls),
            (Some("http"), "https://cdn.example/a.flv", Flv),
            (Some("http"), "https://cdn.example/a.mp4", Mp4),
            (Some("rtmp"), "rtmp://cdn.example/live", Flv),
            (None, "https://cdn.example/a.m3u8", Hls),
            (None, "https://cdn.example/a", Flv),
        ];
        for (stream_type, url, expected) in cases {
            assert_eq!(infer_stream_format(stream_type, url), expected, "{url}");
        }
    }

    #[test]
    fn test_map_streamlink_error_unsupported() {
        let e = map_streamlink_error("No plugin can handle URL: https://x");
        assert!(matches!(e, ExtractorError::UnsupportedExtractor));
    }

    fn extractor(
        url: &str,
        cookies: Option<&str>,
        extras: serde_json::Value,
    ) -> StreamlinkExtractor {
        StreamlinkExtractor {
            twitch_token: twitch_token(url, cookies, Some(&extras)),
            extractor: Extractor::new(
                "Streamlink",
                url.to_owned(),
                crate::extractor::default::default_client(),
            ),
            config: StreamlinkConfig::from_extras(Some(&extras)),
            cookie_string: cookies.map(str::to_owned),
            proxy: ProxyTarget::System,
        }
    }

    #[test]
    fn a_proxy_reaches_streamlink_without_appearing_in_debug_output() {
        let proxied = extractor("https://www.twitch.tv/channel", None, serde_json::json!({}))
            .with_proxy(ProxyTarget::Explicit(ProxyEndpoint::new(
                "socks5h://proxy:1080",
                Some(("user".to_owned(), "secret".to_owned())),
            )));
        assert_eq!(
            proxied.build_proxy_args(),
            ["--http-proxy", "socks5h://user:secret@proxy:1080"]
        );
        assert!(!format!("{proxied:?}").contains("secret"));
        let system = extractor("https://www.twitch.tv/channel", None, serde_json::json!({}));
        assert!(system.build_proxy_args().is_empty());
    }

    #[test]
    fn only_a_direct_run_drops_the_proxy_environment() {
        let run = |proxy: ProxyTarget| {
            let extractor = extractor("https://www.twitch.tv/channel", None, serde_json::json!({}))
                .with_proxy(proxy);
            let mut cmd = tokio::process::Command::new("streamlink");
            extractor.apply_proxy(&mut cmd);
            let std = cmd.as_std();
            let args: Vec<String> = std
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let mut removed: Vec<String> = std
                .get_envs()
                .filter(|(_, value)| value.is_none())
                .map(|(key, _)| key.to_string_lossy().to_ascii_uppercase())
                .collect();
            removed.sort();
            removed.dedup();
            (args, removed)
        };
        let (args, removed) = run(ProxyTarget::Direct);
        assert!(args.is_empty());
        assert_eq!(
            removed,
            ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY"]
        );
        #[cfg(not(windows))]
        {
            let extractor = extractor("https://www.twitch.tv/channel", None, serde_json::json!({}))
                .with_proxy(ProxyTarget::Direct);
            let mut cmd = tokio::process::Command::new("streamlink");
            extractor.apply_proxy(&mut cmd);
            let lowercase = cmd
                .as_std()
                .get_envs()
                .filter(|(key, value)| value.is_none() && key.to_string_lossy() == "https_proxy")
                .count();
            assert_eq!(lowercase, 1);
        }

        let (args, removed) = run(ProxyTarget::System);
        assert!(args.is_empty() && removed.is_empty());

        let (args, removed) = run(ProxyTarget::Explicit(ProxyEndpoint::new(
            "http://proxy:8080",
            None,
        )));
        assert_eq!(args, ["--http-proxy", "http://proxy:8080"]);
        assert!(removed.is_empty());
    }

    #[test]
    fn only_a_dynamic_mpd_is_a_live_dash_manifest() {
        let mpd = |attributes: &str| {
            format!(
                r#"<?xml version="1.0"?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011"{attributes}><Period/></MPD>"#
            )
        };
        assert!(!dash_manifest_has_ended(&mpd(r#" type="dynamic""#)));
        assert!(dash_manifest_has_ended(&mpd(r#" type="static""#)));
        assert!(dash_manifest_has_ended(&mpd("")));
        assert!(!dash_manifest_has_ended(
            "<html><body>Not found</body></html>"
        ));
        assert!(!dash_manifest_has_ended("not xml"));
    }

    #[test]
    fn a_twitch_token_becomes_an_api_header() {
        let extractor = extractor(
            "https://www.twitch.tv/channel",
            Some("unique_id=abc"),
            serde_json::json!({"oauth_token": "secret-token"}),
        );
        assert_eq!(
            extractor.build_auth_args(),
            [
                "--http-cookie",
                "unique_id=abc",
                "--twitch-api-header",
                "Authorization=OAuth secret-token",
            ]
        );
        assert!(!format!("{extractor:?}").contains("secret-token"));
    }

    #[test]
    fn a_browser_auth_token_cookie_becomes_an_api_header() {
        let extractor = extractor(
            "https://www.twitch.tv/channel",
            Some("auth-token=cookie-token"),
            serde_json::json!({}),
        );
        assert_eq!(
            extractor.build_auth_args(),
            [
                "--http-cookie",
                "auth-token=cookie-token",
                "--twitch-api-header",
                "Authorization=OAuth cookie-token",
            ]
        );
    }

    #[test]
    fn without_a_token_only_cookies_are_passed() {
        for extras in [
            serde_json::json!({}),
            serde_json::json!({"oauth_token": "  "}),
        ] {
            let extractor = extractor("https://www.twitch.tv/channel", Some("a=1"), extras);
            assert_eq!(extractor.build_auth_args(), ["--http-cookie", "a=1"]);
        }
        let extractor = extractor("https://www.twitch.tv/channel", None, serde_json::json!({}));
        assert!(extractor.build_auth_args().is_empty());
    }

    #[test]
    fn a_token_is_never_sent_to_other_sites() {
        let extractor = extractor(
            "https://www.youtube.com/@channel/live",
            None,
            serde_json::json!({"oauth_token": "secret-token"}),
        );
        assert!(extractor.build_auth_args().is_empty());
    }

    #[test]
    fn test_map_streamlink_error_offline() {
        let e = map_streamlink_error("No streams found on this URL");
        assert!(matches!(e, ExtractorError::NoStreamsFound));
    }
}
