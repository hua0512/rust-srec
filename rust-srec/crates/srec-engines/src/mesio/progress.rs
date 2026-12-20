//! Live download progress tracking and rate smoothing for Mesio sessions.
//!
//! Combines authoritative writer progress (persisted bytes, media duration,
//! output file count) with best-effort `mesio::DownloadEvent` telemetry
//! (in-flight segment bytes, playlist target duration, DASH track diagnostics)
//! so segmented protocols like HLS and DASH report smooth, continuous progress
//! rather than freezing between segments and stepping in bursts.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use mesio::{DownloadEvent, DownloadEventStream, ResourceId};
use parking_lot::Mutex;
use pipeline_common::WriterProgress;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::traits::{DownloadConfig, DownloadProgress, SegmentEvent};
use crate::utils::sanitize_engine_message;

/// Default sliding-window duration for byte speed and playback ratio.
const DEFAULT_RATE_WINDOW_SECS: f64 = 12.0;
const MIN_RATE_WINDOW_SECS: f64 = 12.0;
const MAX_RATE_WINDOW_SECS: f64 = 30.0;

/// Default grace period before an unchanged media duration begins pulling
/// `playback_ratio` downward. Adapted from playlist `target_duration` when
/// available so healthy inter-segment waits never cause artificial dips.
const DEFAULT_STALL_GRACE_SECS: f64 = 4.0;

/// Minimum elapsed time before computing a non-zero speed, preventing
/// division-by-tiny-dt spikes when an already-fetched first segment is written
/// milliseconds after startup.
const MIN_RATE_ELAPSED_SECS: f64 = 0.25;

/// Minimum elapsed span across real media arrivals before computing
/// `playback_ratio`, avoiding false `10x–18x` startup spikes from pre-buffered
/// HLS live-edge segments downloaded at CDN line rate.
const MIN_MEDIA_SPAN_SECS: f64 = 2.0;

/// Bucket size for coalescing high-frequency samples without starving window
/// eviction when updates arrive faster than this interval.
const MIN_SAMPLE_SPACING_SECS: f64 = 0.25;

/// Continuous-time EWMA smoothing constants applied on top of the sliding
/// window to suppress residual segment-boundary jitter.
const SPEED_EWMA_TAU_SECS: f64 = 2.5;
const RATIO_EWMA_TAU_SECS: f64 = 2.0;

/// Faster EWMA decay constant once the full sliding window has already reached
/// zero, so a genuinely stalled download settles cleanly to exact `0` instead
/// of lingering at a few bytes/sec for half a minute.
const ZERO_DECAY_TAU_SECS: f64 = 1.0;

/// Quiet window after which network-completed byte estimates re-anchor to
/// authoritative written bytes once no segments are in flight, eliminating
/// long-run drift in either direction (AES padding, DASH muxing, init replay,
/// `TrackDropped`, or `Lagged` events).
const QUIET_REANCHOR_INTERVAL: Duration = Duration::from_millis(500);

/// Expire in-flight segment entries untouched for this long (e.g. a segment
/// that terminated with a non-retryable fetch error mid-body).
const IN_FLIGHT_STALE_TIMEOUT: Duration = Duration::from_secs(30);

/// Periodic heartbeat interval for emitting live progress updates.
const PROGRESS_TICK_INTERVAL: Duration = Duration::from_millis(500);

/// Minimum gap between notify-triggered immediate emissions.
const NOTIFY_MIN_EMIT_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy)]
struct InFlightSegment {
    bytes: u64,
    updated_at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct ByteSample {
    elapsed_secs: f64,
    bytes: u64,
}

#[derive(Debug, Clone, Copy)]
struct MediaSample {
    elapsed_secs: f64,
    media_duration_secs: f64,
}

fn is_media_segment(resource: &ResourceId) -> bool {
    matches!(
        resource,
        ResourceId::HlsSegment { .. } | ResourceId::DashSegment { .. }
    )
}

fn ewma_blend(
    current: Option<f64>,
    target: f64,
    dt_secs: f64,
    tau_secs: f64,
    zero_snap: f64,
) -> f64 {
    match current {
        None => target,
        Some(prev) => {
            let effective_tau = if target == 0.0 {
                tau_secs.min(ZERO_DECAY_TAU_SECS)
            } else {
                tau_secs
            };
            let next = if dt_secs <= 0.0 || effective_tau <= 0.0 {
                prev
            } else {
                let alpha = 1.0 - (-dt_secs / effective_tau).exp();
                prev + alpha * (target - prev)
            };
            if target == 0.0 && next < zero_snap {
                0.0
            } else {
                next
            }
        }
    }
}

/// Pure, deterministic state machine that merges writer progress with mesio
/// network telemetry and computes smoothed byte speed and playback ratio.
pub(super) struct ProgressTracker<K = ResourceId> {
    started_at: Instant,
    active: bool,
    has_activity: bool,
    written_bytes: u64,
    network_completed_bytes: u64,
    last_network_event_at: Option<Instant>,
    last_writer_event_at: Option<Instant>,
    in_flight: HashMap<K, InFlightSegment>,
    reported_bytes: u64,
    media_duration_secs: f64,
    segments_completed: u32,
    target_duration_secs: Option<f64>,
    window_secs: f64,
    byte_samples: VecDeque<ByteSample>,
    media_samples: VecDeque<MediaSample>,
    smoothed_speed: Option<f64>,
    smoothed_ratio: Option<f64>,
    last_eval_elapsed: f64,
    last_emitted_bytes: u64,
    last_emitted_segments: u32,
    last_emitted_media_duration: f64,
}

impl<K: Eq + Hash> ProgressTracker<K> {
    pub(super) fn new(started_at: Instant) -> Self {
        let mut byte_samples = VecDeque::with_capacity(64);
        byte_samples.push_back(ByteSample {
            elapsed_secs: 0.0,
            bytes: 0,
        });
        Self {
            started_at,
            active: false,
            has_activity: false,
            written_bytes: 0,
            network_completed_bytes: 0,
            last_network_event_at: None,
            last_writer_event_at: None,
            in_flight: HashMap::new(),
            reported_bytes: 0,
            media_duration_secs: 0.0,
            segments_completed: 0,
            target_duration_secs: None,
            window_secs: DEFAULT_RATE_WINDOW_SECS,
            byte_samples,
            media_samples: VecDeque::with_capacity(64),
            smoothed_speed: None,
            smoothed_ratio: None,
            last_eval_elapsed: 0.0,
            last_emitted_bytes: 0,
            last_emitted_segments: 0,
            last_emitted_media_duration: 0.0,
        }
    }

    /// Enable snapshot emission once the download has moved past initial probe
    /// and opened its writer pipeline.
    pub(super) fn activate(&mut self) {
        self.active = true;
    }

    /// Record authoritative progress from the file writer.
    /// Returns `true` when an immediate emission is worthwhile (first activity
    /// or a newly completed output segment).
    pub(super) fn record_writer_progress(
        &mut self,
        progress: &WriterProgress,
        now: Instant,
    ) -> bool {
        let was_idle = !self.has_activity;
        let prev_segments = self.segments_completed;

        self.last_writer_event_at = Some(now);
        self.written_bytes = self.written_bytes.max(progress.bytes_written_total);
        self.segments_completed = self.segments_completed.max(progress.current_file_sequence);
        if progress.media_duration_secs_total.is_finite()
            && progress.media_duration_secs_total > self.media_duration_secs
        {
            self.media_duration_secs = progress.media_duration_secs_total;
            let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
            self.push_media_sample(elapsed, self.media_duration_secs);
        }

        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
        let bytes = self.reconcile_bytes(now);
        self.push_byte_sample(elapsed, bytes);
        self.has_activity = true;

        was_idle || self.segments_completed > prev_segments
    }

    fn record_segment_started(&mut self, key: K, now: Instant) {
        self.last_network_event_at = Some(now);
        self.in_flight.insert(
            key,
            InFlightSegment {
                bytes: 0,
                updated_at: now,
            },
        );
    }

    fn record_segment_progress(&mut self, key: K, bytes_total: u64, now: Instant) {
        self.last_network_event_at = Some(now);
        self.in_flight.insert(
            key,
            InFlightSegment {
                bytes: bytes_total,
                updated_at: now,
            },
        );
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
        let bytes = self.reconcile_bytes(now);
        self.push_byte_sample(elapsed, bytes);
        self.has_activity = true;
    }

    fn record_segment_finished(&mut self, key: &K, bytes: u64, now: Instant) {
        self.last_network_event_at = Some(now);
        self.in_flight.remove(key);
        // Include both freshly fetched and cache-served segments: both are
        // written to disk, and quiet-window re-anchoring removes any mismatch.
        self.network_completed_bytes = self.network_completed_bytes.saturating_add(bytes);
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
        let reconciled = self.reconcile_bytes(now);
        self.push_byte_sample(elapsed, reconciled);
        self.has_activity = true;
    }

    fn record_segment_retry(&mut self, key: &K, now: Instant) {
        self.last_network_event_at = Some(now);
        self.in_flight.remove(key);
    }

    fn record_playlist_target_duration(&mut self, target_duration: f64) {
        if target_duration.is_finite() && target_duration > 0.0 {
            self.target_duration_secs = Some(target_duration);
            self.window_secs =
                (target_duration * 3.0).clamp(MIN_RATE_WINDOW_SECS, MAX_RATE_WINDOW_SECS);
        }
    }

    fn record_lagged(&mut self, now: Instant) {
        // Missed events may have dropped a `ResourceFinished` or `RetryScheduled`;
        // clear stale in-flight entries and lift network accounting to at least
        // authoritative written bytes. Any residual drift re-anchors on the next
        // quiet inter-segment gap.
        self.last_network_event_at = Some(now);
        self.in_flight.clear();
        if self.network_completed_bytes < self.written_bytes {
            self.network_completed_bytes = self.written_bytes;
        }
    }

    /// Produce a smoothed `DownloadProgress` snapshot at `now`, or `None` if
    /// the download is not active or has not observed any media traffic yet.
    pub(super) fn snapshot(&mut self, now: Instant) -> Option<DownloadProgress> {
        if !self.active || !self.has_activity {
            return None;
        }

        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
        let bytes = self.reconcile_bytes(now);
        self.push_byte_sample(elapsed, bytes);

        let dt = (elapsed - self.last_eval_elapsed).max(0.0);
        self.last_eval_elapsed = elapsed;

        let speed = if elapsed >= MIN_RATE_ELAPSED_SECS {
            let raw_speed = self.window_speed(elapsed, bytes);
            let next = ewma_blend(
                self.smoothed_speed,
                raw_speed,
                dt,
                SPEED_EWMA_TAU_SECS,
                16.0,
            );
            if raw_speed > 0.0 || self.smoothed_speed.is_some() {
                self.smoothed_speed = Some(next);
            }
            next.round().max(0.0) as u64
        } else {
            0
        };

        let playback_ratio = if elapsed >= MIN_RATE_ELAPSED_SECS && self.media_duration_secs > 0.0 {
            let raw_ratio = self.window_playback_ratio(elapsed);
            if raw_ratio > 0.0 || self.smoothed_ratio.is_some() {
                let next = ewma_blend(
                    self.smoothed_ratio,
                    raw_ratio,
                    dt,
                    RATIO_EWMA_TAU_SECS,
                    0.005,
                );
                self.smoothed_ratio = Some(next);
                next.max(0.0)
            } else {
                0.0
            }
        } else {
            0.0
        };

        self.last_emitted_bytes = bytes;
        self.last_emitted_segments = self.segments_completed;
        self.last_emitted_media_duration = self.media_duration_secs;

        Some(DownloadProgress {
            bytes_downloaded: bytes,
            duration_secs: elapsed,
            speed_bytes_per_sec: speed,
            segments_completed: self.segments_completed,
            current_segment: None,
            media_duration_secs: self.media_duration_secs,
            playback_ratio,
        })
    }

    /// Whether final writer state advanced since the last emitted snapshot.
    pub(super) fn has_unflushed_writer_state(&self) -> bool {
        self.active
            && self.has_activity
            && (self.written_bytes > self.last_emitted_bytes
                || self.segments_completed > self.last_emitted_segments
                || self.media_duration_secs > self.last_emitted_media_duration)
    }

    fn reconcile_bytes(&mut self, now: Instant) -> u64 {
        self.in_flight.retain(|_, entry| {
            now.saturating_duration_since(entry.updated_at) <= IN_FLIGHT_STALE_TIMEOUT
        });
        // Once no segments are in flight and both network and writer sides have
        // been quiet past `QUIET_REANCHOR_INTERVAL`, the pipelines have drained
        // and any cumulative offset between HTTP payloads and written files can
        // be safely re-anchored to authoritative `written_bytes`.
        let network_quiet = self
            .last_network_event_at
            .is_none_or(|t| now.saturating_duration_since(t) >= QUIET_REANCHOR_INTERVAL);
        let writer_quiet = self
            .last_writer_event_at
            .is_none_or(|t| now.saturating_duration_since(t) >= QUIET_REANCHOR_INTERVAL);
        if self.in_flight.is_empty() && network_quiet && writer_quiet {
            self.network_completed_bytes = self.written_bytes;
        }

        let in_flight_sum = self
            .in_flight
            .values()
            .fold(0_u64, |acc, entry| acc.saturating_add(entry.bytes));
        let network_estimate = self.network_completed_bytes.saturating_add(in_flight_sum);
        let raw_bytes = self.written_bytes.max(network_estimate);
        self.reported_bytes = self.reported_bytes.max(raw_bytes);
        self.reported_bytes
    }

    fn push_byte_sample(&mut self, elapsed_secs: f64, bytes: u64) {
        // Compare against the second-to-last sample so `back` acts as a mutable
        // `MIN_SAMPLE_SPACING_SECS` bucket while committing a new sample every
        // 0.25 s even under continuous high-frequency (< 100 ms) updates.
        if self.byte_samples.len() >= 2 {
            let prev_elapsed = self.byte_samples[self.byte_samples.len() - 2].elapsed_secs;
            if elapsed_secs - prev_elapsed < MIN_SAMPLE_SPACING_SECS
                && let Some(last) = self.byte_samples.back_mut()
            {
                last.elapsed_secs = elapsed_secs.max(last.elapsed_secs);
                last.bytes = bytes.max(last.bytes);
                return;
            }
        }
        self.byte_samples.push_back(ByteSample {
            elapsed_secs,
            bytes,
        });
        let window_start = (elapsed_secs - self.window_secs).max(0.0);
        while self.byte_samples.len() > 2 && self.byte_samples[1].elapsed_secs <= window_start {
            self.byte_samples.pop_front();
        }
    }

    fn push_media_sample(&mut self, elapsed_secs: f64, media_duration_secs: f64) {
        if self.media_samples.len() >= 2 {
            let prev_elapsed = self.media_samples[self.media_samples.len() - 2].elapsed_secs;
            if elapsed_secs - prev_elapsed < MIN_SAMPLE_SPACING_SECS
                && let Some(last) = self.media_samples.back_mut()
            {
                last.elapsed_secs = elapsed_secs.max(last.elapsed_secs);
                last.media_duration_secs = media_duration_secs.max(last.media_duration_secs);
                return;
            }
        }
        self.media_samples.push_back(MediaSample {
            elapsed_secs,
            media_duration_secs,
        });
    }

    /// Average byte rate over the trailing `window_secs`, linearly interpolating
    /// at the left boundary so samples sliding out never cause step drops.
    fn window_speed(&self, elapsed: f64, current_bytes: u64) -> f64 {
        if elapsed <= 0.0 {
            return 0.0;
        }
        if elapsed <= self.window_secs {
            return current_bytes as f64 / elapsed;
        }
        let window_start = elapsed - self.window_secs;
        let bytes_at_start = match (self.byte_samples.front(), self.byte_samples.get(1)) {
            (Some(a), Some(b))
                if a.elapsed_secs <= window_start
                    && b.elapsed_secs > window_start
                    && b.elapsed_secs > a.elapsed_secs =>
            {
                let frac = (window_start - a.elapsed_secs) / (b.elapsed_secs - a.elapsed_secs);
                a.bytes as f64 + (b.bytes.saturating_sub(a.bytes) as f64) * frac
            }
            (Some(a), _) => a.bytes as f64,
            (None, _) => 0.0,
        };
        let delta_bytes = (current_bytes as f64 - bytes_at_start).max(0.0);
        delta_bytes / self.window_secs
    }

    /// Playback ratio over recent segment arrivals.
    ///
    /// Anchors on the first real media arrival (requiring `MIN_MEDIA_SPAN_SECS`
    /// of elapsed media span before reporting non-zero) so initial pre-buffered
    /// live-edge segments do not spike to `10x–18x`. During normal inter-segment
    /// waits (`<= stall_grace`), the denominator stays at the latest arrival to
    /// prevent sawtooth dips; once overdue, it decays continuously to `0.0` and
    /// ramps smoothly back up on post-stall recovery.
    fn window_playback_ratio(&mut self, elapsed: f64) -> f64 {
        let (Some(first), Some(latest)) = (
            self.media_samples.front().copied(),
            self.media_samples.back().copied(),
        ) else {
            return 0.0;
        };
        if latest.media_duration_secs <= 0.0 || elapsed <= 0.0 {
            return 0.0;
        }
        if latest.elapsed_secs - first.elapsed_secs < MIN_MEDIA_SPAN_SECS {
            return 0.0;
        }

        let stall_grace = self
            .target_duration_secs
            .map_or(DEFAULT_STALL_GRACE_SECS, |d| {
                (d * 1.5).clamp(DEFAULT_STALL_GRACE_SECS, MAX_RATE_WINDOW_SECS)
            });

        let overdue = (elapsed - latest.elapsed_secs - stall_grace).max(0.0);
        let eval_t = latest.elapsed_secs + overdue;
        if eval_t - latest.elapsed_secs >= self.window_secs {
            return 0.0;
        }

        let span = eval_t - first.elapsed_secs;
        if span <= 0.0 {
            return 0.0;
        }
        if span <= self.window_secs {
            return (latest.media_duration_secs - first.media_duration_secs).max(0.0) / span;
        }

        let window_start = eval_t - self.window_secs;
        while self.media_samples.len() > 2 && self.media_samples[1].elapsed_secs <= window_start {
            self.media_samples.pop_front();
        }

        let media_at_start = match (self.media_samples.front(), self.media_samples.get(1)) {
            (Some(a), Some(b))
                if a.elapsed_secs <= window_start
                    && b.elapsed_secs > window_start
                    && b.elapsed_secs > a.elapsed_secs =>
            {
                // A gap wider than the entire window represents a genuine stall
                // during which media stayed flat at `a.media_duration_secs`; do
                // not smear segment `b`'s duration across the stall interval.
                if b.elapsed_secs - a.elapsed_secs > self.window_secs {
                    a.media_duration_secs
                } else {
                    let frac = (window_start - a.elapsed_secs) / (b.elapsed_secs - a.elapsed_secs);
                    a.media_duration_secs
                        + (b.media_duration_secs - a.media_duration_secs).max(0.0) * frac
                }
            }
            (Some(a), _) => a.media_duration_secs,
            (None, _) => 0.0,
        };
        (latest.media_duration_secs - media_at_start).max(0.0) / self.window_secs
    }
}

impl ProgressTracker<ResourceId> {
    /// Record a best-effort `mesio::DownloadEvent`.
    pub(super) fn record_download_event(&mut self, event: &DownloadEvent, now: Instant) {
        match event {
            DownloadEvent::ResourceStarted { resource, .. } if is_media_segment(resource) => {
                self.record_segment_started(resource.clone(), now);
            }
            DownloadEvent::Progress {
                resource,
                bytes_total,
                ..
            } if is_media_segment(resource) => {
                self.record_segment_progress(resource.clone(), *bytes_total, now);
            }
            DownloadEvent::ResourceFinished {
                resource, bytes, ..
            } if is_media_segment(resource) => {
                self.record_segment_finished(resource, *bytes, now);
            }
            DownloadEvent::RetryScheduled {
                resource: Some(resource),
                ..
            } if is_media_segment(resource) => {
                self.record_segment_retry(resource, now);
            }
            DownloadEvent::PlaylistRefreshed {
                target_duration, ..
            } => {
                self.record_playlist_target_duration(*target_duration);
            }
            DownloadEvent::TrackDropped { track, .. } => {
                self.in_flight.retain(|resource, _| {
                    !matches!(
                        resource,
                        ResourceId::DashSegment { track: t, .. } if t == track
                    )
                });
                self.last_network_event_at = Some(now);
            }
            DownloadEvent::Lagged { .. } => {
                self.record_lagged(now);
            }
            _ => {}
        }
    }
}

/// Diagnostic context for logging mesio session events (such as DASH track
/// stalls/drops) and forwarding active-source failovers alongside progress collection.
pub(super) struct ProgressReporterConfig {
    pub protocol: &'static str,
    pub streamer_id: String,
    pub managed_credentials: bool,
    pub initial_cdn_key: Option<String>,
    pub source_cdn_keys: HashMap<String, String>,
}

impl ProgressReporterConfig {
    pub(super) fn from_download_config(protocol: &'static str, config: &DownloadConfig) -> Self {
        let initial_cdn_key = config.cdn_key_for_url(&config.url);
        let mut source_cdn_keys = HashMap::new();
        if !config.fallback_sources.is_empty() {
            if let Some(ref key) = initial_cdn_key {
                source_cdn_keys.insert(config.url.clone(), key.clone());
            }
            for source in &config.fallback_sources {
                if let Some(key) = source
                    .cdn_key
                    .clone()
                    .or_else(|| config.cdn_key_for_url(&source.url))
                {
                    source_cdn_keys.insert(source.url.clone(), key);
                }
            }
        }
        Self {
            protocol,
            streamer_id: config.streamer_id.clone(),
            managed_credentials: config.managed_credentials,
            initial_cdn_key,
            source_cdn_keys,
        }
    }

    fn cdn_key_for_url(&self, url: &str) -> Option<String> {
        if let Some(key) = self.source_cdn_keys.get(url) {
            return Some(key.clone());
        }
        srec_core::utils::url::extract_host(url)
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
    }
}

/// Async coordinator that drains optional `mesio::DownloadEventStream`, receives
/// writer progress callbacks, and publishes smoothed `SegmentEvent::Progress`
/// updates on a steady heartbeat.
pub(super) struct ProgressReporter {
    tracker: Arc<Mutex<ProgressTracker>>,
    event_tx: mpsc::Sender<SegmentEvent>,
    notify: Arc<Notify>,
    stop: CancellationToken,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl ProgressReporter {
    pub(super) fn start(
        event_tx: mpsc::Sender<SegmentEvent>,
        session_events: Option<DownloadEventStream>,
        config: ProgressReporterConfig,
    ) -> Self {
        let tracker = Arc::new(Mutex::new(ProgressTracker::new(Instant::now())));
        let notify = Arc::new(Notify::new());
        let stop = CancellationToken::new();

        let task_tracker = Arc::clone(&tracker);
        let task_event_tx = event_tx.clone();
        let task_notify = Arc::clone(&notify);
        let task_stop = stop.clone();

        let task = tokio::spawn(run_reporter(
            task_tracker,
            task_event_tx,
            session_events,
            task_notify,
            task_stop,
            config,
        ));

        Self {
            tracker,
            event_tx,
            notify,
            stop,
            task: Some(task),
        }
    }

    /// Begin emitting `SegmentEvent::Progress` snapshots (called once the
    /// download has moved past initial probe and started its writer).
    pub(super) fn activate(&self) {
        self.tracker.lock().activate();
        self.notify.notify_one();
    }

    /// Build a writer callback that feeds authoritative writer state into the
    /// shared tracker.
    pub(super) fn writer_progress_callback(
        &self,
    ) -> impl Fn(WriterProgress) + Send + Sync + 'static {
        let tracker = Arc::clone(&self.tracker);
        let notify = Arc::clone(&self.notify);
        move |progress: WriterProgress| {
            let should_notify = tracker
                .lock()
                .record_writer_progress(&progress, Instant::now());
            if should_notify {
                notify.notify_one();
            }
        }
    }

    /// Stop the background task and flush one final progress snapshot if the
    /// writer recorded bytes, media duration, or completed segments after the
    /// last emission.
    pub(super) async fn finish(mut self) {
        self.stop.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        let final_snapshot = {
            let mut tracker = self.tracker.lock();
            if tracker.has_unflushed_writer_state() {
                tracker.snapshot(Instant::now())
            } else {
                None
            }
        };
        if let Some(progress) = final_snapshot {
            emit_progress(&self.event_tx, progress);
        }
    }
}

impl Drop for ProgressReporter {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn run_reporter(
    tracker: Arc<Mutex<ProgressTracker>>,
    event_tx: mpsc::Sender<SegmentEvent>,
    mut session_events: Option<DownloadEventStream>,
    notify: Arc<Notify>,
    stop: CancellationToken,
    config: ProgressReporterConfig,
) {
    let mut tick = tokio::time::interval(PROGRESS_TICK_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_emit = Instant::now()
        .checked_sub(PROGRESS_TICK_INTERVAL)
        .unwrap_or_else(Instant::now);
    let mut active_cdn_key = config.initial_cdn_key.clone();

    loop {
        if stop.is_cancelled() {
            break;
        }
        tokio::select! {
            _ = stop.cancelled() => break,
            event = next_session_event(&mut session_events), if session_events.is_some() => {
                match event {
                    Some(event) => {
                        log_session_event(&event, &config);
                        if let DownloadEvent::SourceSelected { ref url, .. } = event
                            && let Some(cdn_key) = config.cdn_key_for_url(url)
                            && active_cdn_key.as_deref() != Some(cdn_key.as_str())
                        {
                            active_cdn_key = Some(cdn_key.clone());
                            let _ = event_tx.send(SegmentEvent::SourceSelected { cdn_key }).await;
                        }
                        tracker.lock().record_download_event(&event, Instant::now());
                    }
                    None => {
                        session_events = None;
                    }
                }
            }
            _ = tick.tick() => {
                let now = Instant::now();
                let snapshot = tracker.lock().snapshot(now);
                if let Some(progress) = snapshot {
                    last_emit = now;
                    if !emit_progress(&event_tx, progress) {
                        break;
                    }
                }
            }
            _ = notify.notified() => {
                let now = Instant::now();
                if now.saturating_duration_since(last_emit) >= NOTIFY_MIN_EMIT_INTERVAL {
                    let snapshot = tracker.lock().snapshot(now);
                    if let Some(progress) = snapshot {
                        last_emit = now;
                        if !emit_progress(&event_tx, progress) {
                            break;
                        }
                    }
                }
            }
        }
    }
}

async fn next_session_event(events: &mut Option<DownloadEventStream>) -> Option<DownloadEvent> {
    match events.as_mut() {
        Some(stream) => stream.next().await,
        None => std::future::pending().await,
    }
}

fn emit_progress(event_tx: &mpsc::Sender<SegmentEvent>, progress: DownloadProgress) -> bool {
    match event_tx.try_send(SegmentEvent::Progress(progress)) {
        Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => true,
        Err(error @ mpsc::error::TrySendError::Closed(_)) => {
            debug!(%error, "progress event receiver closed");
            false
        }
    }
}

fn log_session_event(event: &DownloadEvent, config: &ProgressReporterConfig) {
    match event {
        DownloadEvent::TrackStalled { track, waited } => {
            warn!(
                protocol = config.protocol,
                streamer_id = %config.streamer_id,
                track = track.as_str(),
                waited_ms = u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
                "DASH track fell behind; recording continues without its late data"
            );
        }
        DownloadEvent::TrackDropped { track, reason } => {
            warn!(
                protocol = config.protocol,
                streamer_id = %config.streamer_id,
                track = track.as_str(),
                reason = %sanitize_engine_message(reason, config.managed_credentials),
                "DASH track dropped; recording continues with the remaining track"
            );
        }
        DownloadEvent::Lagged { dropped } => {
            debug!(
                protocol = config.protocol,
                streamer_id = %config.streamer_id,
                dropped,
                "Session events dropped before they were observed"
            );
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writer_progress(bytes: u64, media_secs: f64, seq: u32) -> WriterProgress {
        WriterProgress {
            bytes_written_total: bytes,
            items_written_total: 1,
            media_duration_secs_total: media_secs,
            current_file_sequence: seq,
            elapsed_secs: 0.0,
            speed_bytes_per_sec: 0,
            playback_ratio: 0.0,
        }
    }

    #[test]
    fn hls_in_flight_bytes_advance_smoothly_without_double_counting_writer() {
        let start = Instant::now();
        let mut tracker = ProgressTracker::<u64>::new(start);
        tracker.activate();

        // Segment 1 downloads in chunks while writer has written 0 bytes.
        tracker.record_segment_started(1, start + Duration::from_millis(100));
        tracker.record_segment_progress(1, 1_500_000, start + Duration::from_millis(400));
        let p1 = tracker
            .snapshot(start + Duration::from_millis(500))
            .expect("progress during first segment download");
        assert_eq!(p1.bytes_downloaded, 1_500_000);
        assert!(p1.speed_bytes_per_sec > 0);

        // Writer finishes writing segment 1 BEFORE `ResourceFinished` is observed
        // on the event channel (out-of-order race).
        tracker.record_writer_progress(
            &writer_progress(4_000_000, 6.0, 0),
            start + Duration::from_millis(900),
        );
        tracker.record_segment_finished(&1, 4_000_000, start + Duration::from_millis(950));
        let p2 = tracker
            .snapshot(start + Duration::from_secs(1))
            .expect("progress after race");
        assert_eq!(
            p2.bytes_downloaded, 4_000_000,
            "writer and ResourceFinished must not double-count segment 1"
        );

        // Segment 2 starts, downloads 1 MB, then fails and retries.
        tracker.record_segment_started(2, start + Duration::from_secs(6));
        tracker.record_segment_progress(2, 1_000_000, start + Duration::from_millis(6_200));
        let p3 = tracker
            .snapshot(start + Duration::from_millis(6_500))
            .expect("progress during seg 2");
        assert_eq!(p3.bytes_downloaded, 5_000_000);

        tracker.record_segment_retry(&2, start + Duration::from_millis(6_600));
        let p4 = tracker
            .snapshot(start + Duration::from_millis(6_800))
            .expect("progress during retry");
        assert_eq!(
            p4.bytes_downloaded, 5_000_000,
            "bytes_downloaded stays monotonic across retries"
        );

        // Retry completes cleanly and writer writes segment 2: exact 8 MB, no drift.
        tracker.record_segment_finished(&2, 4_000_000, start + Duration::from_millis(7_100));
        tracker.record_writer_progress(
            &writer_progress(8_000_000, 12.0, 0),
            start + Duration::from_millis(7_150),
        );
        let p5 = tracker
            .snapshot(start + Duration::from_millis(7_200))
            .expect("progress after retry succeeds");
        assert_eq!(p5.bytes_downloaded, 8_000_000);
    }

    #[test]
    fn hls_steady_segments_keep_speed_and_ratio_stable_then_decay_and_recover() {
        let start = Instant::now();
        let mut tracker = ProgressTracker::<u64>::new(start);
        tracker.activate();

        // 6-second HLS segments at 800 KB/s (4,800,000 B every 6 s).
        tracker.record_playlist_target_duration(6.0);

        // Live-edge startup segment written at t = 0.4 s must stay in warmup
        // (`0.0`) rather than spiking to `6.0 / 0.4 = 15.0x`.
        let segment_bytes: u64 = 4_800_000;
        tracker.record_segment_finished(&0, segment_bytes, start + Duration::from_millis(350));
        tracker.record_writer_progress(
            &writer_progress(segment_bytes, 6.0, 0),
            start + Duration::from_millis(400),
        );
        let warmup = tracker
            .snapshot(start + Duration::from_millis(400))
            .expect("startup snapshot");
        assert_eq!(warmup.playback_ratio, 0.0);

        let mut total_bytes: u64 = segment_bytes;
        let mut total_media: f64 = 6.0;

        // Simulate 6 steady segments arriving at 6 s cadence (each fetched over 1 s,
        // followed by a 5 s wait), ticking every 500 ms.
        for seg in 1..=6_u64 {
            let seg_start_ms = seg * 6_000 - 600;
            let seg_end_ms = seg * 6_000 + 400;
            for half_sec in 0..10_u64 {
                let at_ms = (seg - 1) * 6_000 + 900 + half_sec * 500;
                if at_ms >= seg_start_ms {
                    break;
                }
                let snap = tracker
                    .snapshot(start + Duration::from_millis(at_ms))
                    .expect("active snapshot");
                if seg >= 4 {
                    assert!(
                        (650_000..=950_000).contains(&snap.speed_bytes_per_sec),
                        "steady wait at {at_ms}ms: speed={} B/s",
                        snap.speed_bytes_per_sec
                    );
                    assert!(
                        (0.92..=1.08).contains(&snap.playback_ratio),
                        "steady wait at {at_ms}ms: ratio={}",
                        snap.playback_ratio
                    );
                }
            }
            tracker.record_segment_started(seg, start + Duration::from_millis(seg_start_ms));
            tracker.record_segment_progress(
                seg,
                segment_bytes / 2,
                start + Duration::from_millis(seg_start_ms + 500),
            );
            let _ = tracker.snapshot(start + Duration::from_millis(seg_start_ms + 500));
            tracker.record_segment_finished(
                &seg,
                segment_bytes,
                start + Duration::from_millis(seg_end_ms),
            );
            total_bytes += segment_bytes;
            total_media += 6.0;
            tracker.record_writer_progress(
                &writer_progress(total_bytes, total_media, 0),
                start + Duration::from_millis(seg_end_ms),
            );
            let snap = tracker
                .snapshot(start + Duration::from_millis(seg_end_ms))
                .expect("snapshot on segment completion");
            if seg >= 4 {
                assert!(
                    (650_000..=950_000).contains(&snap.speed_bytes_per_sec),
                    "segment {seg} completion: speed={} B/s",
                    snap.speed_bytes_per_sec
                );
                assert!(
                    (0.92..=1.08).contains(&snap.playback_ratio),
                    "segment {seg} completion: ratio={}",
                    snap.playback_ratio
                );
            }
        }

        // Stall completely after t = 36.4 s; speed and ratio must decay to 0.
        let mut last = None;
        for step in 1..=90_u64 {
            last = tracker.snapshot(start + Duration::from_millis(36_400 + step * 500));
        }
        let stalled = last.expect("stalled snapshot");
        assert_eq!(stalled.speed_bytes_per_sec, 0);
        assert_eq!(stalled.playback_ratio, 0.0);

        // Recover after a 5-minute stall: 3 healthy 6 s segments must ramp
        // `playback_ratio` back near 1.0x instead of dividing by the 300 s gap.
        let resume_ms = 336_400_u64;
        let mut recovered = None;
        for idx in 0..3_u64 {
            let at = start + Duration::from_millis(resume_ms + idx * 6_000);
            total_bytes += segment_bytes;
            total_media += 6.0;
            tracker.record_segment_finished(&(100 + idx), segment_bytes, at);
            tracker.record_writer_progress(&writer_progress(total_bytes, total_media, 0), at);
            recovered = tracker.snapshot(at);
            if idx == 1 {
                let mid = recovered.as_ref().expect("mid-recovery snapshot");
                assert!(
                    mid.playback_ratio > 0.3,
                    "post-stall recovery must ramp smoothly, got {}",
                    mid.playback_ratio
                );
            }
        }
        let recovered = recovered.expect("recovered snapshot");
        assert!(
            recovered.playback_ratio >= 0.85,
            "3 segments after stall should restore healthy ratio, got {}",
            recovered.playback_ratio
        );
    }

    #[test]
    fn high_frequency_updates_do_not_starve_sliding_window_eviction() {
        let start = Instant::now();
        let mut tracker = ProgressTracker::<u64>::new(start);
        tracker.activate();

        // Continuous 100 ms updates (< MIN_SAMPLE_SPACING_SECS): 2 MB/s for 20 s,
        // then step down to 500 KB/s for 20 s.
        let mut bytes: u64 = 0;
        let mut media: f64 = 0.0;
        for step in 1..=400_u64 {
            let at = start + Duration::from_millis(step * 100);
            let step_bytes = if step <= 200 { 200_000 } else { 50_000 };
            bytes += step_bytes;
            media += 0.1;
            tracker.record_writer_progress(&writer_progress(bytes, media, 0), at);
            if step % 5 == 0 {
                let _ = tracker.snapshot(at);
            }
        }

        let snap = tracker
            .snapshot(start + Duration::from_secs(40))
            .expect("snapshot after bitrate drop");
        assert!(
            (450_000..=550_000).contains(&snap.speed_bytes_per_sec),
            "expected ~500 KB/s trailing window speed (not 1.25 MB/s lifetime average), got {}",
            snap.speed_bytes_per_sec
        );
        assert!(
            (0.95..=1.05).contains(&snap.playback_ratio),
            "expected ~1.0x ratio, got {}",
            snap.playback_ratio
        );
    }

    #[test]
    fn stale_in_flight_entries_and_quiet_window_reanchor_prevent_drift() {
        let start = Instant::now();
        let mut tracker = ProgressTracker::<u64>::new(start);
        tracker.activate();

        // Segment 1 starts streaming and dies mid-body without RetryScheduled/ResourceFinished.
        tracker.record_segment_started(1, start + Duration::from_secs(1));
        tracker.record_segment_progress(1, 500_000, start + Duration::from_secs(1));
        let p1 = tracker
            .snapshot(start + Duration::from_secs(2))
            .expect("progress with live segment");
        assert_eq!(p1.bytes_downloaded, 500_000);

        // Segment 2 completes over the network (2 MB) after IN_FLIGHT_STALE_TIMEOUT;
        // stale entry 1 must be evicted rather than adding 500 KB on top of segment 2.
        tracker.record_segment_finished(&2, 2_000_000, start + Duration::from_secs(35));
        tracker.record_writer_progress(
            &writer_progress(2_000_000, 4.0, 0),
            start + Duration::from_secs(35),
        );
        let p2 = tracker
            .snapshot(start + Duration::from_secs(35))
            .expect("progress after stale eviction");
        assert_eq!(p2.bytes_downloaded, 2_000_000);

        // Lag drops a segment's `ResourceFinished`; writer writes 4 MB, then after
        // `QUIET_REANCHOR_INTERVAL` with nothing in flight, network accounting
        // re-anchors to written bytes so the next segment's in-flight progress shows immediately.
        tracker.record_segment_started(3, start + Duration::from_secs(36));
        tracker.record_segment_progress(3, 100_000, start + Duration::from_secs(36));
        tracker.record_lagged(start + Duration::from_secs(36));
        tracker.record_writer_progress(
            &writer_progress(4_000_000, 8.0, 0),
            start + Duration::from_secs(37),
        );
        let _ = tracker.snapshot(start + Duration::from_secs(38));
        tracker.record_segment_started(4, start + Duration::from_secs(39));
        tracker.record_segment_progress(4, 300_000, start + Duration::from_secs(39));
        let p3 = tracker
            .snapshot(start + Duration::from_secs(40))
            .expect("progress after quiet re-anchor");
        assert_eq!(p3.bytes_downloaded, 4_300_000);
    }
}
