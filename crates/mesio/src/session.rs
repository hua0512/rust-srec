use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;
use std::time::Instant;

use futures::{FutureExt, Stream, StreamExt};
use hls::HlsData;
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use url::Url;

use crate::dash::{DashConfig, DashDownloader, DashSelectionConfig, MediaTrack};
use crate::downloader::ClientPool;
use crate::flv::flv_downloader::connection_config as flv_connection_config;
use crate::flv::{FlvConfig, FlvDownloader};
use crate::hls::config::HlsVariantSelectionPolicy;
use crate::hls::{HlsConfig, HlsDownloader, HlsSourceRefresh};
use crate::rate_limit::RateLimiter;
use crate::segment_engine::assembler::GapSkipReason;
use crate::segment_engine::metrics::MetricsSnapshot;
use crate::segment_engine::metrics::PerformanceMetrics;
use crate::source::{ContentSource, SourceManager};
use crate::{BoxMediaStream, DownloadError};

pub use crate::segment_engine::identity::{ByteRangeKey, SegmentKey, SegmentKind};

pub type DownloadEventStream = Pin<Box<dyn Stream<Item = DownloadEvent> + Send + 'static>>;

/// Resolved streaming protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// FLV protocol.
    Flv,
    /// HLS protocol.
    Hls,
    /// MPEG-DASH protocol.
    Dash,
}

#[derive(Clone)]
pub struct DownloadRequest {
    pub url: Url,
    pub protocol: ProtocolSelection,
    pub sources: Vec<ContentSource>,
    pub cancel: Option<CancellationToken>,
}

impl DownloadRequest {
    pub fn new(url: Url) -> Self {
        Self {
            url,
            protocol: ProtocolSelection::Auto,
            sources: Vec::new(),
            cancel: None,
        }
    }

    pub fn from_url(url: &str) -> Result<Self, DownloadError> {
        let url = Url::parse(url).map_err(|e| DownloadError::invalid_url(url, e.to_string()))?;
        Ok(Self::new(url))
    }

    pub fn with_protocol(mut self, protocol: ProtocolSelection) -> Self {
        self.protocol = protocol;
        self
    }

    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = Some(cancel);
        self
    }

    pub fn add_source(mut self, source: ContentSource) -> Self {
        self.sources.push(source);
        self
    }
}

#[derive(Debug, Clone, Default)]
pub enum ProtocolSelection {
    #[default]
    Auto,
    Hls(HlsRequestOptions),
    Flv,
    Dash(DashRequestOptions),
}

#[derive(Debug, Clone, Default)]
pub struct HlsRequestOptions {
    pub variant_selection_policy: Option<HlsVariantSelectionPolicy>,
    /// Replaces the source URL before it expires, without ending the session.
    pub source_refresh: Option<HlsSourceRefresh>,
}

#[derive(Debug, Clone, Default)]
pub struct DashRequestOptions {
    /// Replaces the configured Representation selection for this request.
    pub selection: Option<DashSelectionConfig>,
}

pub struct DownloadSession<T> {
    pub items: BoxMediaStream<T, DownloadError>,
    pub events: DownloadEventStream,
    pub handle: DownloadHandle,
}

/// How a download session ended, reported by [`DownloadHandle::join`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadTerminal {
    /// The source declared the end: HLS `#EXT-X-ENDLIST`, or a static or
    /// ended DASH presentation.
    AuthoritativeEnd,
    /// The FLV connection closed without an error. FLV has no end marker, so
    /// this is how a finished FLV stream ends; HLS and DASH never report it.
    EndOfInput,
    /// The session was cancelled through its handle or its cancellation
    /// token. Dropping `items` also cancels a session started without
    /// failover sources, so such a session can report this after the drop.
    Cancelled,
    /// Output could not be delivered because the consumer dropped `items`.
    /// A session without failover sources may report [`Self::Cancelled`]
    /// for the same drop; treat both as stopped by the caller.
    DownstreamClosed,
    /// An engine task failed after the session started; the reason is also
    /// the last error on `items` when one could be delivered.
    PipelineError(Arc<str>),
}

pub enum DownloaderSession {
    Flv(DownloadSession<flv::data::FlvData>),
    Hls(DownloadSession<hls::HlsData>),
    /// DASH output uses the HLS fMP4 item type; the variant keeps the
    /// protocol visible to consumers.
    Dash(DownloadSession<hls::HlsData>),
}

impl DownloaderSession {
    pub fn protocol(&self) -> Protocol {
        match self {
            Self::Flv(_) => Protocol::Flv,
            Self::Hls(_) => Protocol::Hls,
            Self::Dash(_) => Protocol::Dash,
        }
    }

    pub fn into_hls(self) -> Result<DownloadSession<hls::HlsData>, DownloadError> {
        match self {
            Self::Hls(session) => Ok(session),
            other => Err(other.mismatch("HLS")),
        }
    }

    pub fn into_dash(self) -> Result<DownloadSession<hls::HlsData>, DownloadError> {
        match self {
            Self::Dash(session) => Ok(session),
            other => Err(other.mismatch("DASH")),
        }
    }

    pub fn into_flv(self) -> Result<DownloadSession<flv::data::FlvData>, DownloadError> {
        match self {
            Self::Flv(session) => Ok(session),
            other => Err(other.mismatch("FLV")),
        }
    }

    fn mismatch(&self, expected: &str) -> DownloadError {
        let actual = match self {
            Self::Flv(_) => "FLV",
            Self::Hls(_) => "HLS",
            Self::Dash(_) => "DASH",
        };
        DownloadError::UnsupportedProtocol {
            protocol: format!("expected {expected} session, got {actual}"),
        }
    }
}

type SharedLifecycle = futures::future::Shared<
    Pin<Box<dyn Future<Output = Result<DownloadTerminal, Arc<str>>> + Send>>,
>;

fn share_lifecycle(lifecycle: JoinHandle<DownloadTerminal>) -> SharedLifecycle {
    let fut: Pin<Box<dyn Future<Output = Result<DownloadTerminal, Arc<str>>> + Send>> =
        Box::pin(async move {
            lifecycle.await.map_err(|e| {
                Arc::from(format!(
                    "download lifecycle task failed: {}",
                    crate::redact::redact_diagnostic(&e)
                ))
            })
        });
    fut.shared()
}

#[derive(Clone)]
pub struct DownloadHandle {
    cancel: CancellationToken,
    metrics: Arc<Mutex<Option<Arc<PerformanceMetrics>>>>,
    dropped_events: Arc<AtomicU64>,
    lifecycle: SharedLifecycle,
}

impl DownloadHandle {
    pub(crate) fn new(
        cancel: CancellationToken,
        metrics: Option<Arc<PerformanceMetrics>>,
        dropped_events: Arc<AtomicU64>,
        lifecycle: JoinHandle<DownloadTerminal>,
    ) -> Self {
        Self {
            cancel,
            metrics: Arc::new(Mutex::new(metrics)),
            dropped_events,
            lifecycle: share_lifecycle(lifecycle),
        }
    }

    pub(crate) fn new_with_metrics_slot(
        cancel: CancellationToken,
        metrics: Arc<Mutex<Option<Arc<PerformanceMetrics>>>>,
        dropped_events: Arc<AtomicU64>,
        lifecycle: JoinHandle<DownloadTerminal>,
    ) -> Self {
        Self {
            cancel,
            metrics,
            dropped_events,
            lifecycle: share_lifecycle(lifecycle),
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn metrics(&self) -> Option<MetricsSnapshot> {
        self.metrics
            .lock()
            .as_ref()
            .map(|metrics| metrics.snapshot())
    }

    pub(crate) fn metrics_source(&self) -> Option<Arc<PerformanceMetrics>> {
        self.metrics.lock().clone()
    }

    pub fn dropped_events(&self) -> u64 {
        self.dropped_events.load(Ordering::Relaxed)
    }

    /// Waits for the session's background lifecycle task to finish and returns
    /// how the session ended.
    ///
    /// Safe to call repeatedly or from cloned handles: every call observes the
    /// same result, and dropping an in-progress `join()` future (for example on
    /// timeout) leaves the underlying lifecycle intact for later calls. Fails
    /// with `DownloadError::Internal` only if the lifecycle task panicked.
    pub async fn join(&self) -> Result<DownloadTerminal, DownloadError> {
        self.lifecycle
            .clone()
            .await
            .map_err(|reason| DownloadError::Internal {
                reason: reason.to_string(),
            })
    }

    /// Waits for the session's lifecycle task to finish within `grace`.
    ///
    /// If the session has not already been cancelled and is still running after
    /// `grace`, cancels it and waits up to `grace` more. Fails with
    /// `DownloadError::Timeout` if the lifecycle does not finish in time.
    pub async fn settle_within(&self, grace: Duration) -> Result<DownloadTerminal, DownloadError> {
        let already_cancelled = self.is_cancelled();
        match tokio::time::timeout(grace, self.join()).await {
            Ok(result) => result,
            Err(_) if !already_cancelled => {
                self.cancel();
                tokio::time::timeout(grace, self.join())
                    .await
                    .map_err(|_| DownloadError::Timeout {
                        reason: format!(
                            "download session did not finish within {}ms after cancellation",
                            grace.as_millis()
                        ),
                    })?
            }
            Err(_) => Err(DownloadError::Timeout {
                reason: format!(
                    "download session did not finish within {}ms",
                    grace.as_millis()
                ),
            }),
        }
    }
}

#[derive(Debug, Clone)]
pub enum DownloadEvent {
    Started {
        protocol: Protocol,
        url: Arc<str>,
    },
    SourceSelected {
        url: Arc<str>,
        priority: u8,
        attempt: u32,
    },
    ResourceStarted {
        resource: ResourceId,
        display_url: Arc<str>,
        content_length: Option<u64>,
    },
    Progress {
        resource: ResourceId,
        bytes_delta: u64,
        bytes_total: u64,
    },
    ResourceFinished {
        resource: ResourceId,
        bytes: u64,
    },
    RetryScheduled {
        resource: Option<ResourceId>,
        attempt: u32,
        delay: Duration,
        reason: Arc<str>,
    },
    GapSkipped {
        from_sequence: u64,
        to_sequence: u64,
        reason: GapSkipReason,
    },
    SegmentTimeout {
        sequence_number: u64,
        waited: Duration,
    },
    PlaylistRefreshed {
        media_sequence_base: u64,
        target_duration: f64,
    },
    /// A track of a separately delivered stream (DASH audio) fell behind;
    /// output stopped waiting for it, and its late data is dropped.
    TrackStalled {
        track: MediaTrack,
        waited: Duration,
    },
    /// A track stopped contributing to the output for the rest of the
    /// session; recording continues with the remaining track.
    TrackDropped {
        track: MediaTrack,
        reason: Arc<str>,
    },
    Lagged {
        dropped: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ResourceId {
    HlsPlaylist { url: Arc<str> },
    HlsSegment { key: SegmentKey },
    HlsKey { uri: Arc<str> },
    FlvStream { url: Arc<str> },
    DashManifest { url: Arc<str> },
    DashSegment { track: MediaTrack, key: SegmentKey },
}

#[derive(Clone)]
pub(crate) struct EventSink {
    tx: mpsc::Sender<DownloadEvent>,
    dropped: Arc<AtomicU64>,
    unreported_dropped: Arc<AtomicU64>,
}

impl EventSink {
    pub(crate) fn channel(capacity: usize) -> (Self, DownloadEventStream) {
        Self::channel_counting_into(capacity, Arc::new(AtomicU64::new(0)))
    }

    /// A channel whose drops add to an existing counter, so a sink that
    /// re-emits another session's events reports one combined total.
    pub(crate) fn channel_counting_into(
        capacity: usize,
        dropped: Arc<AtomicU64>,
    ) -> (Self, DownloadEventStream) {
        let (tx, rx) = mpsc::channel(capacity.max(1));
        let unreported_dropped = Arc::new(AtomicU64::new(0));
        (
            Self {
                tx,
                dropped,
                unreported_dropped,
            },
            Box::pin(ReceiverStream::new(rx)),
        )
    }

    pub(crate) fn emit(&self, event: DownloadEvent) {
        if !matches!(event, DownloadEvent::Lagged { .. }) {
            let dropped = self.unreported_dropped.swap(0, Ordering::Relaxed);
            if dropped > 0 && self.tx.try_send(DownloadEvent::Lagged { dropped }).is_err() {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                self.unreported_dropped
                    .fetch_add(dropped.saturating_add(1), Ordering::Relaxed);
            }
        }

        if self.tx.try_send(event).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            self.unreported_dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn dropped_counter(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.dropped)
    }
}

pub(crate) trait MediaEngine: Send + Sync + 'static {
    type Item: Send + 'static;

    fn start(
        &self,
        request: DownloadRequest,
    ) -> impl Future<Output = Result<DownloadSession<Self::Item>, DownloadError>> + Send;
}

/// Per-protocol settings for [`MesioDownloader`]. A session is cancelled
/// through its request's `cancel` token or its [`DownloadHandle`].
#[derive(Debug, Clone, Default)]
pub struct MesioConfig {
    pub flv: FlvConfig,
    pub hls: HlsConfig,
    pub dash: DashConfig,
}

impl MesioConfig {
    /// Apply a shared [`crate::drm::DrmConfig`] to both HLS and DASH.
    pub fn with_drm(mut self, drm: crate::drm::DrmConfig) -> Self {
        self.hls.drm = drm.clone();
        self.dash.drm = drm;
        self
    }
}

#[derive(Default)]
struct CachedClientPools {
    flv: Option<Arc<ClientPool>>,
    hls: Option<Arc<ClientPool>>,
    dash: Option<Arc<ClientPool>>,
}

pub struct MesioDownloader {
    config: MesioConfig,
    rate_limiter: Arc<RateLimiter>,
    clients: Mutex<CachedClientPools>,
}

impl MesioDownloader {
    pub fn new(config: MesioConfig) -> Self {
        Self {
            config,
            rate_limiter: Arc::new(RateLimiter::default()),
            clients: Mutex::new(CachedClientPools::default()),
        }
    }

    fn hls_clients(&self) -> Result<Arc<ClientPool>, DownloadError> {
        let mut cached = self.clients.lock();
        if let Some(pool) = &cached.hls {
            return Ok(Arc::clone(pool));
        }
        let pool = Arc::new(ClientPool::with_rate_limiter(
            &self.config.hls.base,
            Arc::clone(&self.rate_limiter),
        )?);
        cached.hls = Some(Arc::clone(&pool));
        Ok(pool)
    }

    fn dash_clients(&self) -> Result<Arc<ClientPool>, DownloadError> {
        let mut cached = self.clients.lock();
        if let Some(pool) = &cached.dash {
            return Ok(Arc::clone(pool));
        }
        let pool = Arc::new(ClientPool::with_rate_limiter(
            &self.config.dash.base,
            Arc::clone(&self.rate_limiter),
        )?);
        cached.dash = Some(Arc::clone(&pool));
        Ok(pool)
    }

    fn flv_clients(&self) -> Result<Arc<ClientPool>, DownloadError> {
        let mut cached = self.clients.lock();
        if let Some(pool) = &cached.flv {
            return Ok(Arc::clone(pool));
        }
        let pool = Arc::new(ClientPool::with_rate_limiter(
            &flv_connection_config(&self.config.flv.base),
            Arc::clone(&self.rate_limiter),
        )?);
        cached.flv = Some(Arc::clone(&pool));
        Ok(pool)
    }

    pub fn detect_protocol(url: &str) -> Result<Protocol, DownloadError> {
        let url = Url::parse(url).map_err(|e| {
            DownloadError::invalid_url(url, format!("protocol detection failed: {e}"))
        })?;

        let path = url.path().to_lowercase();
        // Checked first: an MPD URL can carry `manifest` or `playlist` in its
        // query or path, which the HLS heuristics below would claim.
        if path.ends_with(".mpd") {
            return Ok(Protocol::Dash);
        }

        if path.ends_with(".m3u8") || path.ends_with(".m3u") || path.contains("playlist") {
            return Ok(Protocol::Hls);
        }

        if path.ends_with(".flv") || path.ends_with(".xs") {
            return Ok(Protocol::Flv);
        }

        if let Some(query) = url.query() {
            let query = query.to_lowercase();
            if query.contains("playlist") || query.contains("manifest") || query.contains("hls") {
                return Ok(Protocol::Hls);
            }
        }

        if matches!(url.scheme(), "rtmp" | "rtmps" | "rtsp") {
            return Ok(Protocol::Flv);
        }

        Err(DownloadError::ProtocolDetectionFailed {
            url: crate::redact::redact_url(&url).to_string(),
        })
    }

    pub async fn start(
        &self,
        request: DownloadRequest,
    ) -> Result<DownloaderSession, DownloadError> {
        let protocol = match &request.protocol {
            ProtocolSelection::Auto => Self::detect_protocol(request.url.as_str())?,
            ProtocolSelection::Hls(_) => Protocol::Hls,
            ProtocolSelection::Flv => Protocol::Flv,
            ProtocolSelection::Dash(_) => Protocol::Dash,
        };

        match protocol {
            Protocol::Hls => Ok(DownloaderSession::Hls(self.start_hls(request).await?)),
            Protocol::Flv => Ok(DownloaderSession::Flv(self.start_flv(request).await?)),
            Protocol::Dash => Ok(DownloaderSession::Dash(self.start_dash(request).await?)),
        }
    }

    pub async fn start_hls(
        &self,
        mut request: DownloadRequest,
    ) -> Result<DownloadSession<hls::HlsData>, DownloadError> {
        if matches!(request.protocol, ProtocolSelection::Auto) {
            request.protocol = ProtocolSelection::Hls(Default::default());
        }
        self.config.hls.validate()?;
        let clients = self.hls_clients()?;
        if request.sources.is_empty() {
            let downloader = HlsDownloader::with_clients(self.config.hls.clone(), clients)?;
            return downloader.start(request).await;
        }
        let config = self.config.hls.clone();
        let event_capacity = (config.scheduler.download_concurrency.max(1) * 64).max(256);
        self.start_with_sources(request, "HLS", event_capacity, move || {
            HlsDownloader::with_clients(config.clone(), Arc::clone(&clients))
        })
    }

    /// Starts a DASH session, failing over between `request.sources` when
    /// any are given.
    pub async fn start_dash(
        &self,
        mut request: DownloadRequest,
    ) -> Result<DownloadSession<hls::HlsData>, DownloadError> {
        if matches!(request.protocol, ProtocolSelection::Auto) {
            request.protocol = ProtocolSelection::Dash(Default::default());
        }
        let mut config = self.config.dash.clone();
        if let ProtocolSelection::Dash(options) = &request.protocol
            && let Some(selection) = &options.selection
        {
            config.selection = selection.clone();
        }
        config.validate()?;
        let clients = self.dash_clients()?;
        if request.sources.is_empty() {
            let downloader = DashDownloader::with_clients(config, clients)?;
            return downloader.start(request).await;
        }
        let event_capacity = (config.scheduler.download_concurrency.max(1) * 128).max(256);
        self.start_with_sources(request, "DASH", event_capacity, move || {
            DashDownloader::with_clients(config.clone(), Arc::clone(&clients))
        })
    }

    /// Starts an FLV session, trying `request.sources` in priority order when
    /// supplied so startup failures (such as HTTP 403 on an initial URL) fail
    /// over to the next candidate source.
    pub async fn start_flv(
        &self,
        mut request: DownloadRequest,
    ) -> Result<DownloadSession<flv::data::FlvData>, DownloadError> {
        if matches!(request.protocol, ProtocolSelection::Auto) {
            request.protocol = ProtocolSelection::Flv;
        }
        self.config.flv.validate()?;
        let clients = self.flv_clients()?;
        let downloader = FlvDownloader::with_clients(self.config.flv.clone(), clients)?;

        if request.sources.is_empty() {
            return downloader.start(request).await;
        }

        let mut manager = SourceManager::new();
        for source in request.sources.iter().cloned() {
            manager.add_source(source);
        }

        let mut attempted = HashSet::new();
        let mut last_error: Option<DownloadError> = None;
        let mut attempt = 0_u32;

        loop {
            if request
                .cancel
                .as_ref()
                .is_some_and(CancellationToken::is_cancelled)
            {
                return Err(DownloadError::Cancelled);
            }

            let selected = match select_source_attempt(&mut manager, &attempted)? {
                Some(source) => source,
                None => {
                    return Err(last_error.unwrap_or_else(|| {
                        DownloadError::source_exhausted("no healthy download sources are available")
                    }));
                }
            };
            attempted.insert(selected.original_url.clone());
            attempt = attempt.saturating_add(1);

            let mut attempt_request = request.clone();
            attempt_request.url = selected.url.clone();
            attempt_request.sources.clear();

            let started_at = Instant::now();
            match downloader.start(attempt_request).await {
                Ok(session) => return wrap_flv_source_session(session, selected, attempt),
                Err(DownloadError::Cancelled) => return Err(DownloadError::Cancelled),
                Err(err) => {
                    warn!(
                        url = %crate::redact::redact_url_for_log(&selected.original_url),
                        label = selected.label.as_deref().unwrap_or(""),
                        priority = selected.priority,
                        attempt,
                        error = %err,
                        "FLV source failed to start; trying next source if available"
                    );
                    manager.record_failure(&selected.original_url, &err, started_at.elapsed());
                    last_error = Some(err);
                }
            }
        }
    }

    /// A session that tries `request.sources` in turn, starting a fresh
    /// engine from `make_engine` per attempt. `request.protocol` is already
    /// resolved from `Auto`; `name` names the protocol in diagnostics.
    fn start_with_sources<E, F>(
        &self,
        request: DownloadRequest,
        name: &'static str,
        event_capacity: usize,
        make_engine: F,
    ) -> Result<DownloadSession<hls::HlsData>, DownloadError>
    where
        E: MediaEngine<Item = HlsData>,
        F: Fn() -> Result<E, DownloadError> + Send + 'static,
    {
        let parent_token = request.cancel.clone().unwrap_or_default();
        let session_token = parent_token.child_token();
        let (events, event_stream) = EventSink::channel(event_capacity);
        let dropped_counter = events.dropped_counter();
        let (item_tx, item_rx) = mpsc::channel(32);
        let active_metrics = Arc::new(Mutex::new(None));
        let lifecycle_token = session_token.clone();
        let events_for_task = events.clone();
        let metrics_for_task = Arc::clone(&active_metrics);

        let lifecycle = tokio::spawn(async move {
            run_source_failover(
                name,
                make_engine,
                request,
                lifecycle_token,
                events_for_task,
                item_tx,
                metrics_for_task,
            )
            .await
        });

        let stream: BoxMediaStream<HlsData, DownloadError> = Box::pin(SessionCancelOnDropStream {
            inner: ReceiverStream::new(item_rx),
            token: session_token.clone(),
        });

        let handle = DownloadHandle::new_with_metrics_slot(
            session_token,
            active_metrics,
            dropped_counter,
            lifecycle,
        );

        Ok(DownloadSession {
            items: stream,
            events: event_stream,
            handle,
        })
    }
}

struct SelectedSource {
    url: Url,
    original_url: String,
    priority: u8,
    label: Option<String>,
}

/// How one attempt against a source ended.
enum AttemptEnd {
    /// The session is over.
    Finished(DownloadTerminal),
    /// The engine could not start a session for the source.
    NotStarted(DownloadError),
    /// The session failed after it started.
    Failed(DownloadError),
}

/// What the attempts of one failover session share.
struct Failover {
    name: &'static str,
    token: CancellationToken,
    events: EventSink,
    item_tx: mpsc::Sender<Result<HlsData, DownloadError>>,
    active_metrics: Arc<Mutex<Option<Arc<PerformanceMetrics>>>>,
    manager: SourceManager,
    /// Sources tried since media was last delivered.
    attempted: HashSet<String>,
    delivered_media: bool,
}

impl Failover {
    /// Delivers `error` as the stream's terminal item and ends the session
    /// with `reason`.
    async fn fail(&self, error: DownloadError, reason: String) -> DownloadTerminal {
        if deliver(&self.item_tx, Err(error), &self.token).await == Delivery::Cancelled {
            return DownloadTerminal::Cancelled;
        }
        DownloadTerminal::PipelineError(Arc::from(reason))
    }

    /// Runs one attempt of `request` on `downloader` against `selected`
    /// until its stream ends or fails, delivering its items.
    async fn attempt<E>(
        &mut self,
        downloader: E,
        request: DownloadRequest,
        selected: &SelectedSource,
    ) -> AttemptEnd
    where
        E: MediaEngine<Item = HlsData>,
    {
        let name = self.name;
        let started_at = Instant::now();
        let session = match downloader.start(request).await {
            Ok(session) => session,
            Err(err) => {
                self.manager
                    .record_failure(&selected.original_url, &err, started_at.elapsed());
                return AttemptEnd::NotStarted(err);
            }
        };

        *self.active_metrics.lock() = session.handle.metrics_source();
        let event_task = tokio::spawn(forward_event_stream(session.events, self.events.clone()));
        let mut items = session.items;
        let handle = session.handle;
        let mut terminal = DownloadTerminal::Cancelled;
        let mut failed = None;
        let mut attempt_delivered = false;

        // Items that announce an fMP4 epoch (a structure-change marker and
        // an init) are held and delivered together with the media item that
        // follows, so a cancellation cannot leave a consumer with an
        // announced epoch and no media.
        let mut group: Vec<HlsData> = Vec::new();
        while let Some(item) = items.next().await {
            match item {
                Ok(item) => {
                    if !item.is_end_marker() {
                        if !attempt_delivered {
                            attempt_delivered = true;
                            self.manager
                                .record_success(&selected.original_url, started_at.elapsed());
                            self.attempted.clear();
                            self.attempted.insert(selected.original_url.clone());
                        }
                        self.delivered_media = true;
                    }
                    let announces = matches!(
                        item,
                        HlsData::EndMarker(Some(hls::SplitReason::StreamStructureChange { .. }))
                            | HlsData::M4sData(hls::M4sData::InitSegment(_))
                    );
                    group.push(item);
                    if announces && group.len() < MAX_ANNOUNCEMENT {
                        continue;
                    }
                    let delivery =
                        deliver_group(&self.item_tx, std::mem::take(&mut group), &self.token).await;
                    if delivery != Delivery::Sent {
                        // The item stream and the attempt's engine task both
                        // hold event sinks; the forwarder only finishes once
                        // both are gone.
                        drop(items);
                        handle.cancel();
                        if let Err(error) = handle.join().await {
                            debug!(protocol = name, error = %crate::redact::redact_diagnostic(&error), "attempt failed after downstream closed");
                        }
                        if let Err(error) = event_task.await {
                            warn!(protocol = name, error = %crate::redact::redact_diagnostic(&error), "event forwarding task failed during cancellation");
                        }
                        return AttemptEnd::Finished(match delivery {
                            Delivery::Cancelled => DownloadTerminal::Cancelled,
                            _ => DownloadTerminal::DownstreamClosed,
                        });
                    }
                }
                Err(err) => {
                    failed = Some(err);
                    break;
                }
            }
        }
        if !group.is_empty() {
            debug!(
                protocol = name,
                items = group.len(),
                "attempt ended after announcing media it never delivered"
            );
        }

        drop(items);
        handle.cancel();
        match handle.join().await {
            Ok(joined_terminal) => terminal = joined_terminal,
            Err(err) => failed = Some(err),
        }
        if let Err(error) = event_task.await {
            warn!(protocol = name, error = %crate::redact::redact_diagnostic(&error), "event forwarding task failed");
        }

        let err = match (failed, terminal) {
            (Some(err), _) => err,
            (None, DownloadTerminal::PipelineError(reason)) => DownloadError::Protocol {
                reason: reason.to_string(),
            },
            (None, terminal) => return AttemptEnd::Finished(terminal),
        };
        self.manager
            .record_failure(&selected.original_url, &err, started_at.elapsed());
        AttemptEnd::Failed(err)
    }
}

/// Runs attempts against the request's sources until one ends the stream,
/// the consumer goes away, or every source has failed. Items of successive
/// attempts are separated by a discontinuity marker once media was delivered.
///
/// A session whose consumer dropped the item stream ends with
/// [`DownloadTerminal::DownstreamClosed`], wherever the task observed it.
/// The drop also cancels the token, but it closes the channel first, so a
/// cancellation seen while the channel is closed came from the consumer.
#[allow(clippy::too_many_arguments)]
async fn run_source_failover<E, F>(
    name: &'static str,
    make_engine: F,
    request: DownloadRequest,
    token: CancellationToken,
    events: EventSink,
    item_tx: mpsc::Sender<Result<HlsData, DownloadError>>,
    active_metrics: Arc<Mutex<Option<Arc<PerformanceMetrics>>>>,
) -> DownloadTerminal
where
    E: MediaEngine<Item = HlsData>,
    F: Fn() -> Result<E, DownloadError>,
{
    let mut manager = SourceManager::new();
    for source in request.sources.iter().cloned() {
        manager.add_source(source);
    }
    let mut failover = Failover {
        name,
        token,
        events,
        item_tx,
        active_metrics,
        manager,
        attempted: HashSet::new(),
        delivered_media: false,
    };
    match run_attempts(&mut failover, make_engine, request).await {
        DownloadTerminal::Cancelled if failover.item_tx.is_closed() => {
            DownloadTerminal::DownstreamClosed
        }
        terminal => terminal,
    }
}

async fn run_attempts<E, F>(
    failover: &mut Failover,
    make_engine: F,
    request: DownloadRequest,
) -> DownloadTerminal
where
    E: MediaEngine<Item = HlsData>,
    F: Fn() -> Result<E, DownloadError>,
{
    let name = failover.name;
    let mut last_error: Option<DownloadError> = None;
    let mut pending_discontinuity = false;
    let mut attempt = 0_u32;

    loop {
        if failover.token.is_cancelled() {
            return DownloadTerminal::Cancelled;
        }
        *failover.active_metrics.lock() = None;

        let selected = match select_source_attempt(&mut failover.manager, &failover.attempted) {
            Ok(Some(source)) => source,
            Ok(None) => {
                let reason = last_error
                    .map(|err| err.to_string())
                    .unwrap_or_else(|| format!("all {name} sources failed"));
                let error = DownloadError::source_exhausted(reason.clone());
                return failover.fail(error, reason).await;
            }
            Err(err) => {
                let reason = err.to_string();
                return failover.fail(err, reason).await;
            }
        };
        failover.attempted.insert(selected.original_url.clone());
        attempt = attempt.saturating_add(1);

        if pending_discontinuity {
            let marker = Ok(HlsData::end_marker_with_reason(
                hls::SplitReason::Discontinuity,
            ));
            match deliver(&failover.item_tx, marker, &failover.token).await {
                Delivery::Sent => {}
                Delivery::Closed => return DownloadTerminal::DownstreamClosed,
                Delivery::Cancelled => return DownloadTerminal::Cancelled,
            }
            pending_discontinuity = false;
        }

        failover.events.emit(DownloadEvent::SourceSelected {
            url: Arc::from(selected.original_url.as_str()),
            priority: selected.priority,
            attempt,
        });

        let mut attempt_request = request.clone();
        attempt_request.url = selected.url.clone();
        attempt_request.sources.clear();
        attempt_request.cancel = Some(failover.token.clone());

        let downloader = match make_engine() {
            Ok(downloader) => downloader,
            Err(err) => {
                let reason = err.to_string();
                return failover.fail(err, reason).await;
            }
        };
        match failover
            .attempt(downloader, attempt_request, &selected)
            .await
        {
            AttemptEnd::Finished(terminal) => return terminal,
            AttemptEnd::NotStarted(err) => last_error = Some(err),
            AttemptEnd::Failed(err) => {
                last_error = Some(err);
                pending_discontinuity = failover.delivered_media;
            }
        }
    }
}

/// Longest run of announcing items held for the media that follows them: an
/// end marker and an init, with room to spare. A longer run is delivered as
/// it is rather than buffered without bound.
const MAX_ANNOUNCEMENT: usize = 4;

/// Delivers `group` whole, or nothing of it when `token` is cancelled first:
/// permits for every item are reserved before any is sent.
async fn deliver_group(
    tx: &mpsc::Sender<Result<HlsData, DownloadError>>,
    group: Vec<HlsData>,
    token: &CancellationToken,
) -> Delivery {
    if group.len() > tx.max_capacity() {
        for item in group {
            let delivery = deliver(tx, Ok(item), token).await;
            if delivery != Delivery::Sent {
                return delivery;
            }
        }
        return Delivery::Sent;
    }
    if tx.is_closed() {
        return Delivery::Closed;
    }
    tokio::select! {
        biased;
        permits = tx.reserve_many(group.len()) => match permits {
            Ok(permits) => {
                for (permit, item) in permits.zip(group) {
                    permit.send(Ok(item));
                }
                Delivery::Sent
            }
            Err(_) => Delivery::Closed,
        },
        _ = token.cancelled() => Delivery::Cancelled,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    Sent,
    Closed,
    Cancelled,
}

/// Sends `item` downstream unless `token` is cancelled first. A consumer
/// that stops reading without dropping the stream would otherwise keep a
/// cancelled session blocked here forever. A dropped stream, which also
/// cancels the session, may report either; `run_source_failover` tells the
/// two apart.
async fn deliver<T>(tx: &mpsc::Sender<T>, item: T, token: &CancellationToken) -> Delivery {
    if tx.is_closed() {
        return Delivery::Closed;
    }
    tokio::select! {
        biased;
        sent = tx.send(item) => match sent {
            Ok(()) => Delivery::Sent,
            Err(_) => Delivery::Closed,
        },
        _ = token.cancelled() => Delivery::Cancelled,
    }
}

fn wrap_flv_source_session(
    session: DownloadSession<flv::data::FlvData>,
    source: SelectedSource,
    attempt: u32,
) -> Result<DownloadSession<flv::data::FlvData>, DownloadError> {
    // Drops in the inner session and in this re-emitting sink both count
    // toward the handle's total.
    let dropped_counter = Arc::clone(&session.handle.dropped_events);
    let (events, event_stream) =
        EventSink::channel_counting_into(256, Arc::clone(&dropped_counter));
    events.emit(DownloadEvent::SourceSelected {
        url: Arc::from(source.original_url.as_str()),
        priority: source.priority,
        attempt,
    });
    let forward_events = events.clone();
    tokio::spawn(forward_event_stream(session.events, forward_events));

    Ok(DownloadSession {
        items: session.items,
        events: event_stream,
        handle: DownloadHandle {
            cancel: session.handle.cancel.clone(),
            metrics: session.handle.metrics.clone(),
            dropped_events: dropped_counter,
            lifecycle: session.handle.lifecycle.clone(),
        },
    })
}

async fn forward_event_stream(mut stream: DownloadEventStream, sink: EventSink) {
    while let Some(event) = stream.next().await {
        sink.emit(event);
    }
}

fn select_source_attempt(
    manager: &mut SourceManager,
    attempted: &HashSet<String>,
) -> Result<Option<SelectedSource>, DownloadError> {
    let Some(source) = manager.select_source_excluding(attempted) else {
        return Ok(None);
    };
    let url = Url::parse(&source.url)
        .map_err(|e| DownloadError::invalid_url(source.url.clone(), e.to_string()))?;
    Ok(Some(SelectedSource {
        url,
        original_url: source.url,
        priority: source.priority,
        label: source.label,
    }))
}

/// The consumer's end of a failover session's items. Dropping it closes the
/// channel before it cancels the session: the failover task can run as soon
/// as the token is cancelled, and must then find the channel closed to end
/// with [`DownloadTerminal::DownstreamClosed`] rather than `Cancelled`.
struct SessionCancelOnDropStream<T> {
    inner: ReceiverStream<Result<T, DownloadError>>,
    token: CancellationToken,
}

impl<T> Stream for SessionCancelOnDropStream<T> {
    type Item = Result<T, DownloadError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.inner).poll_next(cx)
    }
}

impl<T> Drop for SessionCancelOnDropStream<T> {
    fn drop(&mut self) {
        self.inner.close();
        self.token.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An engine whose single attempt yields `items`, then stays open until
    /// cancelled.
    struct ScriptedEngine {
        items: Vec<HlsData>,
    }

    impl MediaEngine for ScriptedEngine {
        type Item = HlsData;

        async fn start(
            &self,
            request: DownloadRequest,
        ) -> Result<DownloadSession<HlsData>, DownloadError> {
            // Ends on cancellation, as a real engine's stream does.
            let cancel = request.cancel.unwrap_or_default();
            let stopped = cancel.clone().cancelled_owned();
            let items = futures::stream::iter(self.items.clone().into_iter().map(Ok))
                .chain(futures::stream::once(stopped).filter_map(|()| async { None }));
            Ok(DownloadSession {
                items: Box::pin(items),
                events: Box::pin(futures::stream::empty()),
                handle: DownloadHandle::new(
                    cancel.clone(),
                    None,
                    Arc::new(AtomicU64::new(0)),
                    tokio::spawn(async move {
                        cancel.cancelled().await;
                        DownloadTerminal::Cancelled
                    }),
                ),
            })
        }
    }

    fn scripted_epoch_change() -> Vec<HlsData> {
        let segment = hls::MediaSegment::default;
        let data = |tag: &'static [u8]| bytes::Bytes::from_static(tag);
        vec![
            HlsData::mp4_init(segment(), data(b"init0")),
            HlsData::mp4_segment(segment(), data(b"m0")),
            HlsData::mp4_segment(segment(), data(b"m0b")),
            HlsData::end_marker_with_reason(hls::SplitReason::StreamStructureChange {
                description: "next epoch".to_owned(),
            }),
            HlsData::mp4_init(segment(), data(b"init1")),
            HlsData::mp4_segment(segment(), data(b"m1")),
        ]
    }

    /// Runs the failover forwarder over the scripted attempt into a
    /// three-item consumer channel.
    fn forward_scripted() -> (
        mpsc::Receiver<Result<HlsData, DownloadError>>,
        CancellationToken,
        JoinHandle<DownloadTerminal>,
    ) {
        let url = "https://example.test/live.mpd";
        let request = DownloadRequest::from_url(url)
            .unwrap()
            .add_source(ContentSource::new(url, 0));
        let (item_tx, item_rx) = mpsc::channel(3);
        let (events, _events) = EventSink::channel(16);
        let token = CancellationToken::new();
        let task = tokio::spawn(run_source_failover(
            "DASH",
            || {
                Ok(ScriptedEngine {
                    items: scripted_epoch_change(),
                })
            },
            request,
            token.clone(),
            events,
            item_tx,
            Arc::new(Mutex::new(None)),
        ));
        (item_rx, token, task)
    }

    fn payload(item: Option<Result<HlsData, DownloadError>>) -> Vec<u8> {
        match item.expect("an item").expect("no error") {
            HlsData::EndMarker(_) => b"marker".to_vec(),
            item => item.data().expect("payload").to_vec(),
        }
    }

    #[tokio::test]
    async fn failover_delivers_an_epoch_announcement_with_its_first_media() {
        let (mut items, token, task) = forward_scripted();
        for expected in [&b"init0"[..], b"m0", b"m0b", b"marker"] {
            let item = tokio::time::timeout(Duration::from_secs(5), items.recv()).await;
            assert_eq!(payload(item.expect("forwarded in time")), expected);
        }
        // The rest of the group is already there, cancellation or not.
        token.cancel();
        assert_eq!(payload(items.try_recv().ok()), b"init1");
        assert_eq!(payload(items.try_recv().ok()), b"m1");
        let terminal = tokio::time::timeout(Duration::from_secs(5), task).await;
        assert_eq!(
            terminal.expect("forwarder ends").unwrap(),
            DownloadTerminal::Cancelled
        );
    }

    #[tokio::test]
    async fn failover_cancelled_during_an_epoch_change_announces_nothing() {
        let (mut items, token, task) = forward_scripted();
        assert_eq!(payload(items.recv().await), b"init0");
        assert_eq!(payload(items.recv().await), b"m0");
        // The announcement group needs three free slots and has two.
        tokio::time::timeout(Duration::from_secs(5), async {
            while items.len() != 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the third media item is forwarded");
        token.cancel();
        let terminal = tokio::time::timeout(Duration::from_secs(5), task).await;
        assert_eq!(
            terminal.expect("forwarder ends").unwrap(),
            DownloadTerminal::Cancelled
        );
        assert_eq!(payload(items.recv().await), b"m0b");
        assert!(
            items.recv().await.is_none(),
            "no marker or init of the epoch"
        );
    }

    #[tokio::test]
    async fn wrapped_flv_session_reports_the_inner_sessions_dropped_events() {
        let (inner_sink, inner_events) = EventSink::channel(1);
        inner_sink.emit(DownloadEvent::Lagged { dropped: 0 });
        inner_sink.emit(DownloadEvent::Lagged { dropped: 0 }); // dropped: full
        let inner = DownloadSession {
            items: Box::pin(futures::stream::empty()),
            events: inner_events,
            handle: DownloadHandle::new(
                CancellationToken::new(),
                None,
                inner_sink.dropped_counter(),
                tokio::spawn(async { DownloadTerminal::EndOfInput }),
            ),
        };
        let source = SelectedSource {
            url: Url::parse("https://e.com/stream.flv").unwrap(),
            original_url: "https://e.com/stream.flv".to_string(),
            priority: 0,
            label: None,
        };

        let wrapped = wrap_flv_source_session(inner, source, 1).unwrap();

        assert_eq!(wrapped.handle.dropped_events(), 1);
    }

    #[tokio::test]
    async fn event_sink_emits_coalesced_lagged_event_after_drop() {
        let (sink, mut events) = EventSink::channel(2);
        sink.emit(DownloadEvent::Started {
            protocol: Protocol::Hls,
            url: Arc::from("https://example.test/live.m3u8"),
        });
        sink.emit(DownloadEvent::Started {
            protocol: Protocol::Hls,
            url: Arc::from("https://example.test/live.m3u8"),
        });
        sink.emit(DownloadEvent::Progress {
            resource: ResourceId::HlsPlaylist {
                url: Arc::from("https://example.test/live.m3u8"),
            },
            bytes_delta: 1,
            bytes_total: 1,
        });

        assert!(matches!(
            events.next().await,
            Some(DownloadEvent::Started { .. })
        ));
        sink.emit(DownloadEvent::ResourceFinished {
            resource: ResourceId::HlsPlaylist {
                url: Arc::from("https://example.test/live.m3u8"),
            },
            bytes: 1,
        });

        assert!(matches!(
            events.next().await,
            Some(DownloadEvent::Started { .. })
        ));
        assert!(matches!(
            events.next().await,
            Some(DownloadEvent::Lagged { dropped: 1 })
        ));
    }

    #[test]
    fn mpd_paths_are_detected_as_dash_before_hls_heuristics() {
        let detect = |url: &str| MesioDownloader::detect_protocol(url).unwrap();
        assert_eq!(detect("https://e.com/live/Manifest.mpd"), Protocol::Dash);
        // `manifest`/`playlist` in the query or path must not make them HLS.
        assert_eq!(
            detect("https://e.com/live/stream.mpd?type=manifest&token=x"),
            Protocol::Dash
        );
        assert_eq!(detect("https://e.com/playlist/stream.mpd"), Protocol::Dash);
        assert_eq!(detect("https://e.com/live/index.m3u8"), Protocol::Hls);
        assert_eq!(
            detect("https://e.com/live/stream?manifest=1"),
            Protocol::Hls
        );
        assert_eq!(detect("https://e.com/live/stream.flv"), Protocol::Flv);
        assert_eq!(
            detect("http://openflv-huos.douyucdn2.cn/live/12345.xs?fcdn=hs"),
            Protocol::Flv
        );
        assert!(MesioDownloader::detect_protocol("https://e.com/live/stream.mp4").is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn download_handle_join_is_idempotent_across_clones_and_timeouts() {
        let cancel = CancellationToken::new();
        let (tx, rx) = tokio::sync::oneshot::channel::<DownloadTerminal>();
        let lifecycle = tokio::spawn(async move { rx.await.unwrap() });
        let handle = DownloadHandle::new(cancel, None, Arc::new(AtomicU64::new(0)), lifecycle);
        let clone = handle.clone();

        // Timing out on one join must not consume or detach the lifecycle.
        assert!(
            tokio::time::timeout(Duration::from_millis(10), handle.join())
                .await
                .is_err()
        );

        tx.send(DownloadTerminal::AuthoritativeEnd).unwrap();

        assert_eq!(
            handle.join().await.unwrap(),
            DownloadTerminal::AuthoritativeEnd
        );
        assert_eq!(
            handle.join().await.unwrap(),
            DownloadTerminal::AuthoritativeEnd
        );
        assert_eq!(
            clone.join().await.unwrap(),
            DownloadTerminal::AuthoritativeEnd
        );
    }

    #[tokio::test(start_paused = true)]
    async fn download_handle_settle_within_cancels_after_grace_and_times_out_when_stuck() {
        // Finishes after cancellation triggered by grace expiry.
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        let lifecycle = tokio::spawn(async move {
            task_cancel.cancelled().await;
            DownloadTerminal::Cancelled
        });
        let handle = DownloadHandle::new(cancel, None, Arc::new(AtomicU64::new(0)), lifecycle);
        assert_eq!(
            handle
                .settle_within(Duration::from_millis(30))
                .await
                .unwrap(),
            DownloadTerminal::Cancelled
        );
        assert!(handle.is_cancelled());

        // Stuck task that ignores cancellation times out cleanly.
        let stuck_cancel = CancellationToken::new();
        let stuck_task = tokio::spawn(async move {
            std::future::pending::<()>().await;
            DownloadTerminal::Cancelled
        });
        let abort_guard = stuck_task.abort_handle();
        let stuck =
            DownloadHandle::new(stuck_cancel, None, Arc::new(AtomicU64::new(0)), stuck_task);
        let result = stuck.settle_within(Duration::from_millis(20)).await;
        abort_guard.abort();
        assert!(matches!(result, Err(DownloadError::Timeout { .. })));
    }
}
