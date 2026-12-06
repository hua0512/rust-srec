//! MPEG-DASH download orchestrator.
//!
//! This module provides the `DashDownloader` struct which starts mesio DASH
//! sessions. Their output is one fragmented MP4 stream of `HlsData` items,
//! so it is processed and written by [`super::segmented::SegmentedRecorder`]
//! under the DASH label.

use mesio::flv::FlvProtocolConfig;
use mesio::{DownloadError, DownloadRequest, MesioConfig, MesioDownloader, ProtocolSelection};
use std::sync::Arc;

use super::classify_download_error;
use super::config::build_dash_config;
use super::helpers::{DownloadStats, MesioFailure};
use super::segmented::{SegmentedProtocol, SegmentedRecorder, SessionLifecycle};
use crate::traits::{DownloadFailureKind, DownloadHandle, EngineStartError};
use srec_core::domain::engine_config::MesioEngineConfig;

/// MPEG-DASH download orchestrator.
///
/// Starts a DASH session with the engine's DASH settings and records it
/// through the shared fMP4 writer path, with or without pipeline processing.
pub(super) struct DashDownloader {
    /// The download attempt: shared configuration, event sender, cancellation
    /// token and manual-split control.
    handle: Arc<DownloadHandle>,
    /// Engine-specific configuration.
    engine_config: MesioEngineConfig,
}

impl DashDownloader {
    /// Create a new DASH downloader.
    ///
    /// # Arguments
    /// * `handle` - The download attempt to record.
    /// * `engine_config` - Mesio engine-specific configuration.
    pub(super) fn new(handle: Arc<DownloadHandle>, engine_config: MesioEngineConfig) -> Self {
        Self {
            handle,
            engine_config,
        }
    }

    /// Run the DASH download, consuming the stream and writing to files.
    ///
    /// Returns download statistics on success.
    pub(super) async fn run(self) -> std::result::Result<DownloadStats, MesioFailure> {
        let token = self.handle.cancellation_token.child_token();
        let config = self.handle.config_snapshot();

        let dash_config = build_dash_config(&config, &self.engine_config).map_err(|e| {
            MesioFailure::pre_start(EngineStartError::new(
                classify_download_error(&e),
                format!("Invalid DASH configuration: {e}"),
            ))
        })?;
        let downloader = MesioDownloader::new(MesioConfig {
            hls: Default::default(),
            flv: FlvProtocolConfig::default(),
            dash: dash_config,
            token: token.clone(),
        });

        let request = DownloadRequest::from_url(&config.url)
            .map_err(|e| {
                MesioFailure::pre_start(EngineStartError::new(
                    classify_download_error(&e),
                    format!("Invalid DASH download URL: {e}"),
                ))
            })?
            .with_protocol(ProtocolSelection::Dash(Default::default()))
            .with_cancel(token.clone());

        let session = downloader.start_dash(request).await.map_err(|e| {
            // Refused at the start, the presentation itself is unrecordable
            // (e.g. DRM). Later in a recording the same refusal may come from
            // one period only, so it keeps its general classification there.
            let kind = if matches!(e, DownloadError::Unsupported { .. }) {
                DownloadFailureKind::UnsupportedStream
            } else {
                classify_download_error(&e)
            };
            MesioFailure::pre_start(EngineStartError::new(
                kind,
                format!("Failed to start DASH download: {e}"),
            ))
        })?;

        SegmentedRecorder::new(self.handle, self.engine_config)
            .record(
                SegmentedProtocol::Dash,
                token,
                session.items,
                Some(session.events),
                SessionLifecycle::from(session.handle),
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::time::Duration;

    use tokio::sync::mpsc;
    use tokio::time::timeout;

    use super::*;
    use crate::EngineEndSignal;
    use crate::traits::{DownloadConfig, EngineType, SegmentEvent};

    const FIXTURES: &[(&str, &[u8])] = &[
        (
            "v/init.mp4",
            include_bytes!("../../../../../crates/mp4/tests/fixtures/dash/video-init.mp4"),
        ),
        (
            "v/t0.m4s",
            include_bytes!("../../../../../crates/mp4/tests/fixtures/dash/video-1.m4s"),
        ),
        (
            "v/t12288.m4s",
            include_bytes!("../../../../../crates/mp4/tests/fixtures/dash/video-2.m4s"),
        ),
        (
            "a/init.mp4",
            include_bytes!("../../../../../crates/mp4/tests/fixtures/dash/audio-init.mp4"),
        ),
        (
            "a/t0.m4s",
            include_bytes!("../../../../../crates/mp4/tests/fixtures/dash/audio-1.m4s"),
        ),
        (
            "a/t45056.m4s",
            include_bytes!("../../../../../crates/mp4/tests/fixtures/dash/audio-2.m4s"),
        ),
        (
            "a/t96256.m4s",
            include_bytes!("../../../../../crates/mp4/tests/fixtures/dash/audio-3.m4s"),
        ),
    ];

    /// The fixtures as a static presentation: two video segments and three
    /// audio segments addressed by `$Time$` timelines.
    const STATIC_MPD: &str = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2.1S">
  <Period>
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="v/t$Time$.m4s" initialization="v/init.mp4" timescale="12288">
        <SegmentTimeline><S t="0" d="12288" r="1"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v" bandwidth="40000" codecs="avc1.64000a"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4">
      <SegmentTemplate media="a/t$Time$.m4s" initialization="a/init.mp4" timescale="48000">
        <SegmentTimeline><S t="0" d="45056"/><S d="51200"/><S d="4096"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="a" bandwidth="24000" codecs="mp4a.40.2"/>
    </AdaptationSet>
  </Period>
</MPD>"#;

    /// Serves the static presentation at `/stream` and returns its URL. The
    /// URL has no `.mpd` extension: the DASH downloader records whatever it is
    /// given as DASH.
    async fn serve_static_presentation() -> (String, tokio_util::task::AbortOnDropHandle<()>) {
        let mut files: HashMap<String, Vec<u8>> = FIXTURES
            .iter()
            .map(|(path, body)| ((*path).to_owned(), body.to_vec()))
            .collect();
        files.insert("stream".to_owned(), STATIC_MPD.as_bytes().to_vec());
        let files = Arc::new(files);
        let (address, server) = crate::utils::test_support::serve_http_get(move |path| {
            let files = Arc::clone(&files);
            async move {
                match files.get(path.trim_start_matches('/')) {
                    Some(body) => (200, "application/octet-stream", body.clone()),
                    None => (404, "text/plain", Vec::new()),
                }
            }
        })
        .await;
        (format!("http://{address}/stream"), server)
    }

    async fn record_static_presentation(processing: bool) {
        let (url, _server) = serve_static_presentation().await;
        let temp = tempfile::tempdir().expect("tempdir");
        let config = DownloadConfig::new(
            url,
            temp.path().to_path_buf(),
            "streamer",
            "streamer",
            "session",
        )
        .with_filename_template("dash-test")
        .with_protocol(crate::DownloadProtocol::Dash)
        .with_processing_enabled(processing);
        let (event_tx, mut event_rx) = mpsc::channel(64);
        let handle = Arc::new(DownloadHandle::new(
            "download",
            EngineType::Mesio,
            config,
            event_tx,
        ));
        let downloader = DashDownloader::new(handle.clone(), MesioEngineConfig::default());

        let stats = timeout(Duration::from_secs(30), downloader.run())
            .await
            .expect("a static presentation ends")
            .expect("recorded");
        assert!(stats.total_bytes > 0);

        let mut completed = None;
        while let Ok(event) = event_rx.try_recv() {
            match event {
                SegmentEvent::DownloadCompleted { engine_signal, .. } => {
                    completed = Some(engine_signal)
                }
                SegmentEvent::DownloadFailed { message, .. } => panic!("failed: {message}"),
                _ => {}
            }
        }
        assert_eq!(completed, Some(EngineEndSignal::DashEnd));
        if processing {
            assert_ne!(
                handle.manual_split.snapshot().revision,
                0,
                "the pipeline drives the attempt's own manual-split control"
            );
        }

        let written: Vec<_> = std::fs::read_dir(temp.path())
            .expect("output directory")
            .map(|entry| entry.expect("entry").path())
            .collect();
        assert!(
            written
                .iter()
                .any(|path| path.extension().is_some_and(|ext| ext == "m4s")),
            "{written:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn static_presentation_is_recorded_raw_and_ends_authoritatively() {
        record_static_presentation(false).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn static_presentation_is_recorded_through_the_pipeline_and_ends_authoritatively() {
        record_static_presentation(true).await;
    }
}
