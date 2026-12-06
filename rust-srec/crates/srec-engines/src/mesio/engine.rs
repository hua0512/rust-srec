//! Mesio native download engine implementation.
//!
//! This engine uses the `mesio` crate's session API for protocol detection and
//! stream downloading.
//!
//! The engine acts as a thin coordinator that:
//! 1. Takes the protocol from the download configuration, or detects it from
//!    the URL when the platform did not label the stream
//! 2. Delegates to `HlsDownloader`, `DashDownloader` or `FlvDownloader` for
//!    actual download logic, and to a pluggable [`NativeFlvOpener`] for
//!    non-HTTP native FLV rooms
//!
//! Progress tracking is handled by the writers internally via `WriterTask` and
//! `WriterState`, eliminating the need for duplicate tracking in the engine.

use async_trait::async_trait;
use futures::TryStreamExt;
use mesio::{DownloadError, MesioDownloader, Protocol};
use std::sync::Arc;
use tracing::{debug, error, info};

use super::dash_downloader::DashDownloader;
use super::flv_downloader::FlvDownloader;
use super::helpers::MesioFailure;
use super::hls_downloader::HlsDownloader;
use super::native_flv::{NativeFlvOpener, NativeStreamError};
use crate::traits::{
    DownloadConfig, DownloadEngine, DownloadFailureKind, DownloadHandle, DownloadProtocol,
    EngineStartError, EngineType,
};
use crate::utils::sanitize_engine_message;
use srec_core::domain::engine_config::MesioEngineConfig;

fn map_native_stream_error(stream: &str, error: NativeStreamError) -> DownloadError {
    match error {
        NativeStreamError::Unsupported(what) => {
            DownloadError::source_exhausted(format!("unsupported {stream}: {what}"))
        }
        NativeStreamError::Timeout(what) => DownloadError::Timeout {
            reason: format!("{stream}: timed out waiting for {what}"),
        },
        NativeStreamError::Network(reason) => DownloadError::StreamNetwork {
            reason: format!("{stream}: {reason}"),
        },
    }
}

/// Native Mesio download engine.
///
/// This engine uses the `mesio` crate's session API for protocol detection and
/// delegates to specialized downloaders for HLS, DASH and FLV formats.
///
/// The engine is a thin coordinator that:
/// - Resolves the protocol type (see `resolve_protocol`)
/// - Creates appropriate downloader (HlsDownloader, DashDownloader or FlvDownloader)
/// - Delegates download execution and propagates results
pub struct MesioEngine {
    /// Engine configuration.
    config: MesioEngineConfig,
    /// Optional pluggable opener for non-HTTP native FLV protocols.
    native_flv_opener: Option<Arc<dyn NativeFlvOpener>>,
}

impl MesioEngine {
    /// Create a new Mesio engine with default configurations.
    pub fn new() -> Self {
        Self::with_config(MesioEngineConfig::default())
    }

    /// Create with a custom configuration.
    pub fn with_config(config: MesioEngineConfig) -> Self {
        Self {
            config,
            native_flv_opener: None,
        }
    }

    /// Attach a pluggable opener for non-HTTP native FLV streams.
    pub fn with_native_flv_opener(mut self, opener: Arc<dyn NativeFlvOpener>) -> Self {
        self.native_flv_opener = Some(opener);
        self
    }

    /// The protocol to record `config` with.
    ///
    /// A DASH label always wins: an MPD URL need not end in `.mpd` (e.g.
    /// `/manifest?id=…`), and URL detection would otherwise take it for HLS.
    /// For other streams the URL decides, as it always has, and an HLS or FLV
    /// label is used only when the URL is not recognised.
    fn resolve_protocol(
        config: &DownloadConfig,
    ) -> std::result::Result<Protocol, EngineStartError> {
        let labelled = match config.protocol {
            DownloadProtocol::Hls => Some(Protocol::Hls),
            DownloadProtocol::Flv => Some(Protocol::Flv),
            DownloadProtocol::Dash => Some(Protocol::Dash),
            DownloadProtocol::Unknown => None,
        };
        if config.force_protocol
            && let Some(labelled) = labelled
        {
            return Ok(labelled);
        }
        let detected = MesioDownloader::detect_protocol(&config.url);
        if let (Some(labelled), Ok(detected)) = (labelled, &detected)
            && labelled != *detected
        {
            debug!(
                streamer_id = %config.streamer_id,
                labelled = ?labelled,
                detected = ?detected,
                "Stream protocol label differs from the URL"
            );
        }
        match (labelled, detected) {
            (Some(Protocol::Dash), _) => Ok(Protocol::Dash),
            (_, Ok(detected)) => Ok(detected),
            (Some(labelled), Err(_)) => Ok(labelled),
            (None, Err(e)) => Err(EngineStartError::new(
                DownloadFailureKind::Configuration,
                sanitize_engine_message(
                    &format!("Protocol detection failed: {}", e),
                    config.managed_credentials,
                ),
            )),
        }
    }
}

impl Default for MesioEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl DownloadEngine for MesioEngine {
    fn engine_type(&self) -> EngineType {
        EngineType::Mesio
    }

    async fn run(&self, handle: Arc<DownloadHandle>) -> std::result::Result<(), EngineStartError> {
        let config_snapshot = handle.config_snapshot();
        let streamer_id = config_snapshot.streamer_id.clone();

        info!("Starting mesio download for streamer {}", streamer_id);

        let download_result = if let Some(opener) = self
            .native_flv_opener
            .as_ref()
            .filter(|opener| opener.can_open(&config_snapshot.url))
        {
            let token = handle.cancellation_token.child_token();
            let stream = opener.stream_name();
            match opener.open(&config_snapshot.url, &config_snapshot.proxy) {
                Ok(flv) => {
                    let flv = flv.map_err(move |error| map_native_stream_error(stream, error));
                    // `FlvDownloader::download` always emits a terminal SegmentEvent
                    // (DownloadCompleted or DownloadFailed) before returning.
                    let _ = FlvDownloader::new(handle, self.config.clone())
                        .download(token, Box::pin(flv), None)
                        .await;
                    Ok(())
                }
                Err(error) => Err(error),
            }
        } else {
            let protocol_type = Self::resolve_protocol(&config_snapshot)?;

            debug!(
                "Using protocol {:?} for URL: {}",
                protocol_type,
                if config_snapshot.managed_credentials {
                    "[managed URL redacted]"
                } else {
                    &config_snapshot.url
                }
            );

            // Delegate to appropriate downloader based on protocol type
            let outcome = match protocol_type {
                Protocol::Hls => HlsDownloader::new(handle, self.config.clone()).run().await,
                Protocol::Dash => DashDownloader::new(handle, self.config.clone()).run().await,
                Protocol::Flv => FlvDownloader::new(handle, self.config.clone()).run().await,
            };
            match outcome {
                Ok(_)
                | Err(MesioFailure {
                    terminal_emitted: true,
                    ..
                }) => Ok(()),
                Err(MesioFailure {
                    error,
                    terminal_emitted: false,
                }) => Err(error),
            }
        };

        let download_result = download_result.map_err(|mut error| {
            error.message =
                sanitize_engine_message(&error.message, config_snapshot.managed_credentials);
            error
        });

        if let Err(e) = &download_result {
            if e.kind == DownloadFailureKind::Cancelled {
                debug!(streamer_id = %streamer_id, error = %e, "Mesio download cancelled before start");
            } else {
                error!("Mesio download failed to start for {}: {}", streamer_id, e);
            }
        }

        download_result
    }

    fn is_available(&self) -> bool {
        true
    }

    fn version(&self) -> Option<String> {
        Some(mesio::VERSION.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download_config(url: &str, protocol: DownloadProtocol) -> DownloadConfig {
        DownloadConfig::new(url, "/tmp", "streamer", "streamer", "session").with_protocol(protocol)
    }

    #[test]
    fn a_dash_label_wins_over_url_detection() {
        let resolve =
            |url, protocol| MesioEngine::resolve_protocol(&download_config(url, protocol)).unwrap();
        assert_eq!(
            resolve(
                "https://cdn.example/live/manifest?id=1",
                DownloadProtocol::Dash
            ),
            Protocol::Dash
        );
        assert_eq!(
            resolve("https://cdn.example/live/stream", DownloadProtocol::Dash),
            Protocol::Dash
        );
    }

    #[test]
    fn hls_and_flv_labels_only_apply_when_the_url_is_not_recognised() {
        let resolve =
            |url, protocol| MesioEngine::resolve_protocol(&download_config(url, protocol)).unwrap();
        // The URL wins, as before labels were consulted.
        assert_eq!(
            resolve("https://cdn.example/live/stream.flv", DownloadProtocol::Hls),
            Protocol::Flv
        );
        assert_eq!(
            resolve(
                "https://cdn.example/live/stream.m3u8",
                DownloadProtocol::Flv
            ),
            Protocol::Hls
        );
        // Unrecognised URL: the label decides instead of failing.
        assert_eq!(
            resolve("https://cdn.example/live/stream", DownloadProtocol::Hls),
            Protocol::Hls
        );
        assert_eq!(
            resolve("https://cdn.example/live/stream", DownloadProtocol::Flv),
            Protocol::Flv
        );

        let forced_flv =
            download_config("https://cdn.example/playlist/live", DownloadProtocol::Flv)
                .with_force_protocol(true);
        assert_eq!(
            MesioEngine::resolve_protocol(&forced_flv).unwrap(),
            Protocol::Flv
        );
    }

    /// With no label, a URL mesio cannot recognise is a configuration error,
    /// which fails the attempt once instead of retrying it as a network
    /// failure against the circuit breaker.
    #[test]
    fn an_unlabelled_protocol_is_detected_from_the_url() {
        let resolve =
            |url| MesioEngine::resolve_protocol(&download_config(url, DownloadProtocol::Unknown));
        assert_eq!(
            resolve("https://cdn.example/live.mpd").unwrap(),
            Protocol::Dash
        );
        assert_eq!(
            resolve("https://cdn.example/live.m3u8").unwrap(),
            Protocol::Hls
        );
        let error = resolve("https://cdn.example/clip.mp4").unwrap_err();
        assert_eq!(error.kind, DownloadFailureKind::Configuration);
    }

    #[tokio::test]
    async fn run_returns_ok_when_mid_stream_failure_already_emitted_terminal_event() {
        struct FailingNativeFlv;
        impl NativeFlvOpener for FailingNativeFlv {
            fn stream_name(&self) -> &'static str {
                "test native flv"
            }
            fn can_open(&self, url: &str) -> bool {
                url.starts_with("native://")
            }
            fn open(
                &self,
                _url: &str,
                _proxy: &srec_core::domain::proxy::ProxyTarget,
            ) -> std::result::Result<super::super::NativeFlvStream, EngineStartError> {
                Ok(Box::pin(futures::stream::iter([Err(
                    NativeStreamError::Timeout("first frame".to_string()),
                )])))
            }
        }

        let temp = tempfile::tempdir().expect("tempdir");
        let config = DownloadConfig::new(
            "native://room/1",
            temp.path(),
            "streamer",
            "streamer",
            "session",
        )
        .with_processing_enabled(false);
        let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(8);
        let handle = Arc::new(DownloadHandle::new(
            "download",
            EngineType::Mesio,
            config,
            event_tx,
        ));

        let result = MesioEngine::new()
            .with_native_flv_opener(Arc::new(FailingNativeFlv))
            .run(handle)
            .await;
        assert!(
            result.is_ok(),
            "post-start failure already emitted DownloadFailed: {result:?}"
        );

        let terminal = event_rx
            .try_recv()
            .expect("DownloadFailed event should be emitted");
        assert!(matches!(
            terminal,
            crate::traits::SegmentEvent::DownloadFailed {
                kind: DownloadFailureKind::Network,
                ..
            }
        ));
    }
}
