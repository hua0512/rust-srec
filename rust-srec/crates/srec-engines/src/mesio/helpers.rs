//! Shared helpers for FLV and segmented (HLS/DASH) download orchestrators.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use futures::StreamExt;
use jiff::Timestamp;
use mesio::DownloadError;
use pipeline_common::{
    PipelineError, PipelineSender, ProgressConfig, RunCompletionError, WriterCallbacks,
    WriterError, WriterStats, settle_run,
};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use super::progress::ProgressReporter;
use crate::traits::{
    DownloadConfig, DownloadFailureKind, DownloadHandle, EngineStartError, SegmentEvent,
    SegmentInfo,
};
use crate::utils::{observe_segment_event_send, sanitize_engine_message};

/// Attaches `config.url` (priority 0) and `config.fallback_sources` (priority 1..)
/// as mesio [`mesio::ContentSource`] candidates when fallback sources are present,
/// tagging each source with its token-free canonical CDN label or URL host.
pub(super) fn attach_fallback_sources(
    mut request: mesio::DownloadRequest,
    config: &DownloadConfig,
) -> mesio::DownloadRequest {
    if !config.fallback_sources.is_empty() {
        let mut primary = mesio::ContentSource::new(config.url.clone(), 0);
        if let Some(label) = config.cdn_key_for_url(&config.url) {
            primary = primary.with_label(label);
        }
        request = request.add_source(primary);
        for (idx, fallback) in config.fallback_sources.iter().enumerate() {
            let priority = u8::try_from(idx + 1).unwrap_or(u8::MAX);
            let mut source = mesio::ContentSource::new(fallback.url.clone(), priority);
            if let Some(label) = fallback
                .cdn_key
                .clone()
                .or_else(|| config.cdn_key_for_url(&fallback.url))
            {
                source = source.with_label(label);
            }
            request = request.add_source(source);
        }
    }
    request
}

/// Failure returned by mesio protocol downloaders.
///
/// Separates pre-start failures (no terminal [`SegmentEvent`] was queued, so
/// [`super::MesioEngine`] must return `Err(EngineStartError)`) from failures
/// that already queued [`SegmentEvent::DownloadFailed`] (for which
/// [`super::MesioEngine`] returns `Ok(())` to match the cross-engine
/// `DownloadEngine::run` contract).
#[derive(Debug)]
pub(super) struct MesioFailure {
    pub error: EngineStartError,
    pub terminal_emitted: bool,
}

impl MesioFailure {
    pub(super) fn pre_start(error: EngineStartError) -> Self {
        Self {
            error,
            terminal_emitted: false,
        }
    }

    pub(super) fn terminal_emitted(error: EngineStartError) -> Self {
        Self {
            error,
            terminal_emitted: true,
        }
    }
}

// ---------------------------------------------------------------------------
// DownloadStats
// ---------------------------------------------------------------------------

/// Statistics returned after download completes.
#[derive(Debug, Clone, Default)]
pub(super) struct DownloadStats {
    /// Total bytes written across all files.
    pub total_bytes: u64,
    /// Total media duration in seconds.
    pub total_duration_secs: f64,
    /// Number of files created.
    pub files_created: u32,
}

// ---------------------------------------------------------------------------
// Writer callback wiring
// ---------------------------------------------------------------------------

/// Wire up split template resolution, segment start/complete events, and
/// progress callbacks on a protocol writer.
pub(super) fn wire_writer_callbacks(
    writer: &mut impl WriterCallbacks,
    handle: &DownloadHandle,
    reporter: &ProgressReporter,
    progress_config: ProgressConfig,
) {
    if let Some(resolver) = handle.split_template_resolver() {
        writer.set_split_template_resolver(resolver);
    }
    setup_segment_callbacks(writer, &handle.event_tx);
    writer.set_progress_callback_with_config(reporter.writer_progress_callback(), progress_config);
}

/// Wire up segment-start and segment-complete callbacks on the writer.
///
/// Progress reporting is attached separately through [`ProgressReporter`] so
/// downloaders can combine writer progress with in-flight network telemetry
/// and smooth rates across segments.
///
/// Callbacks run on a blocking thread; `blocking_send` applies backpressure
/// rather than unbounded buffering.
fn setup_segment_callbacks(
    writer: &mut impl WriterCallbacks,
    event_tx: &mpsc::Sender<SegmentEvent>,
) {
    let event_tx_start = event_tx.clone();
    let event_tx_complete = event_tx.clone();

    // Segments are strictly sequential (start N, complete N, start N+1, …),
    // so a single atomic timestamp is enough to pass started_at from the start
    // callback to the complete callback without locking.
    let started_at_ms = Arc::new(AtomicI64::new(0));
    let started_at_writer = Arc::clone(&started_at_ms);
    let started_at_reader = started_at_ms;

    writer.set_on_segment_start_callback(move |path, sequence| {
        let started_at = Timestamp::now();
        started_at_writer.store(started_at.as_millisecond(), Ordering::Release);
        let event = SegmentEvent::SegmentStarted {
            path: path.to_path_buf(),
            sequence,
            started_at,
        };
        if let Err(error) = event_tx_start.blocking_send(event) {
            debug!(%error, "segment-start event receiver closed");
        }
    });

    writer.set_on_segment_complete_callback(move |segment| {
        let event_path = segment.path.to_path_buf();

        let ms = started_at_reader.swap(0, Ordering::Acquire);
        let started_at = if ms != 0 {
            Timestamp::from_millisecond(ms).ok()
        } else {
            None
        };

        let event = SegmentEvent::SegmentCompleted(SegmentInfo {
            path: event_path,
            duration_secs: segment.duration_secs,
            size_bytes: segment.size_bytes,
            index: segment.sequence,
            started_at,
            completed_at: Timestamp::now(),
            split_reason: segment.split_reason.cloned(),
        });
        if let Err(error) = event_tx_complete.blocking_send(event) {
            debug!(%error, "segment-complete event receiver closed");
        }
    });
}

// ---------------------------------------------------------------------------
// consume_stream
// ---------------------------------------------------------------------------

/// The text of `error` for logs and events. With a managed account only its
/// kind and status are kept, because the rest can hold account material.
pub(super) fn download_error_message(error: &DownloadError, managed_credentials: bool) -> String {
    if managed_credentials {
        error.summary().to_string()
    } else {
        error.to_string()
    }
}

/// How [`consume_stream`] stopped reading its input stream.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum StreamOutcome {
    /// The input stream yielded `None` without error or cancellation.
    Exhausted,
    /// Cancellation fired via the parent or child token.
    Cancelled,
    /// The downstream channel closed before the input stream ended.
    SinkClosed,
    /// The input stream yielded a classified error.
    Failed {
        kind: DownloadFailureKind,
        message: String,
    },
}

impl StreamOutcome {
    pub(super) fn into_error(self) -> Option<(DownloadFailureKind, String)> {
        match self {
            Self::Failed { kind, message } => Some((kind, message)),
            Self::Exhausted | Self::Cancelled | Self::SinkClosed => None,
        }
    }
}

pub(super) struct StreamConsumeContext<'a> {
    pub managed_credentials: bool,
    pub parent_token: &'a CancellationToken,
    pub child_token: &'a CancellationToken,
    pub streamer_id: &'a str,
    pub protocol: &'a str,
}

/// Consume a protocol stream, forwarding items to a [`PipelineSender`].
///
/// `inspect` is invoked on every successful item before forwarding so callers
/// can tap protocol-specific signals (e.g. HLS and DASH observing
/// `HlsData::EndMarker(Some(SplitReason::EndOfStream))` to surface
/// `EngineEndSignal::HlsEndlist` / `DashEnd`). FLV callers pass a no-op
/// closure.
pub(super) async fn consume_stream<T: Send>(
    stream: impl futures::Stream<Item = std::result::Result<T, DownloadError>> + Unpin,
    tx: &PipelineSender<T>,
    context: StreamConsumeContext<'_>,
    classify: impl Fn(&DownloadError) -> DownloadFailureKind,
    mut inspect: impl FnMut(&T),
) -> StreamOutcome {
    let mut stream = std::pin::pin!(stream);
    // One wait-list registration per token for the whole stream. A fresh
    // `cancelled()` future inside each `select!` would register and
    // deregister on every item, once to receive it and once to forward it.
    let mut parent_cancelled = std::pin::pin!(context.parent_token.cancelled());
    let mut child_cancelled = std::pin::pin!(context.child_token.cancelled());

    loop {
        let result = tokio::select! {
            biased;
            _ = &mut parent_cancelled => {
                debug!(
                    protocol = context.protocol,
                    streamer_id = context.streamer_id,
                    "Download cancelled while waiting for stream data"
                );
                return StreamOutcome::Cancelled;
            }
            _ = &mut child_cancelled => {
                debug!(
                    protocol = context.protocol,
                    streamer_id = context.streamer_id,
                    "Download cancelled while waiting for stream data"
                );
                return StreamOutcome::Cancelled;
            }
            result = stream.next() => result,
        };
        let Some(result) = result else {
            return StreamOutcome::Exhausted;
        };

        match result {
            Ok(item) => {
                inspect(&item);
                let send_result = tokio::select! {
                    biased;
                    _ = &mut parent_cancelled => {
                        debug!(
                            protocol = context.protocol,
                            streamer_id = context.streamer_id,
                            "Download cancelled while forwarding stream data"
                        );
                        return StreamOutcome::Cancelled;
                    }
                    _ = &mut child_cancelled => {
                        debug!(
                            protocol = context.protocol,
                            streamer_id = context.streamer_id,
                            "Download cancelled while forwarding stream data"
                        );
                        return StreamOutcome::Cancelled;
                    }
                    result = tx.send(Ok(item)) => result,
                };
                if send_result.is_err() {
                    warn!(
                        protocol = context.protocol,
                        "Channel closed, stopping download"
                    );
                    return StreamOutcome::SinkClosed;
                }
            }
            Err(e) => {
                let kind = classify(&e);
                let msg = download_error_message(&e, context.managed_credentials);
                error!(
                    protocol = context.protocol,
                    streamer_id = context.streamer_id,
                    error = %msg,
                    ?kind,
                    "Stream failed"
                );
                let send_result = tokio::select! {
                    biased;
                    _ = &mut parent_cancelled => {
                        debug!(
                            protocol = context.protocol,
                            streamer_id = context.streamer_id,
                            "Download cancelled while forwarding a stream error"
                        );
                        return StreamOutcome::Failed { kind, message: msg };
                    }
                    _ = &mut child_cancelled => {
                        debug!(
                            protocol = context.protocol,
                            streamer_id = context.streamer_id,
                            "Download cancelled while forwarding a stream error"
                        );
                        return StreamOutcome::Failed { kind, message: msg };
                    }
                    result = tx.send(Err(PipelineError::Upstream(Box::new(
                        std::io::Error::other(msg.clone()),
                    )))) => result,
                };
                if send_result.is_err() {
                    debug!(
                        protocol = context.protocol,
                        streamer_id = context.streamer_id,
                        "Stream error receiver already closed"
                    );
                }
                return StreamOutcome::Failed { kind, message: msg };
            }
        }
    }
}

// ---------------------------------------------------------------------------
// handle_writer_result
// ---------------------------------------------------------------------------

/// Per-download context for [`handle_writer_result`].
pub(super) struct WriterSettleContext<'a> {
    pub managed_credentials: bool,
    /// Sink for the terminal `SegmentEvent` (and the `OutputIoError` that may
    /// precede it).
    pub event_tx: &'a mpsc::Sender<SegmentEvent>,
    pub streamer_id: &'a str,
    /// `"FLV"`, `"HLS"` or `"DASH"`, used only in log and event message
    /// prefixes.
    pub protocol: &'a str,
    /// Directory the writer was told to write into
    /// (`DownloadConfig::output_dir`). Carried in the
    /// [`SegmentEvent::OutputIoError`] payload so `OutputRootGate::resolve_root`
    /// keys the same root the ffmpeg and streamlink stderr readers key.
    pub output_dir: &'a Path,
    /// How this download ended from the engine's POV — see
    /// [`crate::EngineEndSignal`]. Callers pass `CleanDisconnect`
    /// for mesio FLV's TCP-close path, `HlsEndlist` for HLS when the
    /// playlist contained `#EXT-X-ENDLIST`, and `DashEnd` for DASH when the
    /// presentation ended.
    pub engine_signal: crate::EngineEndSignal,
    /// Optional live progress reporter to flush and stop once the writer exits
    /// and before the terminal event is emitted.
    pub progress_reporter: Option<ProgressReporter>,
}

enum WriterTaskFailure {
    Join(tokio::task::JoinError),
    Writer(WriterError),
}

/// Await the writer and optional pipeline task, emit terminal events, and
/// return `DownloadStats`.
///
/// `processing_task` is `None` for raw-mode calls.
pub(super) async fn handle_writer_result(
    writer_task: JoinHandle<std::result::Result<WriterStats, WriterError>>,
    stream_error: Option<(DownloadFailureKind, String)>,
    processing_task: Option<JoinHandle<std::result::Result<(), PipelineError>>>,
    context: WriterSettleContext<'_>,
) -> std::result::Result<DownloadStats, EngineStartError> {
    let WriterSettleContext {
        managed_credentials,
        event_tx,
        streamer_id,
        protocol,
        output_dir,
        engine_signal,
        progress_reporter,
    } = context;

    let writer_result = match writer_task.await {
        Ok(Ok(stats)) => Ok(stats),
        Ok(Err(err)) => Err(WriterTaskFailure::Writer(err)),
        Err(join_error) => Err(WriterTaskFailure::Join(join_error)),
    };
    if let Some(reporter) = progress_reporter {
        reporter.finish().await;
    }

    match settle_run(writer_result, processing_task).await {
        Ok(stats) => {
            let download_stats = DownloadStats {
                total_bytes: stats.bytes_written,
                total_duration_secs: stats.duration_secs,
                files_created: stats.files_created,
            };

            if let Some((kind, msg)) = stream_error {
                let message = sanitize_engine_message(
                    &format!("{} stream error for {}: {}", protocol, streamer_id, msg),
                    managed_credentials,
                );
                observe_segment_event_send(
                    event_tx
                        .send(SegmentEvent::DownloadFailed {
                            kind,
                            message: message.clone(),
                        })
                        .await,
                    streamer_id,
                );
                return Err(EngineStartError::new(kind, message));
            }

            observe_segment_event_send(
                event_tx
                    .send(SegmentEvent::DownloadCompleted {
                        total_bytes: download_stats.total_bytes,
                        total_duration_secs: download_stats.total_duration_secs,
                        total_segments: download_stats.files_created,
                        engine_signal,
                    })
                    .await,
                streamer_id,
            );

            info!(
                "{} download completed for {}: {} items, {} files",
                protocol, streamer_id, stats.items_written, download_stats.files_created
            );

            Ok(download_stats)
        }
        Err(RunCompletionError::Pipeline(pipeline_error)) => {
            let pipeline_message = format!(
                "{} pipeline cleanup failed for {}: {}",
                protocol, streamer_id, pipeline_error
            );
            let (kind, message) = if let Some((kind, stream_message)) = stream_error {
                (
                    kind,
                    format!(
                        "{} stream error for {}: {}; {}",
                        protocol, streamer_id, stream_message, pipeline_message
                    ),
                )
            } else {
                (DownloadFailureKind::Processing, pipeline_message)
            };
            let message = sanitize_engine_message(&message, managed_credentials);
            warn!(%message, ?kind, "Pipeline processing task failed");
            observe_segment_event_send(
                event_tx
                    .send(SegmentEvent::DownloadFailed {
                        kind,
                        message: message.clone(),
                    })
                    .await,
                streamer_id,
            );
            Err(EngineStartError::new(kind, message))
        }
        Err(RunCompletionError::Writer {
            error: WriterTaskFailure::Join(join_error),
            pipeline_error,
        }) => {
            let mut writer_message = format!(
                "{} writer task failed to join for {}: {}",
                protocol, streamer_id, join_error
            );
            if let Some(cleanup_error) = pipeline_error {
                writer_message.push_str("; pipeline cleanup error: ");
                writer_message.push_str(&cleanup_error.to_string());
            }

            let (kind, message) = if let Some((kind, stream_message)) = stream_error {
                (
                    kind,
                    format!(
                        "{} stream error for {}: {}; {}",
                        protocol, streamer_id, stream_message, writer_message
                    ),
                )
            } else {
                (DownloadFailureKind::Processing, writer_message)
            };
            let message = sanitize_engine_message(&message, managed_credentials);
            error!(protocol, streamer_id, ?kind, %message, "Download writer task failed to join");
            observe_segment_event_send(
                event_tx
                    .send(SegmentEvent::DownloadFailed {
                        kind,
                        message: message.clone(),
                    })
                    .await,
                streamer_id,
            );
            Err(EngineStartError::new(kind, message))
        }
        Err(RunCompletionError::Writer {
            error: WriterTaskFailure::Writer(writer_error),
            pipeline_error,
        }) => {
            let writer_kind = classify_writer_error(&writer_error);
            let mut writer_message = format!(
                "{} writer error for {}: {}",
                protocol, streamer_id, writer_error
            );
            if let Some(cleanup_error) = pipeline_error {
                writer_message.push_str("; pipeline cleanup error: ");
                writer_message.push_str(&cleanup_error.to_string());
            }

            // Preserve the upstream diagnosis while independently reporting output
            // failures: storage can fail while buffered data is being closed.
            let (kind, message) = if let Some((kind, stream_message)) = stream_error {
                (
                    kind,
                    format!(
                        "{} stream error for {}: {}; {}",
                        protocol, streamer_id, stream_message, writer_message
                    ),
                )
            } else {
                (writer_kind, writer_message)
            };

            // The translator stops at DownloadFailed, so storage must be gated first.
            if let DownloadFailureKind::OutputRootUnavailable { io_kind } = writer_kind {
                observe_segment_event_send(
                    event_tx
                        .send(SegmentEvent::OutputIoError {
                            output_dir: output_dir.to_path_buf(),
                            io_kind,
                            detail: sanitize_engine_message(
                                &format!("mesio {}: {}", protocol, writer_error),
                                managed_credentials,
                            ),
                        })
                        .await,
                    streamer_id,
                );
            }

            let message = sanitize_engine_message(&message, managed_credentials);
            error!(protocol, streamer_id, ?kind, %message, "Download writer failed");
            observe_segment_event_send(
                event_tx
                    .send(SegmentEvent::DownloadFailed {
                        kind,
                        message: message.clone(),
                    })
                    .await,
                streamer_id,
            );
            Err(EngineStartError::new(kind, message))
        }
    }
}

/// Classify output-side I/O only. An input error's source can also be an
/// io::Error (for example a network timeout), but says nothing about storage.
fn classify_writer_error(error: &WriterError) -> DownloadFailureKind {
    match error {
        WriterError::InputError(input) => match DownloadFailureKind::from_error_chain(input) {
            Some(DownloadFailureKind::OutputRootUnavailable { .. }) => DownloadFailureKind::Io,
            Some(kind) => kind,
            None => DownloadFailureKind::Processing,
        },
        WriterError::InputAndClose { close, .. } => classify_writer_error(close),
        _ => {
            DownloadFailureKind::from_error_chain(error).unwrap_or(DownloadFailureKind::Processing)
        }
    }
}

#[cfg(test)]
mod tests {
    use pipeline_common::{ChannelSpec, passthrough_channel};

    use super::*;
    use crate::IoErrorKindSer;

    #[tokio::test]
    async fn managed_mesio_stream_errors_keep_http_evidence_without_log_or_terminal_secrets() {
        let captured = crate::utils::test_support::CapturedLog::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_writer(captured.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let parent_token = CancellationToken::new();
        let child_token = parent_token.child_token();
        let (tx, mut rx) = passthrough_channel::<u8>(ChannelSpec::items(4));
        let error = mesio::DownloadError::HttpStatus { status: reqwest::StatusCode::FORBIDDEN, url: "https://cdn.invalid/signed-path-sentinel?Cookie=cookie-sentinel&Authorization=token-sentinel".into(), operation: "segment" };
        let outcome = consume_stream(
            futures::stream::iter([Err(error)]),
            &tx,
            StreamConsumeContext {
                managed_credentials: true,
                parent_token: &parent_token,
                child_token: &child_token,
                streamer_id: "managed",
                protocol: "HLS",
            },
            super::super::classify_download_error,
            |_| {},
        )
        .await;
        let result = outcome.into_error().expect("expected classified failure");
        assert_eq!(
            result.0,
            DownloadFailureKind::HttpClientError { status: 403 }
        );
        let forwarded = rx.recv().await.unwrap().unwrap_err();
        assert!(matches!(forwarded, PipelineError::Upstream(_)));
        assert!(!forwarded.to_string().contains("sentinel"));
        let (event_tx, mut events) = mpsc::channel(4);
        let writer = tokio::spawn(async {
            Ok(WriterStats {
                items_written: 0,
                files_created: 0,
                bytes_written: 0,
                duration_secs: 0.0,
            })
        });
        let result = handle_writer_result(
            writer,
            Some(result),
            None,
            WriterSettleContext {
                managed_credentials: true,
                event_tx: &event_tx,
                streamer_id: "managed",
                protocol: "HLS",
                output_dir: Path::new("."),
                engine_signal: crate::EngineEndSignal::CleanDisconnect,
                progress_reporter: None,
            },
        )
        .await;
        let error = result.unwrap_err();
        assert_eq!(
            error.kind,
            DownloadFailureKind::HttpClientError { status: 403 }
        );
        let terminal = events.try_recv().unwrap();
        assert!(matches!(
            &terminal,
            SegmentEvent::DownloadFailed {
                kind: DownloadFailureKind::HttpClientError { status: 403 },
                ..
            }
        ));
        let rendered = format!("{} {terminal:?} {error:?}", captured.contents());
        assert!(rendered.contains("Stream failed"));
        assert!(
            rendered.contains("HTTP 403 Forbidden during segment"),
            "{rendered}"
        );
        assert!(!rendered.contains("sentinel"), "{rendered}");
    }

    #[tokio::test]
    async fn stream_consumption_stops_when_cancelled_while_source_is_pending() {
        let parent_token = CancellationToken::new();
        let child_token = parent_token.child_token();
        let cancel = parent_token.clone();
        let (tx, _rx) = passthrough_channel::<u8>(ChannelSpec::items(1));

        tokio::spawn(async move {
            tokio::task::yield_now().await;
            cancel.cancel();
        });

        let result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            consume_stream(
                futures::stream::pending::<std::result::Result<u8, DownloadError>>(),
                &tx,
                StreamConsumeContext {
                    managed_credentials: false,
                    parent_token: &parent_token,
                    child_token: &child_token,
                    streamer_id: "streamer-1",
                    protocol: "FLV",
                },
                |_| DownloadFailureKind::Network,
                |_| {},
            ),
        )
        .await
        .expect("cancellation should unblock a pending source");

        assert_eq!(result, StreamOutcome::Cancelled);
    }

    #[tokio::test]
    async fn stream_consumption_stops_when_cancelled_while_sink_is_full() {
        let parent_token = CancellationToken::new();
        let child_token = parent_token.child_token();
        let cancel = parent_token.clone();
        let (tx, mut rx) = passthrough_channel::<u8>(ChannelSpec::items(1));
        tx.send(Ok(1)).await.expect("initial item should fill sink");

        tokio::spawn(async move {
            tokio::task::yield_now().await;
            cancel.cancel();
        });

        let result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            consume_stream(
                futures::stream::iter([Ok::<u8, DownloadError>(2)]),
                &tx,
                StreamConsumeContext {
                    managed_credentials: false,
                    parent_token: &parent_token,
                    child_token: &child_token,
                    streamer_id: "streamer-1",
                    protocol: "FLV",
                },
                |_| DownloadFailureKind::Network,
                |_| {},
            ),
        )
        .await
        .expect("cancellation should unblock a full sink");

        assert_eq!(result, StreamOutcome::Cancelled);
        assert_eq!(
            rx.recv()
                .await
                .expect("initial item should remain")
                .unwrap(),
            1
        );
        drop(tx);
        assert!(rx.recv().await.is_none());

        // Also verify cancellation while item slots are free and only the byte budget is full.
        let parent_token = CancellationToken::new();
        let child_token = parent_token.child_token();
        let cancel = parent_token.clone();
        let (tx, mut rx) =
            passthrough_channel::<Vec<u8>>(ChannelSpec::bytes(4, Vec::len).with_item_capacity(4));
        tx.send(Ok(vec![1; 4]))
            .await
            .expect("initial item should consume byte budget");

        tokio::spawn(async move {
            tokio::task::yield_now().await;
            cancel.cancel();
        });

        let result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            consume_stream(
                futures::stream::iter([Ok::<Vec<u8>, DownloadError>(vec![2; 4])]),
                &tx,
                StreamConsumeContext {
                    managed_credentials: false,
                    parent_token: &parent_token,
                    child_token: &child_token,
                    streamer_id: "streamer-1",
                    protocol: "FLV",
                },
                |_| DownloadFailureKind::Network,
                |_| {},
            ),
        )
        .await
        .expect("cancellation should unblock a byte-budgeted sink");

        assert_eq!(result, StreamOutcome::Cancelled);
        assert_eq!(
            rx.recv()
                .await
                .expect("initial item should remain")
                .unwrap(),
            vec![1; 4]
        );
        drop(tx);
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn writer_join_failure_waits_for_processing_tasks_and_keeps_context() {
        let writer_task = tokio::spawn(std::future::pending::<
            std::result::Result<WriterStats, WriterError>,
        >());
        writer_task.abort();

        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let processing_task = tokio::spawn(async move {
            let _ = started_tx.send(());
            let _ = release_rx.await;
            Err::<(), PipelineError>(PipelineError::Strategy(Box::new(std::io::Error::other(
                "cleanup failed",
            ))))
        });
        let (event_tx, mut event_rx) = mpsc::channel(1);

        let settlement = tokio::spawn(async move {
            handle_writer_result(
                writer_task,
                Some((
                    DownloadFailureKind::Network,
                    "upstream disconnected".to_string(),
                )),
                Some(processing_task),
                WriterSettleContext {
                    managed_credentials: false,
                    event_tx: &event_tx,
                    streamer_id: "streamer-1",
                    protocol: "FLV",
                    output_dir: Path::new("/rec/streamer-1"),
                    engine_signal: crate::EngineEndSignal::CleanDisconnect,
                    progress_reporter: None,
                },
            )
            .await
        });

        tokio::time::timeout(std::time::Duration::from_secs(1), started_rx)
            .await
            .expect("processing cleanup should start")
            .expect("processing cleanup start sender should remain available");
        assert!(
            !settlement.is_finished(),
            "writer failure must still await pipeline cleanup"
        );
        release_tx
            .send(())
            .expect("processing task should still be waiting");

        let error = tokio::time::timeout(std::time::Duration::from_secs(1), settlement)
            .await
            .expect("settlement should complete")
            .expect("settlement task should not panic")
            .expect_err("writer join failure should fail the run");
        assert_eq!(error.kind, DownloadFailureKind::Network);
        let message = error.to_string();
        assert!(message.contains("upstream disconnected"));
        assert!(message.contains("writer task failed to join"));
        assert!(message.contains("cleanup failed"));

        let event = event_rx
            .recv()
            .await
            .expect("failure event should be emitted");
        let SegmentEvent::DownloadFailed {
            kind,
            message: event_message,
        } = event
        else {
            panic!("expected DownloadFailed");
        };
        assert_eq!(kind, DownloadFailureKind::Network);
        assert_eq!(event_message, message);
    }

    /// Run `handle_writer_result` against a writer task that already failed
    /// and drain every event it emitted, in order.
    async fn settle_failed_writer(
        writer_error: WriterError,
        stream_error: Option<(DownloadFailureKind, String)>,
    ) -> Vec<SegmentEvent> {
        let writer_task =
            tokio::spawn(async move { Err::<WriterStats, WriterError>(writer_error) });
        let (event_tx, mut event_rx) = mpsc::channel(4);

        let result = handle_writer_result(
            writer_task,
            stream_error,
            None,
            WriterSettleContext {
                managed_credentials: false,
                event_tx: &event_tx,
                streamer_id: "streamer-1",
                protocol: "FLV",
                output_dir: Path::new("/rec/streamer-1/2026-09-03"),
                engine_signal: crate::EngineEndSignal::CleanDisconnect,
                progress_reporter: None,
            },
        )
        .await;
        assert!(result.is_err(), "a writer error must fail the run");

        drop(event_tx);
        let mut events = Vec::new();
        while let Some(event) = event_rx.recv().await {
            events.push(event);
        }
        events
    }

    #[test]
    fn file_scoped_writer_io_keeps_the_circuit_breaker() {
        let kind = classify_writer_error(&WriterError::Io(std::io::Error::other("broken pipe")));
        assert_eq!(kind, DownloadFailureKind::Io);
        assert!(kind.affects_circuit_breaker());
    }

    #[tokio::test]
    async fn writer_enospc_still_reaches_the_gate_when_a_stream_error_came_first() {
        let events = settle_failed_writer(
            WriterError::Io(std::io::Error::from(std::io::ErrorKind::StorageFull)),
            Some((
                DownloadFailureKind::Network,
                "upstream disconnected".to_string(),
            )),
        )
        .await;

        assert!(
            matches!(events[0], SegmentEvent::OutputIoError { .. }),
            "the filesystem is full regardless of why the stream ended, got {:?}",
            events
        );
        // The stream error is still the reported cause of the attempt.
        let SegmentEvent::DownloadFailed { kind, message } = &events[1] else {
            panic!("expected DownloadFailed, got {:?}", events);
        };
        assert_eq!(*kind, DownloadFailureKind::Network);
        assert!(message.contains("upstream disconnected"), "{message}");
    }

    #[tokio::test]
    async fn writer_processing_failure_stays_unrecoverable_and_skips_the_gate() {
        let events =
            settle_failed_writer(WriterError::Internal("writer not open".to_string()), None).await;

        let SegmentEvent::DownloadFailed { kind, .. } = &events[0] else {
            panic!("expected DownloadFailed, got {:?}", events);
        };
        assert_eq!(*kind, DownloadFailureKind::Processing);
        assert!(kind.affects_circuit_breaker());
        assert!(!kind.is_recoverable());
        assert_eq!(
            events.len(),
            1,
            "no OutputIoError for a non-I/O writer failure"
        );
    }

    #[tokio::test]
    async fn writer_output_errors_reach_the_gate_before_the_terminal() {
        for io_kind in [
            IoErrorKindSer::StorageFull,
            IoErrorKindSer::ReadOnlyFilesystem,
            IoErrorKindSer::PermissionDenied,
            IoErrorKindSer::NotFound,
            IoErrorKindSer::TimedOut,
        ] {
            for strategy in ["direct", "flv", "input_and_close"] {
                let io = std::io::Error::from(io_kind.to_io_kind());
                let error = match strategy {
                    "flv" => WriterError::Strategy(Box::new(flv_fix::FlvStrategyError::Io(io))),
                    "input_and_close" => WriterError::InputAndClose {
                        input: PipelineError::Io(std::io::Error::from(
                            std::io::ErrorKind::ConnectionReset,
                        )),
                        close: Box::new(WriterError::Io(io)),
                    },
                    _ => WriterError::Io(io),
                };
                let events = settle_failed_writer(error, None).await;
                assert!(
                    matches!(&events[0], SegmentEvent::OutputIoError { io_kind: actual, .. } if *actual == io_kind)
                );
                let SegmentEvent::DownloadFailed { kind, .. } = &events[1] else {
                    panic!("expected DownloadFailed, got {events:?}");
                };
                assert_eq!(
                    *kind,
                    DownloadFailureKind::OutputRootUnavailable { io_kind }
                );
                // The gate blocks starts until the root recovers; charging the
                // engine circuit breaker too would keep it blocked afterwards.
                assert!(!kind.affects_circuit_breaker(), "{kind:?}");
                assert!(kind.is_recoverable(), "{kind:?}");
                assert_eq!(events.len(), 2);
            }
        }
    }

    #[tokio::test]
    async fn upstream_io_failures_do_not_gate_the_output_root() {
        let events = settle_failed_writer(
            WriterError::InputError(PipelineError::Io(std::io::Error::from(
                std::io::ErrorKind::TimedOut,
            ))),
            Some((DownloadFailureKind::Network, "upstream timeout".to_owned())),
        )
        .await;
        assert!(matches!(
            &events[0],
            SegmentEvent::DownloadFailed {
                kind: DownloadFailureKind::Network,
                ..
            }
        ));
        assert_eq!(events.len(), 1);
    }
}
