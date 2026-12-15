use std::time::Duration;

use proxy_target::ProxyTarget;
use reqwest::header::HeaderMap;

use crate::DownloadError;

pub use crate::segment_engine::config::{BufferLimits, GapSkipStrategy};

pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";

/// HTTP version preference for connections
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HttpVersionPreference {
    /// HTTP/2 when an `https` server offers it and the route is direct
    /// ([`ProxyTarget::Direct`]); HTTP/1.1 through a proxy, for cleartext
    /// `http://` URLs and for FLV downloads, which are a single long-lived
    /// response with nothing to multiplex (default).
    #[default]
    Auto,
    /// Speak HTTP/2 only, without negotiation; requests fail against servers,
    /// and `http://` URLs, that do not support HTTP/2.
    Http2Only,
    /// Force HTTP/1.1 only (disable HTTP/2)
    Http1Only,
}

/// Configurable options for the downloader
#[derive(Clone)]
pub struct DownloaderConfig {
    /// Overall timeout for the entire HTTP request (`Duration::ZERO` disables it)
    pub timeout: Duration,

    /// Connection timeout (time to establish initial connection)
    pub connect_timeout: Duration,

    /// Read timeout (maximum time between receiving data chunks)
    pub read_timeout: Duration,

    /// Whether to follow redirects
    pub follow_redirects: bool,

    /// User agent string
    pub user_agent: String,

    /// Custom HTTP headers for requests
    pub headers: HeaderMap,

    /// Custom parameters for requests
    pub params: Vec<(String, String)>,

    /// How HTTP requests reach the upstream server (default: [`ProxyTarget::System`]).
    pub proxy: ProxyTarget,

    pub danger_accept_invalid_certs: bool, // For reqwest's `danger_accept_invalid_certs`

    pub force_ipv4: bool,

    pub force_ipv6: bool,

    // --- HTTP/2 Configuration ---
    /// HTTP version preference (Auto, Http2Only, Http1Only)
    /// Note: With rustls-tls, HTTP/2 is automatically negotiated via ALPN
    pub http_version: HttpVersionPreference,

    /// TCP keep-alive interval for maintaining long-lived connections
    /// This helps keep HTTP/2 connections alive for multiplexing benefits
    /// Recommended: 15-30 seconds for media streaming
    pub http2_keep_alive_interval: Option<Duration>,

    // --- Connection Pool Configuration ---
    /// Maximum idle connections to keep per host
    /// Higher values improve HTTP/2 multiplexing for segment downloads
    /// Default: 10
    pub pool_max_idle_per_host: usize,

    /// Duration to keep idle connections alive before closing
    /// Longer timeouts improve connection reuse for streaming
    /// Default: 30 seconds
    pub pool_idle_timeout: Duration,
}

impl std::fmt::Debug for DownloaderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloaderConfig")
            .field("timeout", &self.timeout)
            .field("http_version", &self.http_version)
            .field("header_count", &self.headers.len())
            .field("parameter_count", &self.params.len())
            .field("network_material", &"[redacted]")
            .finish_non_exhaustive()
    }
}

impl Default for DownloaderConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(0),
            connect_timeout: Duration::from_secs(30),
            read_timeout: Duration::from_secs(30),
            follow_redirects: true,
            user_agent: DEFAULT_USER_AGENT.to_owned(),
            headers: HeaderMap::new(),
            params: Vec::new(),
            proxy: ProxyTarget::System,
            danger_accept_invalid_certs: false,
            force_ipv4: false,
            force_ipv6: false,
            // HTTP/2 defaults - optimized for media streaming
            http_version: HttpVersionPreference::Auto,
            http2_keep_alive_interval: Some(Duration::from_secs(20)),
            // Connection pool defaults - optimized for segment downloads
            pool_max_idle_per_host: 10,
            pool_idle_timeout: Duration::from_secs(30),
        }
    }
}

// --- Shared Segment-Engine Configuration (HLS & DASH) ---

/// Identity policy selection for segment/key dedup across manifest refreshes.
#[derive(Debug, Clone, Default)]
pub enum IdentityPolicyConfig {
    /// The full resolved URL is the identity (safe default: never
    /// under-deduplicates). Rotated auth params fork identity under this
    /// policy.
    #[default]
    FullUrl,
    /// Identity strips the listed query keys (rotating tokens, signatures,
    /// expiries) and sorts the rest. Only enable for sources whose token
    /// scheme is known.
    StripQueryKeys(Vec<String>),
}

/// Concurrency and downstream buffering settings shared by HLS and DASH.
#[derive(Debug, Clone)]
pub struct SegmentSchedulerConfig {
    /// Max concurrent segment downloads (default: 5)
    pub download_concurrency: usize,
    /// Channel buffer multiplier for processed segments (default: 4)
    /// Actual buffer size = download_concurrency * buffer_multiplier
    pub processed_segment_buffer_multiplier: usize,
}

impl Default for SegmentSchedulerConfig {
    fn default() -> Self {
        Self {
            download_concurrency: 5,
            processed_segment_buffer_multiplier: 4,
        }
    }
}

/// Per-segment download, retry, and progress throttling settings shared by HLS
/// and DASH.
#[derive(Debug, Clone)]
pub struct SegmentFetcherConfig {
    pub segment_download_timeout: Duration,
    /// How many times a failed segment is rescheduled before it is skipped
    /// as a gap. Each reschedule re-reads the latest manifest URL. Within one
    /// attempt, network errors and 5xx responses are also retried up to twice
    /// quickly, since the attempt holds a download slot. Rate limiting (429,
    /// or 503 with `Retry-After`) is not counted: the segment waits for the
    /// server instead, until five minutes after it was first held back.
    pub max_segment_retries: u32,
    /// Base delay of the exponential backoff between segment reschedules.
    pub segment_retry_delay_base: Duration,
    /// Cap on the segment reschedule backoff.
    pub max_segment_retry_delay: Duration,
    /// Time budget for retrying one segment, counted from its first attempt.
    ///
    /// A segment that keeps timing out is retried by the store, and every
    /// attempt can pay the download timeout several times over; with the
    /// retry count alone, a segment that never answers holds the recording
    /// for minutes. The budget is checked when an attempt fails: a failure
    /// past it gives the segment up, and a running attempt is never cut
    /// short. Waiting out rate limiting restarts it. `None` or a zero duration
    /// removes the cap (the retry count still applies).
    pub segment_retry_deadline: Option<Duration>,
    /// Minimum bytes accumulated before a `DownloadEvent::Progress` is emitted.
    /// Set to `0` to emit once per network chunk.
    pub progress_emit_min_bytes: u64,
    /// Maximum interval between `DownloadEvent::Progress` emissions while bytes
    /// are arriving. Set to `Duration::ZERO` to emit once per network chunk.
    pub progress_emit_min_interval: Duration,
}

impl Default for SegmentFetcherConfig {
    fn default() -> Self {
        Self {
            segment_download_timeout: Duration::from_secs(10),
            max_segment_retries: 3,
            segment_retry_delay_base: Duration::from_millis(500),
            max_segment_retry_delay: Duration::from_secs(10),
            segment_retry_deadline: Some(Duration::from_secs(45)),
            progress_emit_min_bytes: 256 * 1024,
            progress_emit_min_interval: Duration::from_millis(100),
        }
    }
}

/// Reorder, gap-skip, stall, and metrics settings shared by HLS and DASH.
///
/// An optional duration set to `None` or to zero turns off what it controls.
#[derive(Debug, Clone)]
pub struct SegmentOutputConfig {
    /// How often a waiting stream re-checks its gap and timeout rules, so
    /// they fire even when no new segment arrives (or input is paused by
    /// backpressure).
    pub gap_evaluation_interval: Duration,
    /// Maximum number of distinct fMP4 init segments whose bytes are kept.
    ///
    /// A stream that switches back to an earlier init segment gets it emitted
    /// again from these. Media whose init segment was evicted is skipped as a
    /// gap. `0` disables the limit.
    pub max_retained_init_payloads: usize,
    /// How long a live stream may deliver no segment before the session
    /// fails. `None` or zero disables the check.
    pub live_max_overall_stall_duration: Option<Duration>,
    /// Gap skip strategy for live streams.
    pub live_gap_strategy: GapSkipStrategy,
    /// Gap skip strategy for VOD streams (default: wait indefinitely).
    pub vod_gap_strategy: GapSkipStrategy,
    /// How long a VOD stream waits for a missing segment, once a later one
    /// has arrived, before skipping it. `None` or zero waits indefinitely.
    pub vod_segment_timeout: Option<Duration>,
    /// Limits on the media held for reordering.
    pub buffer_limits: BufferLimits,
    /// Collect [`MetricsSnapshot`](crate::MetricsSnapshot) counters.
    pub metrics_enabled: bool,
}

impl Default for SegmentOutputConfig {
    fn default() -> Self {
        Self {
            gap_evaluation_interval: Duration::from_millis(200),
            max_retained_init_payloads: 8,
            live_max_overall_stall_duration: Some(Duration::from_secs(60)),
            live_gap_strategy: GapSkipStrategy::default(),
            vod_gap_strategy: GapSkipStrategy::WaitIndefinitely,
            vod_segment_timeout: None,
            buffer_limits: BufferLimits::default(),
            metrics_enabled: true,
        }
    }
}

/// Memory bounds and segment identity shared by HLS and DASH.
#[derive(Debug, Clone)]
pub struct SegmentEngineConfig {
    /// Shared download budget (0 = unlimited). A larger segment reserves
    /// the entire budget until handed off, subject to `max_segment_size_bytes`.
    pub max_inflight_download_bytes: u64,
    /// Shared decryption budget (0 = unlimited). A larger encrypted
    /// segment is decrypted alone after smaller reservations drain.
    pub max_processing_bytes: u64,
    /// Downloaded segment bytes that may wait to be handed to the output
    /// stream. Must be positive.
    pub max_pending_payload_bytes: u64,
    /// Number of downloaded or skipped segments that may wait to be handed to
    /// the output stream. It bounds what the byte limit cannot, such as
    /// skipped segments that carry no bytes. Must be positive.
    pub max_pending_items: usize,
    /// Segment size assumed before any segment has completed; afterwards a
    /// running average of completed sizes is used.
    pub initial_segment_size_estimate: u64,
    /// Hard limit per segment body, including encryption padding (128 MiB
    /// by default). Zero disables this limit even for a single segment
    /// larger than the shared budgets. Larger bodies fail without retry.
    pub max_segment_size_bytes: u64,
    /// Number of tracked segments above which the oldest ones that left the
    /// playlist before being downloaded are skipped. Segments still listed
    /// in the playlist, downloads in progress and init segments are never
    /// dropped, so the count can stay above this.
    pub max_state_entries: usize,
    /// Finished init segments remembered after they leave the playlist,
    /// newest first, so one that is listed again is not downloaded again.
    pub max_retained_init_records: usize,
    /// How segments and keys are identified across playlist refreshes.
    pub identity_policy: IdentityPolicyConfig,
}

impl Default for SegmentEngineConfig {
    fn default() -> Self {
        Self {
            max_inflight_download_bytes: 64 * 1024 * 1024,
            max_processing_bytes: 32 * 1024 * 1024,
            max_pending_payload_bytes: 32 * 1024 * 1024,
            max_pending_items: 1024,
            initial_segment_size_estimate: 2 * 1024 * 1024,
            max_segment_size_bytes: 128 * 1024 * 1024,
            max_state_entries: 2048,
            max_retained_init_records: 8,
            identity_policy: IdentityPolicyConfig::default(),
        }
    }
}

/// Validates the segment-engine settings shared by HLS and DASH.
pub(crate) fn validate_segment_settings(
    protocol: &'static str,
    scheduler: &SegmentSchedulerConfig,
    fetcher: &SegmentFetcherConfig,
    output: &SegmentOutputConfig,
    engine: &SegmentEngineConfig,
) -> Result<(), DownloadError> {
    let invalid = |reason: &str| {
        Err(DownloadError::Configuration {
            reason: format!("{protocol}: {reason}"),
        })
    };
    if scheduler.download_concurrency == 0 {
        return invalid("scheduler.download_concurrency must be at least 1");
    }
    if scheduler.processed_segment_buffer_multiplier == 0 {
        return invalid("scheduler.processed_segment_buffer_multiplier must be at least 1");
    }
    if fetcher.segment_download_timeout.is_zero() {
        return invalid("fetcher.segment_download_timeout must be positive");
    }
    if output.gap_evaluation_interval.is_zero() {
        return invalid("output.gap_evaluation_interval must be positive");
    }
    // Zero would stop the reactor from ever forwarding work rather than mean
    // "unlimited".
    if engine.max_pending_items == 0 {
        return invalid("engine.max_pending_items must be positive");
    }
    if engine.max_pending_payload_bytes == 0 {
        return invalid("engine.max_pending_payload_bytes must be positive");
    }
    Ok(())
}
