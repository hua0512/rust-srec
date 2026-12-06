//! FLV settings, used as [`MesioConfig::flv`](crate::MesioConfig::flv).

pub(crate) mod error;
mod flv_config;
pub(crate) mod flv_downloader;

pub use flv_config::FlvConfig;
pub(crate) use flv_downloader::FlvDownloader;
