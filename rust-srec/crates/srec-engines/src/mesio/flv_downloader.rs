//! FLV-specific download orchestrator.
//!
//! This module provides the `FlvDownloader` struct which handles FLV stream
//! downloading, including stream consumption, writer management, and event emission.
//! It supports both pipeline-processed and raw download modes.

use flv::data::FlvData;
use flv_fix::{FlvPipeline, FlvPipelineConfig, FlvWriter, FlvWriterConfig};
use mesio::{
    BoxMediaStream, DownloadError, DownloadRequest, DownloadTerminal, MesioConfig, MesioDownloader,
    ProtocolSelection,
};
use pipeline_common::{
    PipelineProvider, ProgressConfig, ProtocolWriter, StreamerContext, passthrough_channel,
    spawn_pipeline,
};
use std::convert::Infallible;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use super::super::utils::{TASK_SETTLEMENT_TIMEOUT, sanitize_engine_message};
use super::cdn_comparison::{Comparison, Metered, SpeedWatch, Timing};
use super::config::{apply_flv_fix_config, build_flv_config};
use super::helpers::{self, DownloadStats, MesioFailure};
use super::progress::{ProgressReporter, ProgressReporterConfig};
use crate::traits::{DownloadFailureKind, DownloadHandle, EngineEndSignal, EngineStartError};
use srec_core::domain::engine_config::MesioEngineConfig;

/// FLV-specific download orchestrator.
///
/// Handles FLV stream downloading with support for both pipeline-processed
/// and raw download modes. Manages stream consumption, writer setup, and
/// event emission through the provided channel.
pub(super) struct FlvDownloader {
    /// The download attempt: shared configuration, event sender, cancellation
    /// token and manual-split control.
    handle: Arc<DownloadHandle>,
    /// Engine-specific configuration.
    engine_config: MesioEngineConfig,
}

impl FlvDownloader {
    /// Create a new FLV downloader.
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

    /// Create a MesioDownloader with the configured settings.
    fn create_downloader(&self) -> MesioDownloader {
        let config = self.handle.config_snapshot();
        let flv_config = build_flv_config(&config, &self.engine_config);

        MesioDownloader::new(MesioConfig {
            flv: flv_config,
            ..MesioConfig::default()
        })
    }

    /// Run the FLV download, consuming the stream and writing to files.
    ///
    /// This method:
    /// 1. Creates a MesioDownloader with the configured FLV settings
    /// 2. Starts a typed FLV download session
    /// 4. If `enable_processing` is true, routes stream through FlvPipeline
    /// 5. Creates a FlvWriter with callbacks for segment events
    /// 6. Sends FlvData items to the writer via channel
    /// 7. Handles cancellation, progress tracking, and error reporting
    ///
    /// Returns download statistics on success.
    pub(super) async fn run(self) -> std::result::Result<DownloadStats, MesioFailure> {
        let token = self.handle.cancellation_token.child_token();

        let downloader = self.create_downloader();

        let config = self.handle.config_snapshot();
        let request = DownloadRequest::from_url(&config.url)
            .map_err(|e| {
                let kind = super::classify_download_error(&e);
                MesioFailure::pre_start(EngineStartError::new(
                    kind,
                    format!("Invalid FLV download URL: {}", e),
                ))
            })?
            .with_protocol(ProtocolSelection::Flv)
            .with_cancel(token.clone());
        let request = super::helpers::attach_fallback_sources(request, &config);

        let mut session = downloader.start_flv(request).await.map_err(|e| {
            let kind = super::classify_download_error(&e);
            MesioFailure::pre_start(EngineStartError::new(
                kind,
                format!("Failed to start FLV download: {}", e),
            ))
        })?;
        // When multi-source startup failover switched to a backup source,
        // `wrap_flv_source_session` synchronously queued `SourceSelected` as
        // the first item on `session.events`; surface its CDN key before
        // dropping the segmented-only event stream.
        use futures::{FutureExt, StreamExt};
        let mut source_url: Arc<str> = config.url.as_str().into();
        if let Some(Some(mesio::DownloadEvent::SourceSelected { url, attempt, .. })) =
            session.events.next().now_or_never()
        {
            if (attempt > 1 || url.as_ref() != config.url)
                && let Some(cdn_key) = config.cdn_key_for_url(&url)
            {
                crate::utils::observe_segment_event_send(
                    self.handle
                        .event_tx
                        .send(crate::traits::SegmentEvent::SourceSelected { cdn_key })
                        .await,
                    &config.streamer_id,
                );
            }
            source_url = url;
        }
        // ProgressTracker tracks segmented resources only; FlvWriter already
        // reports continuous byte and duration progress.
        drop(session.events);

        let timing = Timing::default();
        let items = Metered::new(session.items, timing);
        let meter = items.meter();
        let watch_speed = async {
            match config.comparison_sources.as_deref() {
                Some(sources) => {
                    let watch = SpeedWatch {
                        config: &config,
                        sources,
                        url: &source_url,
                        open: |url, cancel| self.open_for_comparison(url, cancel),
                        timing,
                    };
                    let log = |comparison: Comparison| comparison.log(&config.streamer_id);
                    watch.run(meter, log).await
                }
                None => std::future::pending::<Infallible>().await,
            }
        };
        tokio::select! {
            result = self.download(token, items, Some(session.handle)) => {
                result.map_err(MesioFailure::terminal_emitted)
            }
            never = watch_speed => match never {},
        }
    }

    /// Opens another server's copy of the stream with the recording's own
    /// settings, headers and route.
    async fn open_for_comparison(
        &self,
        url: String,
        cancel: CancellationToken,
    ) -> std::result::Result<BoxMediaStream<FlvData, DownloadError>, DownloadError> {
        let request = DownloadRequest::from_url(&url)?
            .with_protocol(ProtocolSelection::Flv)
            .with_cancel(cancel);
        let session = self.create_downloader().start_flv(request).await?;
        Ok(session.items)
    }

    /// Writes the FLV stream to files, through the FLV pipeline
    /// (defragmentation, GOP sorting, timing repair and other processing)
    /// when processing is enabled for the download and FLV, or straight to
    /// the writer otherwise. The stream ending without an error is a clean
    /// disconnect. Any source of FLV data can be recorded this way.
    pub(super) async fn download(
        &self,
        token: CancellationToken,
        flv_stream: impl futures::Stream<Item = std::result::Result<FlvData, DownloadError>>
        + Send
        + Unpin,
        session_handle: Option<mesio::DownloadHandle>,
    ) -> std::result::Result<DownloadStats, EngineStartError> {
        let config = self.handle.config_snapshot();
        let streamer_id = config.streamer_id.clone();
        let processing = config.enable_processing && self.engine_config.fix_flv;
        info!(streamer_id = %streamer_id, processing, "Starting FLV download");

        let pipeline_config = config.build_pipeline_config();
        let channel_spec = FlvPipeline::channel_spec(pipeline_config.channel_size);
        let (tx, writer_rx, processing_task) = if processing {
            let mut flv_pipeline_config = FlvPipelineConfig::default();
            if let Some(ref opts) = self.engine_config.flv_fix {
                apply_flv_fix_config(opts, &mut flv_pipeline_config);
            }

            // Manual split needs the pipeline, so only this mode enables it.
            let context = Arc::new(
                StreamerContext::with_name(&streamer_id, token.clone())
                    .with_manual_split(self.handle.manual_split.clone()),
            );
            self.handle.manual_split.enable();

            let pipeline = FlvPipeline::with_config(context, &pipeline_config, flv_pipeline_config)
                .build_pipeline();
            let pipeline_common::SpawnedPipeline {
                input_tx,
                output_rx,
                task,
            } = spawn_pipeline(pipeline, channel_spec);
            (input_tx, output_rx, Some(task))
        } else {
            let (tx, rx) = passthrough_channel(channel_spec);
            (tx, rx, None)
        };

        let mut writer = FlvWriter::new(FlvWriterConfig {
            output_dir: config.output_dir.clone(),
            base_name: config.filename_template.clone(),
        });

        let reporter = ProgressReporter::start(
            self.handle.event_tx.clone(),
            None,
            ProgressReporterConfig::from_download_config("FLV", &config),
        );

        helpers::wire_writer_callbacks(
            &mut writer,
            &self.handle,
            &reporter,
            ProgressConfig {
                bytes_interval: 256 * 1024,
                time_interval_ms: 500,
            },
        );
        reporter.activate();

        let writer_task = tokio::task::spawn_blocking(move || writer.run(writer_rx));

        let mut stream_error = helpers::consume_stream(
            flv_stream,
            &tx,
            helpers::StreamConsumeContext {
                managed_credentials: config.managed_credentials,
                parent_token: &self.handle.cancellation_token,
                child_token: &token,
                streamer_id: &streamer_id,
                protocol: "FLV",
            },
            super::classify_download_error,
            |_| {},
        )
        .await
        .into_error();

        // Closing the input lets the writer finish while the FLV reader task settles.
        drop(tx);

        if let Some(session_handle) = session_handle {
            session_handle.cancel();
            let budget = self.handle.graceful_stop_budget(TASK_SETTLEMENT_TIMEOUT);
            match session_handle.settle_within(budget).await {
                Ok(DownloadTerminal::PipelineError(reason)) => {
                    let reason = sanitize_engine_message(&reason, config.managed_credentials);
                    warn!(
                        protocol = "FLV",
                        streamer_id = %streamer_id,
                        %reason,
                        "FLV download session reported a failed reader task"
                    );
                    if stream_error.is_none()
                        && !self.handle.cancellation_token.is_cancelled()
                        && !token.is_cancelled()
                    {
                        stream_error = Some((
                            DownloadFailureKind::Processing,
                            format!("FLV session failed: {reason}"),
                        ));
                    }
                }
                Err(DownloadError::Timeout { .. }) => {
                    warn!(
                        protocol = "FLV",
                        streamer_id = %streamer_id,
                        "FLV download session did not finish within the settlement window"
                    );
                }
                Err(err) => {
                    let reason =
                        sanitize_engine_message(&err.to_string(), config.managed_credentials);
                    warn!(
                        protocol = "FLV",
                        streamer_id = %streamer_id,
                        %reason,
                        "FLV download session task failed to join"
                    );
                    if stream_error.is_none()
                        && !self.handle.cancellation_token.is_cancelled()
                        && !token.is_cancelled()
                    {
                        stream_error = Some((
                            DownloadFailureKind::Processing,
                            format!("FLV session failed: {reason}"),
                        ));
                    }
                }
                Ok(
                    DownloadTerminal::EndOfInput
                    | DownloadTerminal::AuthoritativeEnd
                    | DownloadTerminal::Cancelled
                    | DownloadTerminal::DownstreamClosed,
                ) => {}
            }
        }

        helpers::handle_writer_result(
            writer_task,
            stream_error,
            processing_task,
            helpers::WriterSettleContext {
                managed_credentials: config.managed_credentials,
                event_tx: &self.handle.event_tx,
                streamer_id: &streamer_id,
                protocol: "FLV",
                output_dir: &config.output_dir,
                // FLV streams end on a TCP close. That's "we got disconnected"
                // — could be EOF, could be the streamer's network blipping.
                // The recorder FSM treats this as ambiguous and enters
                // its quiet period to absorb a possible reconnect.
                engine_signal: EngineEndSignal::CleanDisconnect,
                progress_reporter: Some(reporter),
            },
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traits::{DownloadConfig, EngineType, SegmentEvent};
    use tokio::time::{Duration, timeout};

    #[tokio::test]
    async fn run_falls_back_to_original_url_when_primary_returns_403() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let mut paths = Vec::new();
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let mut buf = vec![0u8; 4096];
                let n = socket.read(&mut buf).await.expect("read");
                let req = String::from_utf8_lossy(&buf[..n]);
                let target = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_owned();
                paths.push(target.clone());
                if target.ends_with("&expire=0") {
                    let reply = "HTTP/1.1 403 Forbidden\r\nContent-Length: 9\r\nConnection: close\r\n\r\nForbidden";
                    socket.write_all(reply.as_bytes()).await.expect("write 403");
                } else {
                    // Valid minimal FLV header + PreviousTagSize0.
                    let body: &[u8] = &[b'F', b'L', b'V', 1, 5, 0, 0, 0, 9, 0, 0, 0, 0];
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: video/x-flv\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    socket
                        .write_all(header.as_bytes())
                        .await
                        .expect("write 200");
                    socket.write_all(body).await.expect("write flv");
                }
            }
            paths
        });

        let temp = tempfile::tempdir().expect("tempdir");
        let original = format!("http://{addr}/live/test.flv?wsAuth=a&expire=300&fcdn=ws");
        let overridden = format!("{original}&expire=0");
        let config = DownloadConfig::new(
            overridden,
            temp.path().to_path_buf(),
            "streamer",
            "streamer",
            "session",
        )
        .with_cdn_key("ws-override")
        .with_fallback_sources(vec![crate::traits::DownloadSource::new(
            original,
            Some("ws-fallback".to_owned()),
        )])
        .with_filename_template("fallback-test")
        .with_processing_enabled(false);

        let (event_tx, mut event_rx) = tokio::sync::mpsc::channel::<SegmentEvent>(32);
        let handle = DownloadHandle::new("download", EngineType::Mesio, config, event_tx);
        let downloader = FlvDownloader::new(Arc::new(handle), MesioEngineConfig::default());

        let result = timeout(Duration::from_secs(5), downloader.run())
            .await
            .expect("download timed out");
        assert!(
            result.is_ok(),
            "expected 403 fallback to succeed: {result:?}"
        );

        let mut observed_cdn = None;
        while let Ok(ev) = event_rx.try_recv() {
            if let SegmentEvent::SourceSelected { cdn_key } = ev {
                observed_cdn = Some(cdn_key);
            }
        }
        assert_eq!(observed_cdn.as_deref(), Some("ws-fallback"));

        let paths = server.await.expect("server join");
        assert_eq!(
            paths,
            vec![
                "/live/test.flv?wsAuth=a&expire=300&fcdn=ws&expire=0",
                "/live/test.flv?wsAuth=a&expire=300&fcdn=ws",
            ]
        );
    }
}
