//! # Mesio
//!
//! A library for downloading live and on-demand media streams over HLS,
//! MPEG-DASH and FLV, producing items for the `flv-fix`/`hls-fix` processing
//! pipelines.
//!
//! ## Features
//!
//! - Multiple protocol support (HLS, MPEG-DASH, FLV)
//! - Efficient download management with caching
//! - Source selection with fallback capabilities
//! - Protocol-neutral session and event API
//! - Protocol auto-detection from URLs

/// Version of the linked Mesio crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) mod bytes_stream;
pub mod cache;
pub(crate) mod cancel_stream;
pub(crate) mod codecs;
pub mod config;
pub mod dash;
pub(crate) mod downloader;
pub mod error;
pub mod flv;
pub mod hls;
pub(crate) mod http_util;
pub(crate) mod rate_limit;
pub mod redact;
pub(crate) mod segment_engine;
pub mod session;
pub mod source;
pub(crate) mod watchdog;

/// A boxed async media stream.
pub type BoxMediaStream<D, E> = std::pin::Pin<Box<dyn futures::Stream<Item = Result<D, E>> + Send>>;

pub use cache::{CacheConfig, CacheManager};
pub use config::{
    BufferLimits, DEFAULT_USER_AGENT, DownloaderConfig, GapSkipStrategy, HttpVersionPreference,
    IdentityPolicyConfig, SegmentEngineConfig, SegmentFetcherConfig, SegmentOutputConfig,
    SegmentSchedulerConfig,
};
pub use dash::{DashConfig, DashDownloader, MediaTrack};
pub use error::DownloadError;
pub use flv::{FlvDownloader, FlvProtocolConfig};
pub use hls::{GapSkipReason, HlsConfig, HlsDownloader, MetricsSnapshot};
pub use proxy_target::{ProxyEndpoint, ProxyTarget};
pub use session::{
    ByteRangeKey, DashRequestOptions, DownloadEvent, DownloadEventStream, DownloadHandle,
    DownloadRequest, DownloadSession, DownloadTerminal, DownloaderSession, HlsRequestOptions,
    MesioConfig, MesioDownloader, Protocol, ProtocolSelection, ResourceId, SegmentKey, SegmentKind,
};
pub use source::ContentSource;
