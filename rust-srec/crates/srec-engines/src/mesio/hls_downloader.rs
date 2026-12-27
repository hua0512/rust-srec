//! HLS download orchestrator.
//!
//! Starts mesio HLS sessions and delegates recording to
//! [`super::segmented::SegmentedRecorder`].

use std::sync::Arc;

use mesio::{DownloadRequest, HlsRequestOptions, MesioConfig, MesioDownloader, ProtocolSelection};

use super::classify_download_error;
use super::config::{build_hls_config, build_source_refresh};
use super::helpers::{DownloadStats, MesioFailure};
use super::segmented::{SegmentedProtocol, SegmentedRecorder, SessionLifecycle};
use crate::traits::{DownloadHandle, EngineStartError};
use srec_core::domain::engine_config::MesioEngineConfig;

/// HLS download orchestrator.
///
/// Starts an HLS session with the engine's HLS settings and records it through
/// [`SegmentedRecorder`], with or without pipeline processing.
pub(super) struct HlsDownloader {
    /// The download attempt: shared configuration, event sender, cancellation
    /// token and manual-split control.
    handle: Arc<DownloadHandle>,
    /// Engine-specific configuration.
    engine_config: MesioEngineConfig,
}

impl HlsDownloader {
    /// Create a new HLS downloader.
    pub(super) fn new(handle: Arc<DownloadHandle>, engine_config: MesioEngineConfig) -> Self {
        Self {
            handle,
            engine_config,
        }
    }

    /// Create a `MesioDownloader` with the configured HLS settings.
    fn create_downloader(&self) -> std::result::Result<MesioDownloader, MesioFailure> {
        let config = self.handle.config_snapshot();
        let hls_config = build_hls_config(&config, &self.engine_config).map_err(|e| {
            MesioFailure::pre_start(EngineStartError::new(
                classify_download_error(&e),
                format!("Invalid HLS configuration: {e}"),
            ))
        })?;

        Ok(MesioDownloader::new(MesioConfig {
            hls: hls_config,
            ..MesioConfig::default()
        }))
    }

    /// Run the HLS download, consuming the stream and writing to files.
    ///
    /// Returns download statistics on success.
    pub(super) async fn run(self) -> std::result::Result<DownloadStats, MesioFailure> {
        let token = self.handle.cancellation_token.child_token();

        let downloader = self.create_downloader()?;

        let config = self.handle.config_snapshot();

        let request = DownloadRequest::from_url(&config.url)
            .map_err(|e| {
                let kind = classify_download_error(&e);
                MesioFailure::pre_start(EngineStartError::new(
                    kind,
                    format!("Invalid HLS download URL: {}", e),
                ))
            })?
            .with_protocol(ProtocolSelection::Hls(HlsRequestOptions {
                source_refresh: config.url_refresh.as_ref().map(build_source_refresh),
                ..Default::default()
            }))
            .with_cancel(token.clone());
        let request = super::helpers::attach_fallback_sources(request, &config);

        let session = downloader.start_hls(request).await.map_err(|e| {
            let kind = classify_download_error(&e);
            MesioFailure::pre_start(EngineStartError::new(
                kind,
                format!("Failed to start HLS download: {}", e),
            ))
        })?;

        SegmentedRecorder::new(self.handle, self.engine_config)
            .record(
                SegmentedProtocol::Hls,
                token,
                session.items,
                Some(session.events),
                SessionLifecycle::from(session.handle),
            )
            .await
    }
}
