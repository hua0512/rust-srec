use std::time::Duration;

use crate::config::validate_segment_settings;
use crate::drm::DrmConfig;
use crate::{DownloadError, DownloaderConfig};

use crate::config::{
    SegmentEngineConfig, SegmentFetcherConfig, SegmentOutputConfig, SegmentSchedulerConfig,
};

// --- Top-Level Configuration ---
#[derive(Debug, Clone, Default)]
pub struct HlsConfig {
    /// Base downloader configuration
    pub base: DownloaderConfig,
    pub playlist: HlsPlaylistConfig,
    pub scheduler: SegmentSchedulerConfig,
    pub fetcher: SegmentFetcherConfig,
    pub decryption: HlsDecryptionConfig,
    /// Optional CENC/DRM decryption configuration for fMP4 `SAMPLE-AES` /
    /// `SAMPLE-AES-CTR` / `SAMPLE-AES-CENC` streams. When disabled (the
    /// default), sample-level DRM streams are refused.
    pub drm: DrmConfig,
    pub output: SegmentOutputConfig,
    /// Scheduler-reactor budgets. Segment retry settings live in `fetcher`.
    pub engine: SegmentEngineConfig,
}

impl HlsConfig {
    /// Rejects settings the HLS engine cannot run with.
    pub fn validate(&self) -> Result<(), DownloadError> {
        validate_segment_settings(
            "HLS",
            &self.scheduler,
            &self.fetcher,
            &self.output,
            &self.engine,
        )?;
        let invalid = |reason: &str| {
            Err(DownloadError::Configuration {
                reason: format!("HLS: {reason}"),
            })
        };
        if self.playlist.initial_playlist_fetch_timeout.is_zero() {
            return invalid("playlist.initial_playlist_fetch_timeout must be positive");
        }
        if self.decryption.key_download_timeout.is_zero() {
            return invalid("decryption.key_download_timeout must be positive");
        }
        Ok(())
    }
}

// --- Playlist Configuration ---
#[derive(Debug, Clone)]
pub struct HlsPlaylistConfig {
    pub initial_playlist_fetch_timeout: Duration,
    /// Minimum interval for refreshing live playlists.
    pub live_refresh_interval: Duration,
    /// Consecutive failed refreshes of a live playlist before the stream
    /// fails. Rate limiting (429, or 503 with `Retry-After`) is not
    /// counted; the stream fails once it has lasted five minutes.
    pub live_max_refresh_retries: u32,
    /// Delay after a failed refresh, multiplied by the consecutive failure
    /// count. A rate-limited refresh waits for the server instead.
    pub live_refresh_retry_delay: Duration,
    pub variant_selection_policy: HlsVariantSelectionPolicy,
    /// Enable adaptive refresh interval based on actual segment arrival rate
    pub adaptive_refresh_enabled: bool,
    /// Minimum adaptive refresh interval (won't go below this)
    pub adaptive_refresh_min_interval: Duration,
    /// Maximum adaptive refresh interval (won't go above this)
    pub adaptive_refresh_max_interval: Duration,
    /// How long before a source URL expires a request with a
    /// [`crate::hls::HlsSourceRefresh`] replaces it. At most half of the URL's
    /// remaining lifetime is used.
    pub source_refresh_lead: Duration,
    /// Delay after a failed source refresh, multiplied by the consecutive
    /// failure count, and the least time between two successful ones.
    pub source_refresh_retry_interval: Duration,
}

impl Default for HlsPlaylistConfig {
    fn default() -> Self {
        Self {
            initial_playlist_fetch_timeout: Duration::from_secs(15),
            live_refresh_interval: Duration::from_secs(1),
            live_max_refresh_retries: 5,
            live_refresh_retry_delay: Duration::from_secs(1),
            variant_selection_policy: Default::default(),
            adaptive_refresh_enabled: true,
            adaptive_refresh_min_interval: Duration::from_millis(500),
            adaptive_refresh_max_interval: Duration::from_secs(3),
            source_refresh_lead: Duration::from_secs(10 * 60),
            source_refresh_retry_interval: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub enum HlsVariantSelectionPolicy {
    #[default]
    HighestBitrate, // Select the variant with the highest bandwidth
    LowestBitrate,
    ClosestToBitrate(u64), // Select variant closest to the specified bitrate
    AudioOnly,             // If an audio-only variant exists
    VideoOnly,             // If a video-only variant exists (less common for HLS main content)
    MatchingResolution {
        width: u32,
        height: u32,
    },
}

// --- Decryption Configuration ---
#[derive(Debug, Clone)]
pub struct HlsDecryptionConfig {
    /// Timeout for a single AES-128 key fetch.
    pub key_download_timeout: Duration,
    /// Retries of a failed key fetch (network errors, timeouts, 5xx). Rate
    /// limiting is waited out by the segment instead, like its own download.
    pub max_key_retries: u32,
    /// Base delay of the exponential backoff between key fetch retries.
    pub key_retry_delay_base: Duration,
    /// Cap on the key fetch retry backoff.
    pub max_key_retry_delay: Duration,
    /// TTL for keys in the in-memory cache.
    pub key_cache_ttl: Duration,
    /// Maximum entries retained in the in-memory key cache.
    pub key_cache_max_entries: u64,
    /// Whether to offload decryption to Tokio's blocking thread pool.
    pub offload_decryption_to_cpu_pool: bool,
}

impl Default for HlsDecryptionConfig {
    fn default() -> Self {
        Self {
            key_download_timeout: Duration::from_secs(5),
            max_key_retries: 3,
            key_retry_delay_base: Duration::from_millis(200),
            max_key_retry_delay: Duration::from_secs(5),
            key_cache_ttl: Duration::from_secs(60 * 60),
            key_cache_max_entries: 64,
            offload_decryption_to_cpu_pool: true,
        }
    }
}
