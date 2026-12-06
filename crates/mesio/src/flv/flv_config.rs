//! # FLV Protocol Configuration
//!
//! This module defines the configuration options specific to FLV downloads.

use std::time::Duration;

use crate::{DownloadError, DownloaderConfig};

/// Configuration for FLV downloads
#[derive(Debug, Clone)]
pub struct FlvProtocolConfig {
    /// Base downloader configuration
    pub base: DownloaderConfig,
    /// Buffer size for download chunks (in bytes)
    pub buffer_size: usize,
    /// Maximum time without a media tag before the stream fails.
    ///
    /// The HTTP read timeout only sees bytes; a source that trickles bytes
    /// without producing audio/video tags keeps it from ever firing. This
    /// watchdog watches decoded tags instead. `None` or a zero duration
    /// disables it.
    pub media_stall_timeout: Option<Duration>,
    /// Minimum bytes accumulated before a `DownloadEvent::Progress` is emitted.
    /// Set to `0` to emit once per network chunk.
    pub progress_emit_min_bytes: u64,
    /// Maximum interval between `DownloadEvent::Progress` emissions while bytes
    /// are arriving. Set to `Duration::ZERO` to emit once per network chunk.
    pub progress_emit_min_interval: Duration,
}

const DEFAULT_BUFFER_SIZE: usize = 64 * 1024; // 64KB default buffer size
const DEFAULT_MEDIA_STALL_TIMEOUT: Duration = Duration::from_secs(90);
const DEFAULT_PROGRESS_EMIT_MIN_BYTES: u64 = 256 * 1024;
const DEFAULT_PROGRESS_EMIT_MIN_INTERVAL: Duration = Duration::from_millis(100);

impl Default for FlvProtocolConfig {
    fn default() -> Self {
        Self {
            base: DownloaderConfig::default(),
            buffer_size: DEFAULT_BUFFER_SIZE,
            media_stall_timeout: Some(DEFAULT_MEDIA_STALL_TIMEOUT),
            progress_emit_min_bytes: DEFAULT_PROGRESS_EMIT_MIN_BYTES,
            progress_emit_min_interval: DEFAULT_PROGRESS_EMIT_MIN_INTERVAL,
        }
    }
}

impl From<DownloaderConfig> for FlvProtocolConfig {
    fn from(base: DownloaderConfig) -> Self {
        Self {
            base,
            ..Self::default()
        }
    }
}

impl FlvProtocolConfig {
    /// Rejects settings the FLV downloader cannot run with.
    pub fn validate(&self) -> Result<(), DownloadError> {
        if self.buffer_size == 0 {
            return Err(DownloadError::Configuration {
                reason: "FLV: buffer_size must be positive".to_owned(),
            });
        }
        Ok(())
    }
}
