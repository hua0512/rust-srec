// HLS downloader: reactor-based engine (see docs/HLS_ENGINE_ARCHITECTURE.md).

pub mod config;
#[doc(hidden)]
pub mod engine;
mod events;
mod hls_downloader;
mod playlist;
mod soop_processor;
mod twitch_processor;
pub(crate) mod web_protection;

// Re-exports for easier access
pub use crate::segment_engine::metrics::MetricsSnapshot;
pub use config::{
    BufferLimits, GapSkipStrategy, HlsConfig, IdentityPolicyConfig, SegmentEngineConfig,
    SegmentFetcherConfig, SegmentOutputConfig, SegmentSchedulerConfig,
};
pub use events::GapSkipReason;
#[doc(hidden)]
pub use events::HlsStreamEvent;
pub use hls_downloader::HlsDownloader;
