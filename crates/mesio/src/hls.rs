//! HLS settings, used as [`MesioConfig::hls`](crate::MesioConfig::hls).
//!
//! The engine is described in `docs/HLS_ENGINE_ARCHITECTURE.md`.

pub(crate) mod config;
pub(crate) mod engine;
mod events;
mod hls_downloader;
mod playlist;
mod soop_processor;
mod source_refresh;
mod twitcasting_processor;
mod twitch_processor;
pub(crate) mod web_protection;

pub use config::{HlsConfig, HlsDecryptionConfig, HlsPlaylistConfig, HlsVariantSelectionPolicy};
pub(crate) use events::HlsStreamEvent;
pub(crate) use hls_downloader::HlsDownloader;
pub use source_refresh::{HlsSourceRefresh, RefreshedSource, SourceRefresher};
