//! Download engine trait and related types.

use async_trait::async_trait;
use jiff::Timestamp;
use parking_lot::RwLock;
use pipeline_common::PipelineConfig;
use pipeline_common::{AudioCodecInfo, DiscontinuityChange, SplitReason, VideoCodecInfo};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, mpsc};
use tokio_util::sync::CancellationToken;

use srec_core::domain::credential::CredentialBinding;
use srec_core::domain::proxy::ProxyTarget;

/// Type of download engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EngineType {
    /// FFmpeg-based download.
    #[default]
    Ffmpeg,
    /// Streamlink-based download.
    Streamlink,
    /// Native Mesio engine.
    Mesio,
}

impl EngineType {
    /// Get the string representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg",
            Self::Streamlink => "streamlink",
            Self::Mesio => "mesio",
        }
    }
}

impl std::str::FromStr for EngineType {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "ffmpeg" => Ok(Self::Ffmpeg),
            "streamlink" => Ok(Self::Streamlink),
            "mesio" => Ok(Self::Mesio),
            _ => Err(format!("Unknown engine type: {}", s)),
        }
    }
}

impl std::fmt::Display for EngineType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Stream protocol selected for a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DownloadProtocol {
    /// HLS playlist/segment stream.
    Hls,
    /// FLV stream.
    Flv,
    /// MPEG-DASH manifest (MPD) stream.
    Dash,
    /// Protocol was not known at the call site.
    #[default]
    Unknown,
}

impl DownloadProtocol {
    /// Build a protocol from the platform stream-format label.
    pub fn from_format_label(label: &str) -> Self {
        match label.to_ascii_lowercase().as_str() {
            "hls" | "m3u8" => Self::Hls,
            "flv" => Self::Flv,
            "dash" | "mpd" => Self::Dash,
            _ => Self::Unknown,
        }
    }

    /// Stable lowercase label for logs and metrics.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Hls => "hls",
            Self::Flv => "flv",
            Self::Dash => "dash",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone)]
struct TitleTemplateSource {
    raw_template: String,
    platform: String,
}

/// Manifest-level DRM key tag metadata passed to a dynamic [`DrmKeyProvider`].
#[derive(Clone, PartialEq, Eq)]
pub struct DrmManifestKey {
    /// Optional `#EXT-X-KEY` URI (e.g. `bili://...`, `skd://...`, `data:...`).
    pub uri: Option<String>,
    /// Optional `#EXT-X-KEY` `KEYFORMAT`.
    pub key_format: Option<String>,
    /// Optional parsed 16-byte `KEYID`.
    pub key_id: Option<[u8; 16]>,
}

impl std::fmt::Debug for DrmManifestKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrmManifestKey")
            .field("has_uri", &self.uri.is_some())
            .field("key_format", &self.key_format)
            .field("has_key_id", &self.key_id.is_some())
            .finish()
    }
}

/// Request context supplied to a dynamic [`DrmKeyProvider`] when a protected
/// segment requires a 16-byte AES-128 content decryption key.
#[derive(Clone)]
pub struct DrmKeyRequest {
    /// 16-byte Key ID (`tenc.default_KID`, `seig.KID`, or manifest `default_KID`).
    pub kid: [u8; 16],
    /// Optional `#EXT-X-KEY` URI (first active tag).
    pub key_uri: Option<String>,
    /// Optional `#EXT-X-KEY` `KEYFORMAT` (first active tag).
    pub key_format: Option<String>,
    /// All active sample-level DRM key entries advertised by the manifest.
    pub manifest_keys: Vec<DrmManifestKey>,
}

impl std::fmt::Debug for DrmKeyRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrmKeyRequest")
            .field("has_non_zero_kid", &(self.kid != [0u8; 16]))
            .field("has_key_uri", &self.key_uri.is_some())
            .field("key_format", &self.key_format)
            .field("manifest_key_count", &self.manifest_keys.len())
            .finish()
    }
}

/// Failure surfaced by a dynamic [`DrmKeyProvider`].
#[derive(Debug)]
pub enum DrmKeyError {
    /// Authorization or entitlement refusal (e.g. HTTP 401/403).
    Unauthorized {
        status: u16,
        url: String,
        message: String,
    },
    /// Rate limiting or risk control (e.g. HTTP 412/429).
    RateLimited {
        status: u16,
        url: String,
        retry_after: Duration,
    },
    /// Stream or license configuration is unsupported; retrying cannot succeed.
    Unsupported(String),
    /// Timed out waiting for certificate or license exchange.
    Timeout(String),
    /// Transient transport or server failure.
    Network(String),
    /// Decryption or protocol decoding failure.
    Decryption(String),
}

/// Asynchronous provider of 16-byte AES-128 content keys injected on
/// [`DownloadConfig`] so download engines remain independent of platform extractors.
pub trait DrmKeyProvider: Send + Sync + std::fmt::Debug {
    fn resolve_key<'a>(
        &'a self,
        request: &'a DrmKeyRequest,
    ) -> futures::future::BoxFuture<'a, std::result::Result<Option<[u8; 16]>, DrmKeyError>>;
}

/// Why a [`StreamUrlRefresher`] has no fresh URL.
#[derive(Debug, thiserror::Error)]
pub enum UrlRefreshError {
    /// The URL is not one this download was given.
    #[error("the URL belongs to no source of this download")]
    UnknownSource,
    /// The platform no longer offers the stream from the same server.
    #[error("the platform no longer offers this stream from the same server")]
    ServerGone,
    /// Asking the platform failed.
    #[error("could not ask the platform for a fresh URL: {0}")]
    Lookup(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// A fresh URL for a stream that is being downloaded.
#[derive(Clone, PartialEq, Eq)]
pub struct RefreshedUrl {
    pub url: String,
    /// When the server stops accepting `url`, if known.
    pub expires_at: Option<Timestamp>,
}

impl std::fmt::Debug for RefreshedUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RefreshedUrl")
            .field("url", &srec_core::utils::url::redact_url_for_log(&self.url))
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Supplies fresh signed URLs, injected on [`DownloadConfig`] so download
/// engines remain independent of platform extractors.
pub trait StreamUrlRefresher: Send + Sync + std::fmt::Debug {
    /// A fresh URL for the same rendition from the same server as `current`,
    /// which is one of the download's sources or was returned here before.
    fn refresh<'a>(
        &'a self,
        current: &'a str,
    ) -> futures::future::BoxFuture<'a, std::result::Result<RefreshedUrl, UrlRefreshError>>;
}

/// Keeps a download's signed URLs valid.
#[derive(Debug, Clone)]
pub struct UrlRefresh {
    pub refresher: Arc<dyn StreamUrlRefresher>,
    /// When the server stops accepting the download's URLs.
    pub expires_at: Timestamp,
}

/// Another server to measure next to the one a download uses.
#[derive(Debug)]
pub struct ComparisonSource {
    pub source: DownloadSource,
    /// Held while the comparison runs. Each one downloads the stream a second
    /// time, so the recorder limits how many run at once.
    pub permit: OwnedSemaphorePermit,
}

/// Finds servers to compare a slow download with, injected on
/// [`DownloadConfig`] like [`StreamUrlRefresher`].
pub trait ComparisonSources: Send + Sync + std::fmt::Debug {
    /// The rendition at `current` with a fresh URL on another server. `None`
    /// when the platform offers no other server, or when no comparison may
    /// start now.
    fn find<'a>(
        &'a self,
        current: &'a str,
    ) -> futures::future::BoxFuture<'a, Option<ComparisonSource>>;
}

/// A candidate stream source URL paired with its canonical lowercase CDN
/// identifier (from `StreamInfo.extras["cdn"]` or URL host, never paths or
/// query tokens).
#[derive(Clone, PartialEq, Eq)]
pub struct DownloadSource {
    pub url: String,
    pub cdn_key: Option<String>,
}

impl DownloadSource {
    /// Construct a source with an explicit optional CDN identifier.
    pub fn new(url: impl Into<String>, cdn_key: Option<String>) -> Self {
        let cdn_key = cdn_key
            .map(|k| k.trim().to_ascii_lowercase())
            .filter(|k| !k.is_empty());
        Self {
            url: url.into(),
            cdn_key,
        }
    }

    /// Construct a source whose CDN key falls back to the URL's lowercase host.
    pub fn from_url(url: impl Into<String>) -> Self {
        let url = url.into();
        let cdn_key = srec_core::utils::url::extract_host(&url)
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty());
        Self { url, cdn_key }
    }
}

impl std::fmt::Debug for DownloadSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadSource")
            .field("url", &srec_core::utils::url::redact_url_for_log(&self.url))
            .field("cdn_key", &self.cdn_key)
            .finish()
    }
}

/// Configuration for a download.
#[derive(Clone)]
pub struct DownloadConfig {
    pub managed_credentials: bool,
    pub credential_binding: Option<CredentialBinding>,
    /// Stream URL to download.
    pub url: String,
    /// Ordered backup sources to try if `url` fails to start (or mid-stream on
    /// segmented protocols). Each source preserves its canonical CDN key for
    /// exact failure attribution.
    pub fallback_sources: Vec<DownloadSource>,
    /// Canonical CDN identifier (normalized `extras["cdn"]` or URL host) for
    /// `url`. Never contains URL paths or query tokens.
    pub cdn_key: Option<String>,
    /// Output directory.
    pub output_dir: PathBuf,
    /// Output filename template.
    pub filename_template: String,
    title_template: Option<TitleTemplateSource>,
    /// Output file format (e.g., "flv", "mp4").
    pub output_format: String,
    /// Maximum segment duration in seconds (0 = no limit).
    pub max_segment_duration_secs: u64,
    /// Maximum segment size in bytes (0 = no limit).
    pub max_segment_size_bytes: u64,
    /// How the engine connects. Engine processes on a direct target do not
    /// inherit proxy environment variables either.
    pub proxy: ProxyTarget,
    /// Cookies for authentication.
    pub cookies: Option<String>,
    /// Additional headers.
    pub headers: Vec<(String, String)>,
    /// Streamer ID for tracking.
    pub streamer_id: String,
    /// Streamer display name for notifications.
    pub streamer_name: String,
    /// Session ID for tracking.
    pub session_id: String,
    /// First session-scoped segment index for this download attempt.
    pub initial_segment_index: u32,
    /// Stream protocol selected for this download.
    pub protocol: DownloadProtocol,
    /// When true, [`Self::protocol`] overrides URL-based protocol heuristics
    /// (used for direct downloads where the user or HTTP prober already
    /// confirmed the wire format).
    pub force_protocol: bool,

    // --- Pipeline Configuration Fields ---
    /// Whether to enable stream processing through fix pipelines (HlsPipeline/FlvPipeline).
    /// When false, stream data is written directly without pipeline processing.
    /// Default: true
    pub enable_processing: bool,

    /// Override configuration for engines.
    /// Map of engine_id -> config value.
    pub engines_override: Option<serde_json::Value>,

    /// Optional per-download dynamic DRM key provider (e.g. platform license negotiation).
    pub drm_key_provider: Option<Arc<dyn DrmKeyProvider>>,

    /// Replaces signed URLs before they expire. Only the Mesio engine's HLS
    /// downloads use it; others run until the server refuses the URL.
    pub url_refresh: Option<UrlRefresh>,

    /// Finds other servers when video arrives slowly. Only the Mesio engine's
    /// FLV downloads use it.
    pub comparison_sources: Option<Arc<dyn ComparisonSources>>,
}

impl DownloadConfig {
    /// Create a new download config with required fields.
    pub fn new(
        url: impl Into<String>,
        output_dir: impl Into<PathBuf>,
        streamer_id: impl Into<String>,
        streamer_name: impl Into<String>,
        session_id: impl Into<String>,
    ) -> Self {
        Self {
            managed_credentials: false,
            credential_binding: None,
            url: url.into(),
            fallback_sources: Vec::new(),
            cdn_key: None,
            output_dir: output_dir.into(),
            filename_template: "{streamer}-%Y%m%d-%H%M%S-{title}".to_string(),
            title_template: None,
            output_format: "flv".to_string(),
            max_segment_duration_secs: 0,
            max_segment_size_bytes: 0,
            proxy: ProxyTarget::Direct,
            cookies: None,
            headers: Vec::new(),
            streamer_id: streamer_id.into(),
            streamer_name: streamer_name.into(),
            session_id: session_id.into(),
            initial_segment_index: 0,
            protocol: DownloadProtocol::Unknown,
            force_protocol: false,
            enable_processing: true,
            engines_override: None,
            drm_key_provider: None,
            url_refresh: None,
            comparison_sources: None,
        }
    }

    /// Set ordered backup sources to try if the primary URL fails to start.
    pub fn with_fallback_sources(mut self, sources: Vec<DownloadSource>) -> Self {
        self.fallback_sources = sources
            .into_iter()
            .map(|mut source| {
                source.cdn_key = source
                    .cdn_key
                    .map(|k| k.trim().to_ascii_lowercase())
                    .filter(|k| !k.is_empty());
                source
            })
            .collect();
        self
    }

    /// Set ordered backup URLs to try if the primary URL fails to start,
    /// deriving each source's CDN key from its URL host.
    pub fn with_fallback_urls(mut self, urls: Vec<String>) -> Self {
        self.fallback_sources = urls.into_iter().map(DownloadSource::from_url).collect();
        self
    }

    /// Set the canonical CDN identifier for failure attribution on `url`.
    pub fn with_cdn_key(mut self, cdn_key: impl Into<String>) -> Self {
        let key = cdn_key.into().trim().to_ascii_lowercase();
        self.cdn_key = (!key.is_empty()).then_some(key);
        self
    }

    /// Resolve the canonical lowercase CDN key corresponding to `url` (matching
    /// primary `url` or `fallback_sources`, falling back to the URL's lowercase
    /// host). Never returns URL paths or query tokens.
    pub fn cdn_key_for_url(&self, url: &str) -> Option<String> {
        if url == self.url {
            if let Some(key) = self
                .cdn_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
            {
                return Some(key.to_ascii_lowercase());
            }
        } else if let Some(source) = self.fallback_sources.iter().find(|s| s.url == url)
            && let Some(key) = source
                .cdn_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
        {
            return Some(key.to_ascii_lowercase());
        }
        srec_core::utils::url::extract_host(url)
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
    }

    /// Set the filename template.
    pub fn with_filename_template(mut self, template: impl Into<String>) -> Self {
        self.filename_template = template.into();
        self.title_template = None;
        self
    }

    /// Render the initial recording filename template from `{streamer}`, `{title}`,
    /// and `{platform}`, retaining the template source so mid-stream title-change
    /// splits can re-render `{title}` for subsequent segment files.
    pub fn with_recording_template(
        mut self,
        raw_template: impl Into<String>,
        platform: impl Into<String>,
        title: &str,
    ) -> Self {
        let raw_template = raw_template.into();
        let platform = platform.into();
        self.filename_template = srec_core::domain::filename::render_recording_filename_template(
            &raw_template,
            &self.streamer_name,
            title,
            &platform,
        );
        self.title_template = Some(TitleTemplateSource {
            raw_template,
            platform,
        });
        self
    }

    /// Update `filename_template` for a new live stream title.
    pub(crate) fn set_stream_title(&mut self, title: &str) {
        if let Some(source) = &self.title_template {
            self.filename_template =
                srec_core::domain::filename::render_recording_filename_template(
                    &source.raw_template,
                    &self.streamer_name,
                    title,
                    &source.platform,
                );
        }
    }

    /// Set the output format.
    pub fn with_output_format(mut self, format: impl Into<String>) -> Self {
        self.output_format = format.into();
        self
    }

    /// Set the stream protocol selected for the download.
    pub fn with_protocol(mut self, protocol: DownloadProtocol) -> Self {
        self.protocol = protocol;
        self
    }

    /// Force the selected [`Self::protocol`] to take precedence over URL heuristics.
    pub fn with_force_protocol(mut self, force: bool) -> Self {
        self.force_protocol = force;
        self
    }

    /// Set the first session-scoped segment index for this download attempt.
    pub fn with_initial_segment_index(mut self, index: u32) -> Self {
        self.initial_segment_index = index;
        self
    }

    /// Set the maximum segment duration.
    pub fn with_max_segment_duration(mut self, secs: u64) -> Self {
        self.max_segment_duration_secs = secs;
        self
    }

    /// Set the maximum segment size.
    pub fn with_max_segment_size(mut self, bytes: u64) -> Self {
        self.max_segment_size_bytes = bytes;
        self
    }

    /// Set how the engine connects.
    pub fn with_proxy(mut self, proxy: ProxyTarget) -> Self {
        self.proxy = proxy;
        self
    }

    /// Set cookies.
    pub fn with_cookies(mut self, cookies: impl Into<String>) -> Self {
        self.cookies = Some(cookies.into());
        self
    }

    /// Add a header.
    pub fn with_header(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((key.into(), value.into()));
        self
    }

    /// Enable or disable stream processing through fix pipelines.
    pub fn with_processing_enabled(mut self, enabled: bool) -> Self {
        self.enable_processing = enabled;
        self
    }

    /// Set engine overrides.
    pub fn with_engines_override(mut self, overrides: Option<serde_json::Value>) -> Self {
        self.engines_override = overrides;
        self
    }

    /// Attach a per-download dynamic DRM key provider.
    pub fn with_drm_key_provider(mut self, provider: Arc<dyn DrmKeyProvider>) -> Self {
        self.drm_key_provider = Some(provider);
        self
    }

    /// Keep the download's signed URLs valid.
    pub fn with_url_refresh(mut self, refresh: UrlRefresh) -> Self {
        self.url_refresh = Some(refresh);
        self
    }

    /// Compare the download with other servers when video arrives slowly.
    pub fn with_comparison_sources(mut self, sources: Arc<dyn ComparisonSources>) -> Self {
        self.comparison_sources = Some(sources);
        self
    }

    /// Build the common pipeline configuration from the part limits.
    pub fn build_pipeline_config(&self) -> PipelineConfig {
        let mut builder = PipelineConfig::builder()
            .max_file_size(self.max_segment_size_bytes)
            .channel_size(64);

        if self.max_segment_duration_secs > 0 {
            builder = builder.max_duration(Duration::from_secs(self.max_segment_duration_secs));
        }

        builder.build()
    }
}

impl std::fmt::Debug for DownloadConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DownloadConfig")
            .field("streamer_id", &self.streamer_id)
            .field("session_id", &self.session_id)
            .field("managed_credentials", &self.managed_credentials)
            .field("has_drm_key_provider", &self.drm_key_provider.is_some())
            .field("has_url_refresh", &self.url_refresh.is_some())
            .field("network_material", &"[redacted]")
            .finish_non_exhaustive()
    }
}

/// Status of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadStatus {
    /// Download is starting.
    Starting,
    /// Download is in progress.
    Downloading,
    /// Download is paused.
    Paused,
    /// Download completed successfully.
    Completed,
    /// Download failed.
    Failed,
    /// Download was cancelled.
    Cancelled,
}

impl DownloadStatus {
    /// Stable lowercase string representation for APIs.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Progress information for a download.
#[derive(Debug, Clone)]
pub struct DownloadProgress {
    /// Total bytes downloaded.
    pub bytes_downloaded: u64,
    /// Download duration in seconds (wall-clock elapsed time).
    pub duration_secs: f64,
    /// Current download speed in bytes/sec.
    pub speed_bytes_per_sec: u64,
    /// Number of segments completed.
    pub segments_completed: u32,
    /// Current segment being downloaded.
    pub current_segment: Option<String>,
    /// Total media duration in seconds (from segment metadata or timestamps).
    pub media_duration_secs: f64,
    /// Playback ratio: media_duration / elapsed_time (>1.0 = faster than real-time).
    pub playback_ratio: f64,
}

impl Default for DownloadProgress {
    fn default() -> Self {
        Self {
            bytes_downloaded: 0,
            duration_secs: 0.0,
            speed_bytes_per_sec: 0,
            segments_completed: 0,
            current_segment: None,
            media_duration_secs: 0.0,
            playback_ratio: 0.0,
        }
    }
}

/// Information about a completed segment.
#[derive(Debug, Clone)]
pub struct SegmentInfo {
    /// Path to the segment file.
    pub path: PathBuf,
    /// Segment duration in seconds.
    pub duration_secs: f64,
    /// Segment size in bytes.
    pub size_bytes: u64,
    /// Segment index (0-based).
    pub index: u32,
    /// Timestamp when segment recording started (from the start callback).
    pub started_at: Option<Timestamp>,
    /// Timestamp when segment was completed.
    pub completed_at: Timestamp,
    /// Why the writer closed this segment, if it was split rather than ended.
    pub split_reason: Option<SplitReason>,
}

impl SegmentInfo {
    /// Code persisted as the segment's `split_reason_code`.
    pub fn split_reason_code(&self) -> Option<&'static str> {
        self.split_reason.as_ref().map(SplitReason::code)
    }

    /// Details persisted as the segment's `split_reason_details_json`.
    pub fn split_reason_details_json(&self) -> Option<String> {
        self.split_reason
            .as_ref()
            .and_then(split_reason_details_json)
    }

    /// The manual cut request this segment's split fulfils.
    pub fn manual_request_id(&self) -> Option<u64> {
        match self.split_reason {
            Some(SplitReason::Manual { request_id }) => Some(request_id),
            _ => None,
        }
    }

    /// Whether the writer closed this segment for a mid-stream split that
    /// preserves live continuity (codec/resolution change, manual cut, or
    /// stream title change) and must not be discarded as a stray short clip.
    pub fn split_by_format_change(&self) -> bool {
        matches!(
            self.split_reason,
            Some(
                SplitReason::VideoCodecChange { .. }
                    | SplitReason::AudioCodecChange { .. }
                    | SplitReason::ResolutionChange { .. }
                    | SplitReason::Manual { .. }
                    | SplitReason::TitleChange { .. }
            )
        )
    }
}

fn video_codec_change_json(from: &VideoCodecInfo, to: &VideoCodecInfo) -> serde_json::Value {
    serde_json::json!({
        "from": {
            "codec": from.codec,
            "profile": from.profile,
            "level": from.level,
            "width": from.width,
            "height": from.height,
            "signature": from.signature,
        },
        "to": {
            "codec": to.codec,
            "profile": to.profile,
            "level": to.level,
            "width": to.width,
            "height": to.height,
            "signature": to.signature,
        },
    })
}

fn audio_codec_change_json(from: &AudioCodecInfo, to: &AudioCodecInfo) -> serde_json::Value {
    serde_json::json!({
        "from": {
            "codec": from.codec,
            "sample_rate": from.sample_rate,
            "channels": from.channels,
            "signature": from.signature,
        },
        "to": {
            "codec": to.codec,
            "sample_rate": to.sample_rate,
            "channels": to.channels,
            "signature": to.signature,
        },
    })
}

fn discontinuity_change_json(change: &DiscontinuityChange) -> serde_json::Value {
    match change {
        DiscontinuityChange::VideoCodec { from, to } => serde_json::json!({
            "code": "video_codec_change",
            "details": video_codec_change_json(from, to),
        }),
        DiscontinuityChange::AudioCodec { from, to } => serde_json::json!({
            "code": "audio_codec_change",
            "details": audio_codec_change_json(from, to),
        }),
        DiscontinuityChange::Resolution { from, to } => serde_json::json!({
            "code": "resolution_change",
            "details": {
                "from": { "width": from.0, "height": from.1 },
                "to": { "width": to.0, "height": to.1 },
            },
        }),
        DiscontinuityChange::StreamStructure { description } => serde_json::json!({
            "code": "stream_structure_change",
            "details": { "description": description },
        }),
    }
}

fn split_reason_details_json(reason: &SplitReason) -> Option<String> {
    let details = match reason {
        SplitReason::Manual { request_id } => serde_json::json!({ "request_id": request_id }),
        SplitReason::TitleChange { from, to } => serde_json::json!({ "from": from, "to": to }),
        SplitReason::VideoCodecChange { from, to } => video_codec_change_json(from, to),
        SplitReason::AudioCodecChange { from, to } => audio_codec_change_json(from, to),
        SplitReason::ResolutionChange { from, to } => serde_json::json!({
            "from": { "width": from.0, "height": from.1 },
            "to": { "width": to.0, "height": to.1 },
        }),
        SplitReason::StreamStructureChange { description } => {
            serde_json::json!({ "description": description })
        }
        SplitReason::DiscontinuityWithDetails(details) => {
            let mut obj = serde_json::Map::new();
            if let Some(delta_ms) = details.timestamp_delta_ms {
                obj.insert(
                    "timestamp_delta_ms".to_string(),
                    serde_json::json!(delta_ms),
                );
            }
            if details.timestamp_reset {
                obj.insert("timestamp_reset".to_string(), serde_json::json!(true));
            }
            if let Some(change) = &details.format_change {
                obj.insert(
                    "format_change".to_string(),
                    discontinuity_change_json(change),
                );
            }
            if obj.is_empty() {
                return None;
            }
            serde_json::Value::Object(obj)
        }
        SplitReason::SizeLimit
        | SplitReason::DurationLimit
        | SplitReason::HeaderReceived
        | SplitReason::Discontinuity
        | SplitReason::EndOfStream => return None,
    };

    serde_json::to_string(&details).ok()
}

/// Serializable subset of [`std::io::ErrorKind`] used by the output-root write gate.
///
/// `std::io::ErrorKind` does not implement `Serialize`/`Deserialize` and has many
/// variants we don't care about. This enum covers the kinds the gate classifies
/// distinctly for notifications and recovery messaging; everything else falls
/// into [`IoErrorKindSer::Other`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IoErrorKindSer {
    /// `ENOENT` — path or one of its ancestors does not exist. The fingerprint
    /// of a stale Docker bind mount where the host source directory was
    /// renamed/deleted leaving an orphaned inode.
    NotFound,
    /// `ENOSPC` — disk full.
    StorageFull,
    /// `EACCES`/`EPERM` — permission denied.
    PermissionDenied,
    /// `EROFS` — filesystem mounted read-only.
    ReadOnlyFilesystem,
    /// Probe or operation timed out (e.g., hung NFS mount during the startup probe).
    TimedOut,
    /// Any other `io::ErrorKind` we don't classify distinctly.
    Other,
}

impl IoErrorKindSer {
    pub fn to_io_kind(self) -> std::io::ErrorKind {
        match self {
            Self::NotFound => std::io::ErrorKind::NotFound,
            Self::StorageFull => std::io::ErrorKind::StorageFull,
            Self::PermissionDenied => std::io::ErrorKind::PermissionDenied,
            Self::ReadOnlyFilesystem => std::io::ErrorKind::ReadOnlyFilesystem,
            Self::TimedOut => std::io::ErrorKind::TimedOut,
            Self::Other => std::io::ErrorKind::Other,
        }
    }

    /// Classify a [`std::io::ErrorKind`] into the gate's narrower enum.
    pub fn from_io_kind(kind: std::io::ErrorKind) -> Self {
        match kind {
            // ENOTDIR (Unix) / ERROR_DIRECTORY (Windows) → NotADirectory;
            // ERROR_ALREADY_EXISTS (Windows, what create_dir_all surfaces
            // when an ancestor component exists as a non-directory) →
            // AlreadyExists. All three mean "the gate-tracked path has no
            // usable directory", so bucket with NotFound — same "stale
            // mount / restart container" recovery text applies.
            std::io::ErrorKind::NotFound
            | std::io::ErrorKind::NotADirectory
            | std::io::ErrorKind::AlreadyExists => Self::NotFound,
            std::io::ErrorKind::StorageFull => Self::StorageFull,
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            std::io::ErrorKind::ReadOnlyFilesystem => Self::ReadOnlyFilesystem,
            std::io::ErrorKind::TimedOut => Self::TimedOut,
            _ => Self::Other,
        }
    }

    /// Stable lowercase string for log fields and `notification.*.description.<key>` lookups.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::StorageFull => "storage_full",
            Self::PermissionDenied => "permission_denied",
            Self::ReadOnlyFilesystem => "read_only",
            Self::TimedOut => "timed_out",
            Self::Other => "other",
        }
    }
}

/// Classified error kind for download failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadFailureKind {
    /// A bound diagnostic obtained fresh media; retry uses the session budget.
    CredentialRecovery,
    /// No eligible account; keep the logical session pending without circuit breaking.
    CredentialUnavailable,
    /// HTTP 4xx client error (not rate-limiting). Resource permanently unavailable at this URL.
    HttpClientError { status: u16 },
    /// HTTP 429 Too Many Requests.
    RateLimited,
    /// HTTP 5xx server error (transient).
    HttpServerError { status: u16 },
    /// Network-level failure: connection refused/reset, DNS, TLS, timeout.
    Network,
    /// Local filesystem I/O error (write failure, disk full) that does NOT
    /// affect the entire output root. Reserved for cases where the failure is
    /// scoped to a single file or operation; for root-wide failures use
    /// [`Self::OutputRootUnavailable`] instead so the write gate can short-circuit.
    Io,
    /// Output root (e.g. a configured recording directory) is unwritable.
    /// Caught at the filesystem boundary by the output-root write gate; does
    /// not count toward the engine circuit breaker because it is infrastructure,
    /// not engine fault.
    OutputRootUnavailable { io_kind: IoErrorKindSer },
    /// Stream source unavailable (all sources failed, playlist empty, stream ended).
    SourceUnavailable,
    /// Configuration/protocol error (invalid URL, unsupported protocol).
    Configuration,
    /// The engine refused to start because the stream uses a feature it does
    /// not record, such as DRM. Starting again during the same broadcast
    /// cannot succeed, so the recorder waits for the broadcast to end.
    UnsupportedStream,
    /// External process exited abnormally (FFmpeg, Streamlink).
    ProcessExit { code: Option<i32> },
    /// Writer/pipeline processing error (FLV decode, segment processing).
    Processing,
    /// Download was cancelled.
    Cancelled,
    /// Catch-all.
    Other,
}

impl DownloadFailureKind {
    pub fn requests_credential_diagnostic(self, engine: EngineType) -> bool {
        matches!(
            (engine, self),
            (
                EngineType::Mesio,
                Self::HttpClientError { status: 401 | 403 }
            ) | (
                EngineType::Ffmpeg | EngineType::Streamlink,
                Self::ProcessExit { .. } | Self::Other
            )
        )
    }
    /// Whether this failure should count toward the circuit breaker.
    ///
    /// Permanent HTTP client errors (4xx except 429), configuration errors and
    /// unsupported streams are NOT counted because they indicate the specific
    /// resource is gone, misconfigured or unrecordable, not that the engine is
    /// malfunctioning. Output-root
    /// failures are also excluded because they are infrastructure-level and
    /// already gated by the output-root gate; routing them
    /// into the engine circuit breaker would double-block recovery.
    pub fn affects_circuit_breaker(&self) -> bool {
        !matches!(
            self,
            Self::HttpClientError { .. }
                | Self::Configuration
                | Self::UnsupportedStream
                | Self::Cancelled
                | Self::OutputRootUnavailable { .. }
                | Self::CredentialUnavailable
        )
    }

    /// Whether the download could succeed if retried.
    pub fn is_recoverable(&self) -> bool {
        matches!(
            self,
            Self::RateLimited
                | Self::CredentialRecovery
                | Self::CredentialUnavailable
                | Self::HttpServerError { .. }
                | Self::Network
                | Self::Io
                | Self::OutputRootUnavailable { .. }
                | Self::SourceUnavailable
                | Self::ProcessExit { .. }
                | Self::Other
        )
    }

    /// Classify the first `std::io::Error` in `err`'s `source()` chain.
    ///
    /// Returns `None` when the chain holds no `std::io::Error`, so each caller
    /// keeps its own default for non-I/O failures ([`EngineStartError::from`]
    /// uses [`Self::Other`], the mesio writer settlement path keeps
    /// [`Self::Processing`]).
    ///
    /// Every kind the output-root gate tracks — `ENOENT`, `ENOSPC`, `EACCES`,
    /// `EROFS`, and probe timeouts, i.e. every [`IoErrorKindSer`] except
    /// [`IoErrorKindSer::Other`] — becomes [`Self::OutputRootUnavailable`];
    /// anything else is a plain [`Self::Io`], scoped to the single file or
    /// operation that failed.
    ///
    /// **Callers must pair `OutputRootUnavailable` with a gate record.**
    /// [`Self::affects_circuit_breaker`] is false for that kind, so nothing
    /// throttles a retry except `OutputRootGate` rejecting the next start;
    /// reporting it while the root is still Healthy leaves the streamer in an
    /// unbounded reconnect loop. `DownloadManager::prepare_output_dir_for_path`
    /// satisfies this by calling `gate.record_failure` before it converts the
    /// error; a caller that cannot must downgrade to [`Self::Io`], which keeps
    /// the breaker as backpressure.
    pub fn from_error_chain(err: &(dyn std::error::Error + 'static)) -> Option<Self> {
        let io_kind = IoErrorKindSer::from_io_kind(io_error_kind_in_chain(err)?);
        Some(match io_kind {
            IoErrorKindSer::Other => Self::Io,
            IoErrorKindSer::NotFound
            | IoErrorKindSer::StorageFull
            | IoErrorKindSer::PermissionDenied
            | IoErrorKindSer::ReadOnlyFilesystem
            | IoErrorKindSer::TimedOut => Self::OutputRootUnavailable { io_kind },
        })
    }
}

/// Error returned by [`DownloadEngine::run`] carrying a classified
/// [`DownloadFailureKind`] so the manager can make informed retry and
/// circuit-breaker decisions without hardcoding `Other`.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct EngineStartError {
    /// Classified failure kind.
    pub kind: DownloadFailureKind,
    /// Human-readable error message.
    pub message: String,
}

impl EngineStartError {
    /// Create a new `EngineStartError`.
    pub fn new(kind: DownloadFailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl From<srec_core::CoreError> for EngineStartError {
    fn from(err: srec_core::CoreError) -> Self {
        // `DownloadFailureKind::from_error_chain` walks the source chain for the
        // first `std::io::Error`, so filesystem failures on the recording path
        // reach the manager and the write gate as infra-level rather than
        // collapsing to `Other` and losing their retry/circuit-breaker context.
        let kind =
            DownloadFailureKind::from_error_chain(&err).unwrap_or(DownloadFailureKind::Other);
        Self {
            kind,
            message: err.to_string(),
        }
    }
}

/// Walk `err`'s `std::error::Error::source()` chain and return the
/// `std::io::ErrorKind` of the first `std::io::Error` encountered, if any.
fn io_error_kind_in_chain(err: &(dyn std::error::Error + 'static)) -> Option<std::io::ErrorKind> {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = current {
        if let Some(io_err) = e.downcast_ref::<std::io::Error>() {
            return Some(io_err.kind());
        }
        current = e.source();
    }
    None
}

/// Events emitted by download engines.
/// How the engine observed the end of a stream when emitting
/// [`SegmentEvent::DownloadCompleted`].
///
/// Different signals carry different confidence about whether the upstream
/// stream is *actually* over vs. whether we just got disconnected and the
/// streamer will reappear with a fresh URL.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EngineEndSignal {
    /// HLS playlist contained `#EXT-X-ENDLIST`. The platform itself marked
    /// the stream as complete — definitively over.
    HlsEndlist,
    /// The DASH presentation was static, or its MPD turned static or gained
    /// an end, and every segment was recorded. Definitively over, like
    /// [`Self::HlsEndlist`].
    DashEnd,
    /// Connection closed cleanly with no explicit end marker. Could be EOF,
    /// could be a reconnect-friendly drop. Ambiguous; the lifecycle should
    /// hold the session in hysteresis to absorb a possible resume.
    CleanDisconnect,
    /// Subprocess (ffmpeg / streamlink) exited with status 0. Ambiguous —
    /// could be EOF, could be the process being killed cleanly externally.
    SubprocessExitZero,
    /// Engine doesn't expose a finer signal. Treat as non-authoritative
    /// (default for back-fill / unknown engines).
    #[default]
    Unknown,
}

impl EngineEndSignal {
    /// Short, stable label for logging / metrics.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HlsEndlist => "hls_endlist",
            Self::DashEnd => "dash_end",
            Self::CleanDisconnect => "clean_disconnect",
            Self::SubprocessExitZero => "subprocess_exit_zero",
            Self::Unknown => "unknown",
        }
    }

    /// Whether the signal is the platform asserting the stream is over,
    /// rather than a disconnect that a reconnect may follow.
    pub fn is_authoritative(&self) -> bool {
        match self {
            Self::HlsEndlist | Self::DashEnd => true,
            Self::CleanDisconnect | Self::SubprocessExitZero | Self::Unknown => false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum SegmentEvent {
    /// A new segment has started recording.
    SegmentStarted {
        /// Path to the segment file being written.
        path: PathBuf,
        /// Sequence number of the segment (0-based).
        sequence: u32,
        started_at: Timestamp,
    },
    /// A segment was completed.
    SegmentCompleted(SegmentInfo),
    /// Download progress update.
    Progress(DownloadProgress),
    /// The engine selected (or failed over to) an active CDN source within
    /// this download attempt. `cdn_key` is a normalized CDN label or host and
    /// never contains URL paths or query tokens.
    SourceSelected { cdn_key: String },
    /// Download completed.
    ///
    /// `engine_signal` tells the recorder FSM what *kind*
    /// of end this was — important because a clean TCP close (mesio FLV) is
    /// not authoritative the way an HLS `#EXT-X-ENDLIST` (mesio HLS) is.
    /// Engines populate this on emission; the manager forwards it into
    /// `DownloadTerminalEvent::Completed.engine_signal` unchanged.
    DownloadCompleted {
        total_bytes: u64,
        total_duration_secs: f64,
        total_segments: u32,
        engine_signal: EngineEndSignal,
    },
    /// Download failed.
    DownloadFailed {
        /// Classified error kind for programmatic decisions.
        kind: DownloadFailureKind,
        /// Human-readable error message for logging and display.
        message: String,
    },
    /// The recording output filesystem failed. Must precede the terminal
    /// event so the manager records the failure before ending event consumption.
    /// Only output-side errors belong here; input/network I/O must not gate storage.
    OutputIoError {
        /// Resolved output directory the engine was writing to. The
        /// manager passes this to `gate.record_failure` so `resolve_root`
        /// can determine the gate key.
        output_dir: PathBuf,
        /// Filesystem failure classification, independent of diagnostic text.
        io_kind: IoErrorKindSer,
        /// Human-readable detail from the engine (e.g., "ffmpeg: No space
        /// left on device, exit 228"). Shown in logs and the gate's
        /// RootMeta.last_error_msg.
        detail: String,
    },
}

/// Handle to an active download.
pub struct DownloadHandle {
    pub manual_split: Arc<pipeline_common::ManualSplitControl>,
    /// Unique download ID.
    pub id: String,
    /// Engine type used.
    pub engine_type: EngineType,
    /// Download configuration shared with engines.
    pub config: Arc<RwLock<DownloadConfig>>,
    /// Cancellation token.
    pub cancellation_token: CancellationToken,
    /// Event sender for segment events.
    pub event_tx: mpsc::Sender<SegmentEvent>,
    /// Start time.
    pub started_at: Timestamp,
    /// Absolute instant by which this download must have finished finalizing,
    /// published by `DownloadManager::shutdown_until` before it cancels.
    ///
    /// `None` for an ordinary stop, where the engine is free to use its whole
    /// configured `graceful_stop_timeout_secs`. During shutdown that timeout
    /// can exceed the process-wide budget, so engines clamp against this
    /// through [`Self::graceful_stop_budget`] and finish inside it.
    stop_deadline: tokio::sync::watch::Sender<Option<tokio::time::Instant>>,
}

impl DownloadHandle {
    /// Keep attempt ownership and stop deadlines while an adapter intercepts
    /// private output events. The acquisition process is still the same attempt.
    pub(super) fn with_output(
        &self,
        config: DownloadConfig,
        event_tx: mpsc::Sender<SegmentEvent>,
    ) -> Self {
        Self {
            id: self.id.clone(),
            engine_type: self.engine_type,
            config: Arc::new(RwLock::new(config)),
            cancellation_token: self.cancellation_token.clone(),
            manual_split: self.manual_split.clone(),
            event_tx,
            started_at: self.started_at,
            stop_deadline: self.stop_deadline.clone(),
        }
    }
    /// Create a new download handle.
    pub fn new(
        id: impl Into<String>,
        engine_type: EngineType,
        config: DownloadConfig,
        event_tx: mpsc::Sender<SegmentEvent>,
    ) -> Self {
        Self {
            id: id.into(),
            manual_split: Arc::default(),
            engine_type,
            config: Arc::new(RwLock::new(config)),
            cancellation_token: CancellationToken::new(),
            event_tx,
            started_at: Timestamp::now(),
            stop_deadline: tokio::sync::watch::channel(None).0,
        }
    }

    /// Tighten the absolute deadline for child-process finalization.
    ///
    /// Called before `cancel` so an engine that reads its budget on the
    /// cancellation branch always sees the deadline that applies to it.
    pub fn set_stop_deadline(&self, deadline: tokio::time::Instant) {
        self.stop_deadline.send_if_modified(|current| {
            if current.is_none_or(|previous| deadline < previous) {
                *current = Some(deadline);
                true
            } else {
                false
            }
        });
    }

    /// A second shutdown request can tighten an already-cancelled attempt.
    /// CancellationToken alone cannot wake that attempt a second time.
    pub(crate) fn stop_deadline_updates(
        &self,
    ) -> tokio::sync::watch::Receiver<Option<tokio::time::Instant>> {
        self.stop_deadline.subscribe()
    }

    /// Build a writer callback that re-renders `{title}` for files opened after
    /// a title-change split (including manual or format splits that absorbed one).
    pub(crate) fn split_template_resolver(
        &self,
    ) -> Option<impl Fn(&SplitReason) -> Option<String> + Send + Sync + 'static + use<>> {
        let (source, streamer_name) = {
            let config = self.config.read();
            (config.title_template.clone()?, config.streamer_name.clone())
        };
        let manual_split = self.manual_split.clone();
        Some(move |reason: &SplitReason| {
            let title = manual_split.take_split_title(reason)?;
            Some(
                srec_core::domain::filename::render_recording_filename_template(
                    &source.raw_template,
                    &streamer_name,
                    &title,
                    &source.platform,
                ),
            )
        })
    }

    /// The graceful-stop window this engine may actually use.
    ///
    /// `configured` is clamped to whatever remains before the deadline set by
    /// [`Self::set_stop_deadline`]. Without the clamp a 60s engine default
    /// outlives a 30s process shutdown budget, and the engine child is killed
    /// mid-finalization instead of being asked to finish.
    pub fn graceful_stop_budget(&self, configured: Duration) -> Duration {
        let Some(deadline) = *self.stop_deadline.borrow() else {
            return configured;
        };
        configured.min(deadline.saturating_duration_since(tokio::time::Instant::now()))
    }

    /// Cancel the download.
    pub fn cancel(&self) {
        self.manual_split.close(false);
        self.cancellation_token.cancel();
    }

    /// Check if the download is cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.cancellation_token.is_cancelled()
    }

    /// Snapshot the current download configuration.
    pub fn config_snapshot(&self) -> DownloadConfig {
        self.config.read().clone()
    }

    /// Apply in-place configuration updates.
    pub fn update_config<F>(&self, updater: F)
    where
        F: FnOnce(&mut DownloadConfig),
    {
        let mut cfg = self.config.write();
        updater(&mut cfg);
    }
}

/// Information about an active download.
#[derive(Debug, Clone)]
pub struct DownloadInfo {
    pub manual_split: pipeline_common::ManualSplitSnapshot,
    /// Download ID.
    pub id: String,
    /// Stream URL being downloaded, or empty when redacted for managed credentials.
    pub url: String,
    /// Stream CDN host (`host[:port]`), preserved even when `url` is redacted for managed credentials.
    pub cdn_host: String,
    /// Streamer ID.
    pub streamer_id: String,
    /// Session ID.
    pub session_id: String,
    /// Engine type.
    pub engine_type: EngineType,
    /// Current status.
    pub status: DownloadStatus,
    /// Progress information.
    pub progress: DownloadProgress,
    /// Start time.
    pub started_at: Timestamp,
}

/// Trait for download engines.
#[async_trait]
pub trait DownloadEngine: Send + Sync {
    /// Get the engine type.
    fn engine_type(&self) -> EngineType;

    /// Run a download to completion.
    ///
    /// Cancellation is requested through the handle. The returned future must
    /// not complete until every process and task owned by the engine has stopped
    /// and no further events can be emitted through the handle's event channel.
    async fn run(&self, handle: Arc<DownloadHandle>) -> std::result::Result<(), EngineStartError>;

    /// Check if the engine is available (e.g., binary exists).
    fn is_available(&self) -> bool;

    /// Wait for engine availability without blocking the async runtime.
    async fn wait_available(&self) -> bool {
        self.is_available()
    }

    /// Get the engine version string.
    fn version(&self) -> Option<String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn an_already_cancelled_handle_notifies_only_earlier_stop_deadlines() {
        let (events, _receiver) = mpsc::channel(1);
        let handle = DownloadHandle::new(
            "deadline",
            EngineType::Streamlink,
            DownloadConfig::new(
                "https://invalid.test/",
                ".",
                "streamer",
                "Streamer",
                "session",
            ),
            events,
        );
        let mut changes = handle.stop_deadline_updates();
        handle.cancellation_token.cancel();
        let first = tokio::time::Instant::now() + Duration::from_secs(10);
        handle.set_stop_deadline(first);
        changes.changed().await.unwrap();
        assert_eq!(*changes.borrow_and_update(), Some(first));
        handle.set_stop_deadline(first + Duration::from_secs(10));
        assert!(!changes.has_changed().unwrap());
        let earlier = tokio::time::Instant::now() + Duration::from_millis(100);
        handle.set_stop_deadline(earlier);
        changes.changed().await.unwrap();
        assert_eq!(*changes.borrow_and_update(), Some(earlier));
        assert_eq!(
            handle.graceful_stop_budget(Duration::from_secs(60)),
            Duration::from_millis(100)
        );
    }

    /// Only failures that can be the account's fault ask for a credential
    /// check: mesio's 401/403, and a failed ffmpeg/streamlink process whose
    /// cause is opaque. Generic HTTP, local and cancellation failures never
    /// mark an account.
    #[test]
    fn engine_diagnostic_gate_does_not_promote_generic_http_or_local_failures() {
        use DownloadFailureKind as Kind;

        for status in [401, 403] {
            assert!(
                Kind::HttpClientError { status }.requests_credential_diagnostic(EngineType::Mesio)
            );
        }
        assert!(
            Kind::ProcessExit { code: Some(1) }.requests_credential_diagnostic(EngineType::Ffmpeg)
        );
        for kind in [
            Kind::Io,
            Kind::Processing,
            Kind::Configuration,
            Kind::Cancelled,
            Kind::HttpClientError { status: 404 },
            Kind::SourceUnavailable,
        ] {
            for engine in [
                EngineType::Mesio,
                EngineType::Ffmpeg,
                EngineType::Streamlink,
            ] {
                assert!(
                    !kind.requests_credential_diagnostic(engine),
                    "{kind:?} {engine:?}"
                );
            }
        }
    }

    #[test]
    fn mid_stream_cuts_exempt_short_segments_and_resolve_preempted_titles() {
        let segment = |split_reason| SegmentInfo {
            path: PathBuf::from("seg.flv"),
            duration_secs: 2.0,
            size_bytes: 64 * 1024,
            index: 0,
            started_at: None,
            completed_at: Timestamp::UNIX_EPOCH,
            split_reason,
        };
        assert!(
            segment(Some(SplitReason::TitleChange {
                from: "Old".into(),
                to: "New".into(),
            }))
            .split_by_format_change()
        );
        assert!(segment(Some(SplitReason::Manual { request_id: 1 })).split_by_format_change());
        assert!(!segment(Some(SplitReason::SizeLimit)).split_by_format_change());
        assert!(!segment(Some(SplitReason::EndOfStream)).split_by_format_change());
        let detailed_discontinuity = segment(Some(SplitReason::DiscontinuityWithDetails(
            Box::new(pipeline_common::DiscontinuityDetails {
                timestamp_delta_ms: Some(4_200),
                timestamp_reset: false,
                format_change: Some(DiscontinuityChange::Resolution {
                    from: (1920, 1080),
                    to: (1600, 1280),
                }),
            }),
        )));
        assert!(!detailed_discontinuity.split_by_format_change());
        assert_eq!(
            detailed_discontinuity.split_reason_code(),
            Some("discontinuity")
        );
        let details_json: serde_json::Value = serde_json::from_str(
            &detailed_discontinuity
                .split_reason_details_json()
                .expect("discontinuity details json"),
        )
        .unwrap();
        assert_eq!(details_json["timestamp_delta_ms"], 4_200);
        assert_eq!(details_json["format_change"]["code"], "resolution_change");
        assert_eq!(
            details_json["format_change"]["details"]["from"]["width"],
            1920
        );
        assert_eq!(
            details_json["format_change"]["details"]["to"]["width"],
            1600
        );
        assert!(!segment(None).split_by_format_change());

        let (events, _rx) = mpsc::channel(1);
        let config =
            DownloadConfig::new("https://invalid.test/live.flv", ".", "s1", "Alice", "sess1")
                .with_recording_template("{streamer}-{title}", "bilibili", "Opening");
        let handle = DownloadHandle::new("dl1", EngineType::Mesio, config, events);
        handle.manual_split.enable();
        let resolver = handle.split_template_resolver().expect("template resolver");

        assert!(
            handle
                .manual_split
                .request_title_change("Opening", "Main Game")
        );
        let req = handle
            .manual_split
            .request(Duration::from_secs(30))
            .unwrap();
        let claimed = handle.manual_split.claim_split().unwrap();
        assert_eq!(
            claimed,
            SplitReason::Manual {
                request_id: req.request_id,
            }
        );
        assert_eq!(resolver(&claimed).as_deref(), Some("Alice-Main Game"));
        assert_eq!(resolver(&SplitReason::SizeLimit), None);
    }
}
