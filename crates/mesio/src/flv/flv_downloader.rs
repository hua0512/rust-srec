//! # FLV Downloader
//!
//! This module implements efficient streaming download functionality for FLV resources.
//! It uses reqwest to download data in chunks and pipes it directly to the FLV parser,
//! minimizing memory usage and providing a seamless integration with the processing pipeline.

use bytes::{Bytes, BytesMut};
use flv::{data::FlvData, parser_async::FlvDecoderStream};
use futures::StreamExt;
use futures::stream::BoxStream;
use reqwest::{Response, StatusCode, Url};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_stream::wrappers::ReceiverStream;
use tracing::{debug, info, warn};

use super::error::FlvDownloadError;
use super::flv_config::FlvProtocolConfig;
use crate::bytes_stream::BytesStreamReader;
use crate::cancel_stream::CancelOnDropStream;
use crate::config::HttpVersionPreference;
use crate::redact::Redacted;
use crate::session::{EventSink, MediaEngine};
use crate::watchdog::StallWatchdog;
use crate::{BoxMediaStream, DownloadError, downloader::create_client_pool};
use crate::{
    DownloadEvent, DownloadRequest, DownloadSession, DownloadTerminal, Protocol, ProtocolSelection,
    ResourceId,
};
use tokio_util::sync::CancellationToken;

/// FLV Downloader for streaming FLV content from URLs
pub struct FlvDownloader {
    clients: Arc<crate::downloader::ClientPool>,
    config: FlvProtocolConfig,
}

impl FlvDownloader {
    fn log_unexpected_status(url: &Url, status: StatusCode, context: &'static str) {
        let reason = status.canonical_reason().unwrap_or("unknown");
        if status == StatusCode::NOT_FOUND {
            warn!(
                url = %Redacted(url),
                status = %status,
                reason,
                context,
                "FLV request returned 404 Not Found; stream may be offline or URL may be expired"
            );
        } else {
            warn!(
                url = %Redacted(url),
                status = %status,
                reason,
                context,
                "FLV request failed with non-success HTTP status"
            );
        }
    }

    pub fn new(config: FlvProtocolConfig) -> Result<Self, DownloadError> {
        config.validate()?;
        let clients = Arc::new(create_client_pool(&connection_config(&config.base))?);
        Ok(Self { clients, config })
    }

    pub(crate) fn with_clients(
        config: FlvProtocolConfig,
        clients: Arc<crate::downloader::ClientPool>,
    ) -> Result<Self, DownloadError> {
        config.validate()?;
        Ok(Self { clients, config })
    }

    pub fn config(&self) -> &FlvProtocolConfig {
        &self.config
    }

    /// Core method to start a download request and return the response
    async fn start_download_request(&self, url: &Url) -> Result<Response, DownloadError> {
        info!(url = %Redacted(url), "Starting FLV download request");
        debug!(url = %Redacted(url), parameter_count = self.config.base.params.len(), "Sending FLV download request");

        let admission = self
            .clients
            .rate_limiter()
            .try_admit(url)
            .map_err(|throttled| throttled.error(url, "initial_request"))?;
        let client = self.clients.client_for_url(url);
        let response = client
            .get(url.clone())
            .query(&self.config.base.params)
            .send()
            .await?;

        let status = response.status();
        if let Some(retry_in) = admission.observe(response.url(), status, response.headers()) {
            return Err(DownloadError::rate_limited(
                status,
                response.url().as_str(),
                "initial_request",
                retry_in,
            ));
        }
        drop(admission);

        // Check response status
        if !status.is_success() {
            Self::log_unexpected_status(url, status, "initial_request");
            return Err(DownloadError::http_status(
                status,
                url.as_str(),
                "initial_request",
            ));
        }

        // Fast path: Check Content-Type header if present
        // Reject obviously wrong content types early without reading body
        if let Some(content_type) = response.headers().get("content-type")
            && let Ok(ct_str) = content_type.to_str()
        {
            let ct_lower = ct_str.to_lowercase();

            // Accept: video/x-flv, video/flv, application/octet-stream, or no/unknown content type
            // Reject: text/html, text/plain, application/json (likely error responses)
            let is_text_response = ct_lower.starts_with("text/")
                || ct_lower.contains("html")
                || ct_lower.contains("json")
                || ct_lower.contains("xml");

            if is_text_response {
                warn!(
                    url = %Redacted(url),
                    "Response has text Content-Type, likely not FLV data"
                );
                return Err(DownloadError::InvalidContent {
                    protocol: "flv",
                    reason: format!(
                        "Invalid Content-Type: {}. Expected video/x-flv or binary content",
                        ct_str
                    ),
                });
            }

            debug!(url = %Redacted(url), "Content-Type check passed");
        }

        if let Some(content_length) = response.content_length() {
            info!(
                url = %Redacted(url),
                content_length,
                "FLV download started"
            );
        } else {
            debug!(url = %Redacted(url), "FLV content length not available");
        }

        Ok(response)
    }

    /// Create an FLV decoder stream from any async reader
    #[inline]
    fn create_decoder_stream<R>(&self, reader: R) -> BoxMediaStream<FlvData, FlvDownloadError>
    where
        R: tokio::io::AsyncRead + Send + 'static,
    {
        // FlvDecoderStream reads straight into its own read buffer of this
        // size, and BytesStreamReader already hands out whole network chunks,
        // so a BufReader in between would only copy every byte a second time.
        let buffer_size = self.config.buffer_size.max(64 * 1024);

        let flv_stream = FlvDecoderStream::with_capacity(Box::pin(reader), buffer_size);
        flv_stream
            .map(|result| match result {
                Ok(data) => Ok(data),
                Err(err) => Err(FlvDownloadError::Decoder(err)),
            })
            .boxed()
    }

    async fn download_url_with_events(
        &self,
        url: Url,
        token: CancellationToken,
        events: Option<EventSink>,
    ) -> Result<
        (
            BoxMediaStream<FlvData, FlvDownloadError>,
            JoinHandle<DownloadTerminal>,
        ),
        DownloadError,
    > {
        // The request and the content probe both wait on the network, so both
        // race cancellation: a server that sends headers and then stalls must
        // not hold a cancel until the read timeout.
        let (mut byte_stream, first_chunk) = tokio::select! {
            _ = token.cancelled() => {
                info!(url = %Redacted(&url), "Download cancelled");
                return Err(DownloadError::Cancelled);
            }
            opened = self.open_stream(&url, &events) => opened?,
        };
        let (tx, rx) = mpsc::channel(2);
        let mut progress = ProgressMeter {
            events: events.clone(),
            resource_url: Arc::from(url.as_str()),
            min_bytes: self.config.progress_emit_min_bytes,
            min_interval: self.config.progress_emit_min_interval,
            total: 0,
            pending: 0,
            last_emit: Instant::now(),
        };
        let stream_token = token.clone();
        let reader_handle = tokio::spawn(async move {
            progress.record(first_chunk.len());
            if let Err(terminal) = forward(&tx, Ok(first_chunk), &stream_token).await {
                progress.flush();
                return terminal;
            }

            loop {
                tokio::select! {
                    _ = stream_token.cancelled() => {
                        debug!("FLV download stream cancelled");
                        progress.flush();
                        return DownloadTerminal::Cancelled;
                    }
                    data = byte_stream.next() => {
                        let Some(item) = data else {
                            progress.finish();
                            return DownloadTerminal::EndOfInput;
                        };
                        match &item {
                            Ok(bytes) => progress.record(bytes.len()),
                            Err(_) => progress.flush(),
                        }
                        // A body error ends the resource: flush buffered byte
                        // progress, forward the error to the decoder, and
                        // surface a terminal pipeline error without emitting
                        // ResourceFinished.
                        if let Err(err) = &item {
                            let reason: Arc<str> =
                                Arc::from(crate::redact::redact_diagnostic(err));
                            // The body error is the terminal state whether or
                            // not a consumer is still there to receive it.
                            if forward(&tx, item, &stream_token).await.is_err() {
                                debug!("FLV body error not delivered: the consumer stopped reading");
                            }
                            return DownloadTerminal::PipelineError(reason);
                        }
                        if let Err(terminal) = forward(&tx, item, &stream_token).await {
                            progress.flush();
                            return terminal;
                        }
                    }
                }
            }
        });

        let stream = ReceiverStream::new(rx);
        let reader = BytesStreamReader::new(stream.boxed());
        Ok((self.create_decoder_stream(reader), reader_handle))
    }

    /// Send the request and read enough of the body to tell FLV from an
    /// error page. Returns the rest of the body and the bytes already read.
    async fn open_stream(
        &self,
        url: &Url,
        events: &Option<EventSink>,
    ) -> Result<(BoxStream<'static, reqwest::Result<Bytes>>, Bytes), DownloadError> {
        let response = self.start_download_request(url).await?;
        emit_event(
            events,
            DownloadEvent::ResourceStarted {
                resource: ResourceId::FlvStream {
                    url: Arc::from(url.as_str()),
                },
                display_url: Arc::from(Redacted(url).to_string()),
                content_length: response.content_length(),
            },
        );
        let mut byte_stream = response.bytes_stream().boxed();

        // A server may flush the first bytes in tiny chunks, so collect a
        // whole tag header's worth before judging the content.
        let mut probe = BytesMut::new();
        while probe.len() < PROBE_LEN {
            match byte_stream.next().await {
                Some(Ok(chunk)) if probe.is_empty() && chunk.len() >= PROBE_LEN => {
                    // Common case: the first chunk suffices, so no copy.
                    probe_flv_content(url, &chunk)?;
                    return Ok((byte_stream, chunk));
                }
                Some(Ok(chunk)) => probe.extend_from_slice(&chunk),
                Some(Err(e)) => return Err(DownloadError::from(e)),
                None => break,
            }
        }
        let probe = probe.freeze();
        probe_flv_content(url, &probe)?;
        Ok((byte_stream, probe))
    }

    /// Starts a single-source FLV download session for `request.url`.
    ///
    /// Multi-source selection (`request.sources`) is handled by
    /// [`crate::MesioDownloader`], and `request.cache` is unused for FLV.
    pub async fn start_session(
        &self,
        request: DownloadRequest,
    ) -> Result<DownloadSession<FlvData>, DownloadError> {
        let token = request.cancel.unwrap_or_default();
        let stream_token = token.child_token();
        let (events, event_stream) = EventSink::channel(256);
        events.emit(DownloadEvent::Started {
            protocol: Protocol::Flv,
            url: Arc::from(request.url.as_str()),
        });

        let (stream, reader_handle) = self
            .download_url_with_events(request.url, stream_token.clone(), Some(events.clone()))
            .await?;
        let stream = stream.map(|item| item.map_err(DownloadError::from)).boxed();

        // The read timeout only sees bytes: a source that trickles bytes (or
        // repeats a header) without producing tags keeps it alive forever.
        // The watchdog fails the session once no media tag arrives for the
        // configured window.
        let stream: BoxMediaStream<FlvData, DownloadError> = match self.config.media_stall_timeout {
            Some(timeout) if !timeout.is_zero() => Box::pin(StallWatchdog::new(
                stream,
                timeout,
                |data: &FlvData| matches!(data, FlvData::Tag(tag) if tag.is_video_tag() || tag.is_audio_tag()),
            )),
            _ => stream,
        };
        let stream: BoxMediaStream<FlvData, DownloadError> =
            Box::pin(CancelOnDropStream::new(stream, stream_token.clone()));

        Ok(DownloadSession {
            items: stream,
            events: event_stream,
            handle: crate::DownloadHandle::new(
                stream_token,
                None,
                events.dropped_counter(),
                Some(reader_handle),
            ),
        })
    }
}

/// Bytes read before judging the content: one FLV tag header, which also
/// covers the 9-byte file header plus the first PreviousTagSize.
const PROBE_LEN: usize = flv::framing::TAG_HEADER_SIZE;

/// Accept a body that starts with the FLV signature, or with a plausible tag
/// header (a CDN joining mid-stream). The tag check includes the reserved bits
/// and StreamID, so text such as "Invalid token" is not mistaken for a tag.
fn probe_flv_content(url: &Url, probe: &[u8]) -> Result<(), DownloadError> {
    const FLV_SIGNATURE: &[u8; 3] = b"FLV";
    if probe.is_empty() {
        warn!(url = %Redacted(url), "Empty FLV response");
        return Err(DownloadError::InvalidContent {
            protocol: "flv",
            reason: "Empty response received".to_string(),
        });
    }
    let is_header = probe.starts_with(FLV_SIGNATURE);
    let is_tag = probe
        .get(..flv::framing::TAG_HEADER_SIZE)
        .and_then(|header| <&[u8; flv::framing::TAG_HEADER_SIZE]>::try_from(header).ok())
        .is_some_and(flv::framing::is_plausible_tag_header);
    if is_header || is_tag {
        debug!(url = %Redacted(url), is_header, "FLV content validated, starting stream");
        return Ok(());
    }

    let is_text = probe
        .iter()
        .take(64)
        .all(|&b| b.is_ascii_alphanumeric() || b.is_ascii_whitespace() || b.is_ascii_punctuation());
    warn!(
        url = %Redacted(url),
        inspected_bytes = probe.len().min(128),
        first_byte = format!("0x{:02X}", probe[0]),
        is_text,
        "Invalid FLV content: expected FLV signature or valid tag header"
    );
    Err(DownloadError::InvalidContent {
        protocol: "flv",
        reason: format!(
            "Invalid FLV content: expected FLV signature or valid tag header: 0x{:02X}",
            probe[0]
        ),
    })
}

/// Byte accounting for one FLV stream, emitting `Progress` at most once per
/// `min_bytes` or `min_interval` (either being zero disables throttling).
struct ProgressMeter {
    events: Option<EventSink>,
    resource_url: Arc<str>,
    min_bytes: u64,
    min_interval: Duration,
    total: u64,
    pending: u64,
    last_emit: Instant,
}

impl ProgressMeter {
    fn resource(&self) -> ResourceId {
        ResourceId::FlvStream {
            url: Arc::clone(&self.resource_url),
        }
    }

    fn record(&mut self, len: usize) {
        self.total += len as u64;
        self.pending += len as u64;
        if self.min_bytes == 0
            || self.min_interval.is_zero()
            || self.pending >= self.min_bytes
            || self.last_emit.elapsed() >= self.min_interval
        {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.pending == 0 {
            return;
        }
        emit_event(
            &self.events,
            DownloadEvent::Progress {
                resource: self.resource(),
                bytes_delta: self.pending,
                bytes_total: self.total,
            },
        );
        self.pending = 0;
        self.last_emit = Instant::now();
    }

    /// Flush the remainder and report the stream as fully received.
    fn finish(mut self) {
        self.flush();
        emit_event(
            &self.events,
            DownloadEvent::ResourceFinished {
                resource: self.resource(),
                bytes: self.total,
                from_cache: false,
            },
        );
    }
}

/// Hands `item` to the decoder. The channel stays full while the consumer is
/// not reading, so the wait races cancellation: a cancelled session ends its
/// reader even when nothing drains the stream.
async fn forward<T>(
    tx: &mpsc::Sender<T>,
    item: T,
    token: &CancellationToken,
) -> Result<(), DownloadTerminal> {
    tokio::select! {
        _ = token.cancelled() => Err(DownloadTerminal::Cancelled),
        sent = tx.send(item) => sent.map_err(|_| {
            if token.is_cancelled() {
                DownloadTerminal::Cancelled
            } else {
                DownloadTerminal::DownstreamClosed
            }
        }),
    }
}

fn emit_event(events: &Option<EventSink>, event: DownloadEvent) {
    if let Some(events) = events {
        events.emit(event);
    }
}

impl MediaEngine for FlvDownloader {
    type Item = FlvData;

    async fn start(
        &self,
        mut request: DownloadRequest,
    ) -> Result<DownloadSession<Self::Item>, DownloadError> {
        if matches!(request.protocol, ProtocolSelection::Auto) {
            request.protocol = ProtocolSelection::Flv;
        }
        self.start_session(request).await
    }
}

/// The downloader settings FLV connects with.
///
/// An FLV recording is one long-lived response, so HTTP/2 multiplexing gains
/// nothing, while a connection-level GOAWAY from a CDN recycling its HTTP/2
/// connections would cut the recording. `Auto` therefore means HTTP/1.1 here;
/// an explicit HTTP/2 preference is honoured.
pub(crate) fn connection_config(base: &crate::DownloaderConfig) -> crate::DownloaderConfig {
    let mut base = base.clone();
    if base.http_version == HttpVersionPreference::Auto {
        base.http_version = HttpVersionPreference::Http1Only;
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flv_connects_over_http1_unless_http2_is_asked_for() {
        let with = |http_version| crate::DownloaderConfig {
            http_version,
            ..crate::DownloaderConfig::default()
        };
        assert_eq!(
            connection_config(&with(HttpVersionPreference::Auto)).http_version,
            HttpVersionPreference::Http1Only
        );
        assert_eq!(
            connection_config(&with(HttpVersionPreference::Http2Only)).http_version,
            HttpVersionPreference::Http2Only
        );
        assert_eq!(
            connection_config(&with(HttpVersionPreference::Http1Only)).http_version,
            HttpVersionPreference::Http1Only
        );
    }

    fn progress(event: &DownloadEvent) -> Option<(u64, u64)> {
        match event {
            DownloadEvent::Progress {
                bytes_delta,
                bytes_total,
                ..
            } => Some((*bytes_delta, *bytes_total)),
            _ => None,
        }
    }

    #[tokio::test]
    async fn throttled_progress_batches_bytes_and_flushes_the_rest_on_finish() {
        let (sink, events) = EventSink::channel(16);
        let mut meter = ProgressMeter {
            events: Some(sink),
            resource_url: Arc::from("https://cdn.example.com/live.flv"),
            min_bytes: 10,
            min_interval: Duration::from_secs(3600),
            total: 0,
            pending: 0,
            last_emit: Instant::now(),
        };

        meter.record(4);
        meter.record(7);
        meter.record(3);
        meter.finish();

        let events: Vec<_> = events.collect().await;
        let progress: Vec<_> = events.iter().filter_map(progress).collect();
        assert_eq!(progress, [(11, 11), (3, 14)]);
        assert!(matches!(
            events.last(),
            Some(DownloadEvent::ResourceFinished {
                bytes: 14,
                from_cache: false,
                ..
            })
        ));
    }
}
