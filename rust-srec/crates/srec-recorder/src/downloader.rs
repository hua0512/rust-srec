//! Download Manager module for stream recording.
//!
//! The Download Manager is responsible for:
//! - Managing concurrent downloads with configurable limits
//! - Abstracting download engines (ffmpeg, streamlink, mesio)
//! - Handling segment completion events
//! - Implementing retry logic with circuit breaker pattern
//! - Supporting priority-based download scheduling
//! - Stream selection based on quality, format, and CDN preferences

mod bigo_native;
pub(crate) mod bilibili_drm;
mod cdn_fault;
mod cdn_health;
pub use srec_engines as engine;

mod manager;
pub mod output_root_gate;
pub mod queue;
mod resilience;
mod stream_selector;

pub use engine::{
    DownloadConfig, DownloadEngine, DownloadFailureKind, DownloadHandle, DownloadInfo,
    DownloadProtocol, DownloadSource, IoErrorKindSer, SegmentEvent, SegmentInfo,
};

pub use output_root_gate::{
    DEFAULT_GATE_COOLDOWN_SECS, GateBlocked, LAST_ERROR_GATE_PREFIX, OutputRootGate, RecoveryHook,
    RootHealth, RootHealthState,
};

pub use cdn_fault::download_failure_points_at_cdn;
pub(crate) use cdn_fault::{OtherCause, cdns_without_url, shows_connection_trouble};
pub use cdn_health::{CdnHealthRegistry, CdnPenalties};
pub use manager::{
    DownloadCoordinationReceiver, PreflightFailure, RecorderDownloadFeedback,
    RecorderFeedbackPermit, download_coordination_channel,
};
pub use manager::{
    DownloadManager, DownloadManagerConfig, DownloadManagerEvent, DownloadProgressEvent,
    DownloadRejectedKind, DownloadShutdownReport, DownloadStopCause, DownloadTerminalEvent,
    EngineEndSignal, EngineHandle, PreflightRequest,
};
pub use queue::{
    AcquireError, AcquireRequest, ActiveSlot, DownloadQueue, PendingEntry, Priority, SlotGuard,
};
pub use resilience::{CircuitBreaker, EngineKey};
pub(crate) use stream_selector::is_same_quality;
pub use stream_selector::{
    AlternateCdnAvailability, MAX_ATTEMPT_SOURCES, StreamSelectionConfig, StreamSelector,
    VariantGroupKey, canonical_cdn_key, canonical_cdn_key_from_url, classify_alternate_cdns,
};
