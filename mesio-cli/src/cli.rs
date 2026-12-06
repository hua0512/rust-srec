use std::path::PathBuf;
use std::time::Duration;

use clap::{ArgAction, Parser, ValueEnum};
use mesio_engine::dash::{
    AudioSelection, DashConfig, LiveStartPolicy, VideoSelection, is_valid_language_tag,
};
use mesio_engine::drm::{DrmConfig, StaticKeyProvider};
use mesio_engine::{DownloaderConfig, ProtocolSelection, ProxyEndpoint, ProxyTarget};

use crate::error::AppError;
use crate::output::provider::OutputFormat;

/// Define CLI arguments
#[derive(Parser)]
#[command(
    author = "hua0512 <https://github.com/hua0512>",
    version,
    about = "Media stream processing and download tool",
    long_about = "A powerful tool for downloading, processing, and repairing media streams.\n\
                  Part of the stream-rec project: https://github.com/hua0512/rust-rec\n\
                  \n\
                  This tool supports multiple protocols (FLV, HLS, MPEG-DASH) and can fix common\n\
                  issues such as timestamp anomalies, out-of-order frames, and metadata\n\
                  inconsistencies. It supports processing individual files, entire directories,\n\
                  or downloading directly from URLs with automatic protocol detection."
)]
pub struct CliArgs {
    /// Input file(s), directory, or URL(s) to process
    #[arg(
        required = true,
        help = "Path to file(s), directory containing media files, or URL(s) to download"
    )]
    pub input: Vec<String>,

    /// Output directory for processed files
    #[arg(
        short,
        long,
        help = "Directory where processed files will be saved (default: ./fix)"
    )]
    pub output_dir: Option<PathBuf>,

    /// Output format for processed data
    #[arg(
        short = 'O',
        long = "output-format",
        default_value = "file",
        value_enum,
        help = "Output format: 'file' for files, 'stdout' or 'stderr' to pipe the media to that stream"
    )]
    pub output_format: OutputFormat,

    /// Maximum file size with optional unit (B, KB, MB, GB, TB)
    /// Examples: "4GB", "500MB", "2048KB"
    #[arg(
        short,
        long,
        default_value = "0",
        help = "Maximum size for output files with optional unit (B, KB, MB, GB, TB). Examples: \"4GB\", \"500MB\". Use 0 for unlimited."
    )]
    pub max_size: String,

    /// Maximum duration with optional unit (s, m, h)
    /// Examples: "30m", "1.5h", "90s"
    #[arg(
        short = 'd',
        long,
        default_value = "0",
        help = "Maximum duration for output files with optional unit (s, m, h). Examples: \"30m\", \"1.5h\", \"90s\". Use 0 for unlimited."
    )]
    pub max_duration: String,

    /// Enable verbose logging
    #[arg(short, long, help = "Enable detailed debug logging")]
    pub verbose: bool,

    /// Disable writing logs to mesio.log
    #[arg(
        long = "disable-log-file",
        alias = "disable_log_file",
        help = "Disable writing logs to mesio.log"
    )]
    pub disable_log_file: bool,

    /// Enable keyframe index injection
    #[arg(
        short = 'k',
        long,
        action = ArgAction::Set,
        num_args = 0..=1,
        require_equals = true,
        default_value_t = true,
        default_missing_value = "true",
        help = "Inject keyframe index in metadata for better seeking (disable with --keyframe-index=false)"
    )]
    pub keyframe_index: bool,

    /// Enable processing pipeline (disabled by default)
    #[arg(
        long = "fix",
        help = "Enable processing/fixing pipeline (by default streams are downloaded as raw data)"
    )]
    pub enable_fix: bool,

    /// Channel size for processing channels
    #[arg(
        short = 'b',
        long,
        default_value = "64",
        help = "Channel size for internal processing channels"
    )]
    pub channel_size: usize,

    /// Download buffer size
    #[arg(
        long,
        default_value = "65536",
        help = "Buffer size for downloading in bytes"
    )]
    pub download_buffer: usize,

    /// Maximum time without a media tag before an FLV stream fails
    #[arg(
        long,
        default_value = "90s",
        value_name = "DURATION",
        help = "Fail an HTTP-FLV stream when no audio/video tag arrives for this long (e.g. 90s, 2m). 0 disables the watchdog"
    )]
    pub flv_stall_timeout: String,

    /// Connection timeout in seconds
    #[arg(
        long,
        default_value = "0",
        help = "Overall timeout in seconds for HTTP requests"
    )]
    pub timeout: u64,

    /// Connection timeout in seconds
    #[arg(
        long,
        default_value = "30",
        help = "Connection timeout in seconds (time to establish initial connection)"
    )]
    pub connect_timeout: u64,

    /// Read timeout in seconds
    #[arg(
        long,
        default_value = "30",
        help = "Read timeout in seconds (maximum time between receiving data chunks)"
    )]
    pub read_timeout: u64,

    /// Deprecated no-op retained for CLI compatibility.
    #[arg(long, default_value = "30", hide = true)]
    pub write_timeout: u64,

    /// Proxy URL (e.g., "http://proxy.example.com:8080")
    #[arg(
        long,
        help = "Proxy server URL for downloads (e.g., \"http://proxy.example.com:8080\")"
    )]
    pub proxy: Option<String>,

    /// Proxy type
    #[arg(long, default_value = "http", help = "Proxy type", value_enum)]
    pub proxy_type: ProxyType,

    /// Proxy username
    #[arg(long, help = "Username for proxy authentication")]
    pub proxy_user: Option<String>,

    /// Proxy password
    #[arg(long, help = "Password for proxy authentication")]
    pub proxy_pass: Option<String>,

    /// Use system proxy settings for downloads
    #[arg(
        long,
        action = ArgAction::Set,
        num_args = 0..=1,
        require_equals = true,
        default_value_t = true,
        default_missing_value = "true",
        help = "Use system proxy settings for downloads if no explicit proxy is configured (disable with --use-system-proxy=false)"
    )]
    pub use_system_proxy: bool,

    /// Output file name template with placeholders
    #[arg(
        short = 'n',
        long = "name",
        help = "Output file name template with placeholders (e.g., %u%Y%m%d_%H%M%S_p%i'). Supported placeholders: %u (unique identifier), %Y (year), %m (month), %d (day), %H (hour), %M (minute), %S (second), %i (output index)",
        default_value = "%u%Y%m%d_%H%M%S_p%i"
    )]
    pub output_name_template: String,

    /// Custom HTTP headers for download requests
    #[arg(
        long = "header",
        short = 'H',
        help = "Add custom HTTP header to requests (can be used multiple times). Format: 'Name: Value'",
        value_name = "HEADER"
    )]
    pub headers: Vec<String>,

    /// Custom parameters for download requests
    #[arg(
        long = "param",
        short = 'p',
        help = "Add custom parameter to requests (can be used multiple times). Format: 'Name=Value'",
        value_name = "PARAM"
    )]
    pub params: Vec<String>,

    /// Show progress bars for operations
    #[arg(
        short = 'P',
        long = "progress",
        default_value = "false",
        help = "Show progress bars for download and processing operations"
    )]
    pub show_progress: bool,

    /// Disable all proxy settings for downloads
    #[arg(
        long,
        help = "Disable all proxy settings (including system proxy) for downloads"
    )]
    pub no_proxy: bool,

    /// Number of concurrent HLS segment downloads
    #[arg(
        long,
        default_value = "3",
        help = "Maximum number of concurrent segment downloads for HLS streams"
    )]
    pub hls_concurrency: u32,

    /// HLS playlist fetch timeout in seconds
    #[arg(
        long,
        default_value = "15",
        help = "Timeout for fetching the initial HLS playlist in seconds"
    )]
    pub hls_playlist_fetch_timeout: u64,

    /// HLS playlist minimum refresh interval in seconds
    #[arg(
        long,
        default_value = "1",
        help = "Minimum interval for refreshing HLS playlists in seconds"
    )]
    pub hls_playlist_min_refresh_interval: u64,

    /// HLS playlist retry attempts
    #[arg(
        long,
        default_value = "5",
        help = "Number of retry attempts for failed HLS playlist downloads"
    )]
    pub hls_playlist_retries: u32,

    /// Segment retry attempts for HLS downloads
    #[arg(
        long,
        default_value = "3",
        help = "Number of retry attempts for failed HLS segment downloads"
    )]
    pub hls_retries: u32,

    /// HLS segment timeout in seconds
    #[arg(
        long,
        default_value = "10",
        help = "Timeout for individual HLS segment downloads in seconds"
    )]
    pub hls_segment_timeout: u64,

    /// Live HLS stall watchdog
    #[arg(
        long,
        default_value = "60s",
        value_name = "DURATION",
        help = "Fail a live HLS stream when no media arrives for this long (e.g. 60s, 2m). 0 disables the watchdog"
    )]
    pub hls_max_stall: String,

    /// Total retry budget for one HLS segment
    #[arg(
        long,
        default_value = "45s",
        value_name = "DURATION",
        help = "Give up on an HLS segment once it has been retried for this long, then skip it (e.g. 45s, 2m). 0 removes the cap"
    )]
    pub hls_segment_retry_deadline: String,

    /// Deprecated no-op retained for CLI compatibility.
    #[arg(
        long,
        action = ArgAction::Set,
        num_args = 0..=1,
        require_equals = true,
        default_value_t = true,
        default_missing_value = "true",
        hide = true
    )]
    pub hls_cache_playlists: bool,

    /// Protocol of URL inputs
    #[arg(
        long,
        default_value = "auto",
        value_enum,
        help = "Protocol of URL inputs: 'auto' detects it from the URL (.flv, .m3u8, .mpd)"
    )]
    pub protocol: ProtocolArg,

    /// DASH video Representation policy
    #[arg(
        long,
        default_value = "highest",
        value_name = "POLICY",
        value_parser = parse_video_quality,
        help = "DASH video quality: 'highest', 'lowest', 'max-height=N' (highest bandwidth at most N pixels tall) or 'bandwidth=N' (closest to N bits/s)"
    )]
    pub dash_video_quality: VideoSelection,

    /// DASH audio Representation policy
    #[arg(
        long,
        default_value = "highest",
        value_name = "POLICY",
        value_parser = parse_audio_quality,
        help = "DASH audio quality within the chosen language: 'highest', 'lowest' or 'bandwidth=N' (closest to N bits/s)"
    )]
    pub dash_audio_quality: AudioSelection,

    /// Preferred DASH audio language
    #[arg(
        long,
        value_name = "LANG",
        value_parser = parse_language_tag,
        help = "Preferred DASH audio language as a language tag (e.g. 'en', 'pt-BR'); any language is used when none matches"
    )]
    pub dash_audio_lang: Option<String>,

    /// Skip separate DASH audio tracks; audio carried inside the video
    /// Representation is kept.
    #[arg(
        long,
        conflicts_with = "dash_no_video",
        help = "Do not record separate audio tracks of DASH streams (audio inside the video track is kept)"
    )]
    pub dash_no_audio: bool,

    /// Record DASH audio only
    #[arg(long, help = "Do not record the video track of DASH streams")]
    pub dash_no_video: bool,

    /// Number of concurrent DASH segment downloads per track
    #[arg(
        long,
        default_value = "5",
        value_parser = clap::value_parser!(u32).range(1..),
        help = "Maximum number of concurrent segment downloads per DASH track"
    )]
    pub dash_concurrency: u32,

    /// DASH manifest fetch timeout in seconds
    #[arg(
        long,
        default_value = "15",
        value_parser = clap::value_parser!(u64).range(1..),
        help = "Timeout for each DASH manifest (MPD) or segment index request in seconds"
    )]
    pub dash_manifest_timeout: u64,

    /// DASH manifest minimum refresh interval in seconds
    #[arg(
        long,
        default_value = "1",
        value_parser = clap::value_parser!(u64).range(1..),
        help = "Minimum interval between refreshes of a live DASH manifest in seconds; the MPD's minimumUpdatePeriod applies when longer"
    )]
    pub dash_min_refresh_interval: u64,

    /// DASH manifest refresh retry attempts
    #[arg(
        long,
        default_value = "5",
        help = "Number of consecutive failed DASH manifest refreshes tolerated before the stream fails; also the retries of a failed segment index request"
    )]
    pub dash_manifest_retries: u32,

    /// DASH segment timeout in seconds
    #[arg(
        long,
        default_value = "10",
        value_parser = clap::value_parser!(u64).range(1..),
        help = "Timeout for individual DASH segment downloads in seconds"
    )]
    pub dash_segment_timeout: u64,

    /// Segment retry attempts for DASH downloads
    #[arg(
        long,
        default_value = "3",
        help = "Number of retry attempts for failed DASH segment downloads"
    )]
    pub dash_retries: u32,

    /// Where recording of a live DASH stream starts
    #[arg(
        long,
        default_value = "auto",
        value_name = "POLICY",
        value_parser = parse_live_start,
        help = "Where recording of a live DASH stream starts: 'auto' (the MPD's suggested presentation delay, else three segments behind the live edge), 'edge' (newest segment) or 'delay=SECONDS' behind the live edge"
    )]
    pub dash_live_start: LiveStartPolicy,

    /// DRM decryption key specification (repeatable): KID:KEY, *:KEY, or bare 32-hex KEY.
    /// Validated inside `drm_config()` rather than via a clap `value_parser` so malformed
    /// secrets are never echoed back in clap error output.
    #[arg(
        long = "key",
        value_name = "KID:KEY",
        help = "DRM CENC decryption key (repeatable): 32-hex KID:KEY (UUID hyphens and 0x prefix allowed), *:KEY, or bare 32-hex KEY for DASH and HLS fMP4 streams"
    )]
    pub drm_keys: Vec<String>,

    /// Path to a text file containing DRM decryption keys (one per line)
    #[arg(
        long = "key-file",
        value_name = "FILE",
        help = "Path to a text file with DRM CENC decryption keys (one KID:KEY, *:KEY, or KEY per line; '#' and '//' comments ignored)"
    )]
    pub drm_key_file: Option<PathBuf>,

    /// Force IPv4
    #[arg(
        short = '4',
        long = "ipv4",
        help = "Force IPv4 for downloads",
        default_value = "false"
    )]
    pub force_ipv4: bool,

    /// Force IPv6
    #[arg(
        short = '6',
        long = "ipv6",
        help = "Force IPv6 for downloads",
        default_value = "false"
    )]
    pub force_ipv6: bool,

    /// HTTP version preference
    #[arg(
        long = "http-version",
        help = "HTTP version: 'auto' (default; HTTP/2 when an https server offers it and no proxy is in use, which needs --no-proxy because system-proxy mode counts as a proxy; otherwise, and for FLV, HTTP/1.1), 'http2' (HTTP/2 only; fails on servers and http:// URLs without HTTP/2), 'http1' (HTTP/1.1 only)",
        default_value = "auto",
        value_parser = ["auto", "http2", "http1"]
    )]
    pub http_version: String,

    /// TCP keep-alive interval for HTTP/2 connections (seconds)
    #[arg(
        long = "http2-keepalive",
        help = "TCP keep-alive interval in seconds for maintaining HTTP/2 connections (default: 20)",
        default_value = "20"
    )]
    pub http2_keepalive: u64,
}

/// Proxy protocol scheme used when `--proxy` is given without a scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum ProxyType {
    /// HTTP proxy
    #[default]
    Http,
    /// HTTPS proxy
    Https,
    /// SOCKS5 proxy
    Socks5,
}

/// Protocol of URL inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum ProtocolArg {
    /// Detect from the URL
    #[default]
    Auto,
    /// HTTP-FLV
    Flv,
    /// HLS playlist
    Hls,
    /// MPEG-DASH manifest (MPD)
    Dash,
}

impl From<ProtocolArg> for ProtocolSelection {
    fn from(protocol: ProtocolArg) -> Self {
        match protocol {
            ProtocolArg::Auto => ProtocolSelection::Auto,
            ProtocolArg::Flv => ProtocolSelection::Flv,
            ProtocolArg::Hls => ProtocolSelection::Hls(Default::default()),
            ProtocolArg::Dash => ProtocolSelection::Dash(Default::default()),
        }
    }
}

impl CliArgs {
    /// Resolves proxy flags (`--no-proxy`, `--proxy`, `--proxy-type`,
    /// `--proxy-user`, `--proxy-pass`, `--use-system-proxy`) into a
    /// [`ProxyTarget`].
    pub fn proxy_target(&self) -> ProxyTarget {
        if self.no_proxy {
            return ProxyTarget::Direct;
        }
        if let Some(raw_url) = self.proxy.as_deref() {
            let trimmed = raw_url.trim();
            let normalized = if trimmed.contains("://") {
                trimmed.to_owned()
            } else {
                let scheme = match self.proxy_type {
                    ProxyType::Http => "http",
                    ProxyType::Https => "https",
                    ProxyType::Socks5 => "socks5",
                };
                format!("{scheme}://{trimmed}")
            };
            let mut endpoint = ProxyEndpoint::from_url(&normalized);
            if let (Some(username), Some(password)) = (&self.proxy_user, &self.proxy_pass) {
                endpoint.username = Some(username.clone());
                endpoint.password = Some(password.clone());
            }
            return ProxyTarget::Explicit(endpoint);
        }
        if self.use_system_proxy {
            ProxyTarget::System
        } else {
            ProxyTarget::Direct
        }
    }

    /// DASH engine configuration from the `--dash-*` options over the shared
    /// HTTP settings in `base`.
    pub fn dash_config(&self, base: DownloaderConfig) -> Result<DashConfig, AppError> {
        let concurrency = usize::try_from(self.dash_concurrency)
            .map_err(|_| AppError::InvalidInput("Invalid DASH concurrency".to_string()))?;
        let mut config = DashConfig {
            base,
            live_start: self.dash_live_start,
            ..DashConfig::default()
        };
        config.selection.video = self.dash_video_quality;
        config.selection.audio = self.dash_audio_quality;
        config.selection.include_video = !self.dash_no_video;
        config.selection.include_audio = !self.dash_no_audio;
        config.selection.audio_language = self.dash_audio_lang.clone();
        config.scheduler.download_concurrency = concurrency;
        config.manifest.fetch_timeout = Duration::from_secs(self.dash_manifest_timeout);
        config.manifest.min_refresh_interval = Duration::from_secs(self.dash_min_refresh_interval);
        config.manifest.max_refresh_retries = self.dash_manifest_retries;
        config.fetcher.segment_download_timeout = Duration::from_secs(self.dash_segment_timeout);
        config.fetcher.max_segment_retries = self.dash_retries;
        config
            .validate()
            .map_err(|error| AppError::InvalidInput(error.to_string()))?;
        Ok(config)
    }

    /// Build the DRM decryption configuration from `--key-file` and `--key`.
    ///
    /// Keys from `--key-file` are loaded first; explicit `--key` flags are
    /// applied on top so CLI flags override matching KIDs from the file.
    pub fn drm_config(&self) -> Result<(DrmConfig, usize), AppError> {
        let mut provider = if let Some(path) = &self.drm_key_file {
            StaticKeyProvider::from_key_file(path)
                .map_err(|err| AppError::InvalidInput(err.to_string()))?
        } else {
            StaticKeyProvider::new()
        };
        for spec in &self.drm_keys {
            provider
                .add_key_spec(spec)
                .map_err(|err| AppError::InvalidInput(err.to_string()))?;
        }
        let count = provider.len();
        Ok((DrmConfig::with_static_keys(provider), count))
    }
}

/// Parses `--dash-video-quality`.
fn parse_video_quality(value: &str) -> Result<VideoSelection, String> {
    let value = value.trim().to_ascii_lowercase();
    match value.as_str() {
        "highest" => return Ok(VideoSelection::Highest),
        "lowest" => return Ok(VideoSelection::Lowest),
        _ => {}
    }
    if let Some(height) = value.strip_prefix("max-height=") {
        return parse_positive(height, "max-height").map(VideoSelection::MaxHeight);
    }
    if let Some(bandwidth) = value.strip_prefix("bandwidth=") {
        return parse_positive(bandwidth, "bandwidth").map(VideoSelection::ClosestBandwidth);
    }
    Err(format!(
        "expected 'highest', 'lowest', 'max-height=N' or 'bandwidth=N', got '{value}'"
    ))
}

/// Parses `--dash-audio-quality`.
fn parse_audio_quality(value: &str) -> Result<AudioSelection, String> {
    let value = value.trim().to_ascii_lowercase();
    match value.as_str() {
        "highest" => return Ok(AudioSelection::Highest),
        "lowest" => return Ok(AudioSelection::Lowest),
        _ => {}
    }
    if let Some(bandwidth) = value.strip_prefix("bandwidth=") {
        return parse_positive(bandwidth, "bandwidth").map(AudioSelection::ClosestBandwidth);
    }
    Err(format!(
        "expected 'highest', 'lowest' or 'bandwidth=N', got '{value}'"
    ))
}

/// Parses `--dash-live-start`.
fn parse_live_start(value: &str) -> Result<LiveStartPolicy, String> {
    let value = value.trim().to_ascii_lowercase();
    match value.as_str() {
        "auto" => return Ok(LiveStartPolicy::PresentationDelay(None)),
        "edge" => return Ok(LiveStartPolicy::LiveEdge),
        _ => {}
    }
    if let Some(seconds) = value.strip_prefix("delay=") {
        let delay = seconds
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
            .ok_or_else(|| {
                format!("delay must be a non-negative number of seconds, got '{seconds}'")
            })?;
        return Ok(LiveStartPolicy::PresentationDelay(Some(delay)));
    }
    Err(format!(
        "expected 'auto', 'edge' or 'delay=SECONDS', got '{value}'"
    ))
}

/// Parses `--dash-audio-lang` as a language tag shape: subtags of 1 to 8
/// ASCII letters or digits separated by '-'. Matching against the MPD is
/// case-insensitive, so the case is kept as given.
fn parse_language_tag(value: &str) -> Result<String, String> {
    let tag = value.trim();
    if is_valid_language_tag(tag) {
        Ok(tag.to_string())
    } else {
        Err(format!(
            "expected a language tag such as 'en' or 'pt-BR', got '{value}'"
        ))
    }
}

fn parse_positive<T>(value: &str, name: &str) -> Result<T, String>
where
    T: std::str::FromStr + PartialEq + Default,
{
    match value.trim().parse::<T>() {
        Ok(number) if number != T::default() => Ok(number),
        _ => Err(format!("{name} must be a positive integer, got '{value}'")),
    }
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderMap, HeaderValue, REFERER};

    use super::*;

    fn parse(extra: &[&str]) -> Result<CliArgs, clap::Error> {
        let mut argv = vec!["mesio"];
        argv.extend_from_slice(extra);
        argv.push("https://example.com/live.mpd");
        CliArgs::try_parse_from(argv)
    }

    fn dash_config(extra: &[&str]) -> DashConfig {
        parse(extra)
            .unwrap()
            .dash_config(DownloaderConfig::default())
            .unwrap()
    }

    #[test]
    fn command_definition_is_valid() {
        use clap::CommandFactory;
        CliArgs::command().debug_assert();
    }

    #[test]
    fn default_on_flags_can_be_turned_off_without_swallowing_the_url() {
        let defaults = parse(&[]).unwrap();
        assert!(defaults.keyframe_index && defaults.use_system_proxy);

        let off = parse(&["--keyframe-index=false", "--use-system-proxy=false"]).unwrap();
        assert!(!off.keyframe_index && !off.use_system_proxy);

        // A bare flag stays a switch: the URL after `-k` is still the input.
        let bare = parse(&["-k"]).unwrap();
        assert!(bare.keyframe_index);
        assert_eq!(bare.input, ["https://example.com/live.mpd"]);
    }

    #[test]
    fn dash_defaults_match_the_engine() {
        let config = dash_config(&[]);
        let engine = DashConfig::default();
        assert_eq!(config.selection.video, engine.selection.video);
        assert_eq!(config.selection.audio, engine.selection.audio);
        assert_eq!(config.selection.audio_language, None);
        assert!(config.selection.include_video);
        assert!(config.selection.include_audio);
        assert_eq!(
            config.scheduler.download_concurrency,
            engine.scheduler.download_concurrency
        );
        assert_eq!(config.manifest.fetch_timeout, engine.manifest.fetch_timeout);
        assert_eq!(
            config.manifest.min_refresh_interval,
            engine.manifest.min_refresh_interval
        );
        assert_eq!(
            config.manifest.max_refresh_retries,
            engine.manifest.max_refresh_retries
        );
        assert_eq!(
            config.fetcher.segment_download_timeout,
            engine.fetcher.segment_download_timeout
        );
        assert_eq!(
            config.fetcher.max_segment_retries,
            engine.fetcher.max_segment_retries
        );
        assert_eq!(config.live_start, engine.live_start);
    }

    #[test]
    fn dash_flags_map_to_the_engine_config() {
        let config = dash_config(&[
            "--dash-video-quality",
            "max-height=720",
            "--dash-audio-quality",
            "bandwidth=128000",
            "--dash-audio-lang",
            "pt-BR",
            "--dash-no-video",
            "--dash-concurrency",
            "2",
            "--dash-manifest-timeout",
            "7",
            "--dash-min-refresh-interval",
            "3",
            "--dash-manifest-retries",
            "9",
            "--dash-segment-timeout",
            "20",
            "--dash-retries",
            "4",
            "--dash-live-start",
            "delay=12.5",
        ]);
        assert_eq!(config.selection.video, VideoSelection::MaxHeight(720));
        assert_eq!(
            config.selection.audio,
            AudioSelection::ClosestBandwidth(128_000)
        );
        assert_eq!(config.selection.audio_language.as_deref(), Some("pt-BR"));
        assert!(!config.selection.include_video);
        assert!(config.selection.include_audio);
        assert_eq!(config.scheduler.download_concurrency, 2);
        assert_eq!(config.manifest.fetch_timeout, Duration::from_secs(7));
        assert_eq!(config.manifest.min_refresh_interval, Duration::from_secs(3));
        assert_eq!(config.manifest.max_refresh_retries, 9);
        assert_eq!(
            config.fetcher.segment_download_timeout,
            Duration::from_secs(20)
        );
        assert_eq!(config.fetcher.max_segment_retries, 4);
        assert_eq!(
            config.live_start,
            LiveStartPolicy::PresentationDelay(Some(Duration::from_millis(12_500)))
        );

        assert!(!dash_config(&["--dash-no-audio"]).selection.include_audio);
    }

    #[test]
    fn dash_requests_use_the_shared_http_settings() {
        let mut headers = HeaderMap::new();
        headers.insert(REFERER, HeaderValue::from_static("https://example.com/"));
        let base = DownloaderConfig {
            timeout: Duration::from_secs(40),
            connect_timeout: Duration::from_secs(5),
            read_timeout: Duration::from_secs(6),
            headers: headers.clone(),
            params: vec![("token".to_string(), "abc".to_string())],
            force_ipv4: true,
            proxy: ProxyTarget::Explicit(ProxyEndpoint::new("socks5://127.0.0.1:1080", None)),
            ..DownloaderConfig::default()
        };

        let config = parse(&[]).unwrap().dash_config(base.clone()).unwrap();
        assert_eq!(config.base.timeout, base.timeout);
        assert_eq!(config.base.connect_timeout, base.connect_timeout);
        assert_eq!(config.base.read_timeout, base.read_timeout);
        assert_eq!(config.base.headers, headers);
        assert_eq!(config.base.params, base.params);
        assert_eq!(config.base.user_agent, base.user_agent);
        assert!(config.base.force_ipv4);
        assert_eq!(
            config.base.proxy,
            ProxyTarget::Explicit(ProxyEndpoint::new("socks5://127.0.0.1:1080", None))
        );
    }

    #[test]
    fn proxy_flags_resolve_to_proxy_target() {
        assert_eq!(parse(&[]).unwrap().proxy_target(), ProxyTarget::System);
        assert_eq!(
            parse(&["--no-proxy", "--proxy", "http://127.0.0.1:8080"])
                .unwrap()
                .proxy_target(),
            ProxyTarget::Direct
        );
        assert_eq!(
            parse(&["--use-system-proxy=false"]).unwrap().proxy_target(),
            ProxyTarget::Direct
        );
        assert_eq!(
            parse(&[
                "--proxy",
                "127.0.0.1:1080",
                "--proxy-type",
                "socks5",
                "--proxy-user",
                "alice",
                "--proxy-pass",
                "secret",
            ])
            .unwrap()
            .proxy_target(),
            ProxyTarget::Explicit(ProxyEndpoint::new(
                "socks5://127.0.0.1:1080",
                Some(("alice".into(), "secret".into())),
            ))
        );
        assert_eq!(
            parse(&["--proxy", "socks5h://proxy.example:1080"])
                .unwrap()
                .proxy_target(),
            ProxyTarget::Explicit(ProxyEndpoint::new("socks5h://proxy.example:1080", None))
        );
    }

    #[test]
    fn video_quality_accepts_each_policy() {
        assert_eq!(parse_video_quality("highest"), Ok(VideoSelection::Highest));
        assert_eq!(parse_video_quality("LOWEST"), Ok(VideoSelection::Lowest));
        assert_eq!(
            parse_video_quality("max-height=1080"),
            Ok(VideoSelection::MaxHeight(1080))
        );
        assert_eq!(
            parse_video_quality("bandwidth=2500000"),
            Ok(VideoSelection::ClosestBandwidth(2_500_000))
        );
        for invalid in [
            "best",
            "max-height=0",
            "max-height=-1",
            "max-height=",
            "bandwidth=0",
            "bandwidth=fast",
        ] {
            assert!(parse_video_quality(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn audio_quality_accepts_each_policy() {
        assert_eq!(parse_audio_quality("highest"), Ok(AudioSelection::Highest));
        assert_eq!(parse_audio_quality("lowest"), Ok(AudioSelection::Lowest));
        assert_eq!(
            parse_audio_quality("bandwidth=96000"),
            Ok(AudioSelection::ClosestBandwidth(96_000))
        );
        for invalid in ["max-height=720", "bandwidth=0", ""] {
            assert!(parse_audio_quality(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn live_start_accepts_each_policy() {
        assert_eq!(
            parse_live_start("auto"),
            Ok(LiveStartPolicy::PresentationDelay(None))
        );
        assert_eq!(parse_live_start("edge"), Ok(LiveStartPolicy::LiveEdge));
        assert_eq!(
            parse_live_start("delay=30"),
            Ok(LiveStartPolicy::PresentationDelay(Some(
                Duration::from_secs(30)
            )))
        );
        for invalid in ["delay=-1", "delay=", "delay=NaN", "start"] {
            assert!(parse_live_start(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn audio_language_must_look_like_a_language_tag() {
        assert_eq!(parse_language_tag("en"), Ok("en".to_string()));
        assert_eq!(
            parse_language_tag(" zh-Hans-CN "),
            Ok("zh-Hans-CN".to_string())
        );
        for invalid in ["", "en-", "-en", "en_US", "english language", "abcdefghi"] {
            assert!(parse_language_tag(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn invalid_dash_flags_are_rejected() {
        for invalid in [
            &["--dash-no-audio", "--dash-no-video"][..],
            &["--dash-concurrency", "0"],
            &["--dash-manifest-timeout", "0"],
            &["--dash-min-refresh-interval", "0"],
            &["--dash-segment-timeout", "0"],
            &["--dash-video-quality", "best"],
            &["--dash-live-start", "delay=x"],
            &["--protocol", "rtmp"],
        ] {
            assert!(parse(invalid).is_err(), "{invalid:?}");
        }
    }

    #[tokio::test]
    async fn drm_flags_load_key_file_with_cli_overrides_and_reject_invalid_specs() {
        use mesio_engine::drm::KeyRequest;

        let (disabled, count) = parse(&[]).unwrap().drm_config().unwrap();
        assert!(!disabled.is_enabled());
        assert_eq!(count, 0);

        let dir = tempfile::tempdir().unwrap();
        let key_file = dir.path().join("keys.txt");
        std::fs::write(
            &key_file,
            "# comment\n\n00112233445566778899aabbccddeeff:11111111111111111111111111111111\n// another comment\n*:22222222222222222222222222222222\n",
        )
        .unwrap();

        let (drm, count) = parse(&[
            "--key-file",
            key_file.to_str().unwrap(),
            "--key",
            "00112233-4455-6677-8899-aabbccddeeff:33333333333333333333333333333333",
        ])
        .unwrap()
        .drm_config()
        .unwrap();
        assert!(drm.is_enabled());
        assert_eq!(count, 2);

        let req = |kid| KeyRequest {
            kid,
            scheme: None,
            pssh_boxes: Vec::new(),
            key_uri: None,
            key_format: None,
            manifest_keys: Vec::new(),
        };
        let provider = drm.key_provider.unwrap();
        let overridden = provider
            .resolve_key(&req([
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
                0xee, 0xff,
            ]))
            .await
            .unwrap();
        assert_eq!(overridden, Some([0x33; 16]));

        let fallback = provider.resolve_key(&req([0xff; 16])).await.unwrap();
        assert_eq!(fallback, Some([0x22; 16]));

        // Malformed secret must be rejected without echoing the key material.
        let secret = "deadbeefdeadbeefdeadbeefdeadbeez";
        let err = parse(&["--key", secret]).unwrap().drm_config().unwrap_err();
        assert!(matches!(err, AppError::InvalidInput(_)));
        assert!(!err.to_string().contains(secret));

        let missing_file = dir.path().join("does-not-exist.txt");
        assert!(
            parse(&["--key-file", missing_file.to_str().unwrap()])
                .unwrap()
                .drm_config()
                .is_err()
        );
    }
}
