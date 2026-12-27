//! Download engine abstraction.
//!
//! This module defines the `DownloadEngine` trait and related types
//! for abstracting different download backends (ffmpeg, streamlink, mesio).
//!
//! # Mesio Engine
//!
//! The `MesioEngine` uses the `mesio` crate's session API for protocol
//! detection and stream downloading. It supports HLS, MPEG-DASH and FLV formats with:
//!
//! - Protocol detection from the URL via `MesioDownloader::detect_protocol()`
//! - Stream consumption through async `Stream<Item=Result<HlsData/FlvData>>`
//! - File writing via `HlsWriter` and `FlvWriter` (wrapping `WriterTask`)
//! - Optional pipeline processing through `HlsPipeline` and `FlvPipeline`
//! - Callback-based segment event notifications
//!
//! # Events
//!
//! All engines emit `SegmentEvent` messages through the `DownloadHandle`'s
//! event channel to report progress, segment completion, and errors.

mod chunked;
pub mod direct_probe;
mod ffmpeg;
mod mesio;
mod streamlink;
mod traits;
pub mod utils;

pub use ffmpeg::FfmpegEngine;
pub use mesio::{
    MesioEngine, NativeFlvOpener, NativeFlvStream, NativeStreamError, speed_up_cdn_comparisons,
};
pub use streamlink::StreamlinkEngine;
pub use traits::{
    ComparisonSource, ComparisonSources, DownloadConfig, DownloadEngine, DownloadFailureKind,
    DownloadHandle, DownloadInfo, DownloadProgress, DownloadProtocol, DownloadSource,
    DownloadStatus, DrmKeyError, DrmKeyProvider, DrmKeyRequest, DrmManifestKey, EngineEndSignal,
    EngineStartError, EngineType, IoErrorKindSer, RefreshedUrl, SegmentEvent, SegmentInfo,
    StreamUrlRefresher, UrlRefresh, UrlRefreshError,
};
