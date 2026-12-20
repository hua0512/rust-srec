//! Core state, input, and effect types for [`StreamerFsm`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use jiff::Timestamp;

use crate::credentials::{CredentialBinding, CredentialSnapshot};
use crate::danmu::DanmuControlEvent;
use crate::downloader::engine::{DownloadProgress, DownloadProtocol, EngineType};
use crate::downloader::{AlternateCdnAvailability, DownloadStopCause, DownloadTerminalEvent};
use crate::monitor::StreamInfo;
use crate::session::{EngineKind, TerminalCause};
use srec_core::domain::StreamerState;

use super::error::ErrorTracker;
use super::hysteresis::{OfflineConfirmation, SlidingFailureWindow};
use super::segment::SessionSegmentGuard;
use crate::recorder::ports::{
    ActorStopReason, AttemptStartFailure, AttemptStartSpec, DanmuCloseSegmentSpec,
    DanmuSegmentRecord, DanmuStopKind, DanmuStopResult, DbCommitFailure, DbCommitOp,
    DbCommitOutcome, LiveProbePayload, PipelineNotification, ProbeFailure, ProbePurpose,
    ProbeRequest, ProbeStatus, ResolvedActorConfig, RetirementBounds, StreamerRuntimeView,
    VideoSegmentRecord,
};

/// Explicit clock and deterministic jitter inputs passed to [`StreamerFsm::step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepContext {
    /// Monotonic clock for deadlines, TTLs, and sliding windows.
    pub now: Instant,
    /// Wall-clock timestamp for persisted rows, smart-wake hints, and `disabled_until`.
    pub wall_now: Timestamp,
    /// Polling jitter factor in basis points (`9000..=11000`, representing ±10%).
    pub jitter_bps: u16,
}

impl StepContext {
    /// Create a context with explicit clocks and jitter factor.
    pub fn new(now: Instant, wall_now: Timestamp, jitter_bps: u16) -> Self {
        Self {
            now,
            wall_now,
            jitter_bps,
        }
    }

    /// Create a zero-jitter (`10_000` bps) deterministic context.
    pub fn deterministic(now: Instant, wall_now: Timestamp) -> Self {
        Self {
            now,
            wall_now,
            jitter_bps: 10_000,
        }
    }
}

/// Pure synchronous Sans-IO state machine for a single streamer's recording
/// and monitoring lifecycle.
///
/// Outer monitoring schedule ([`MonitorPhase`]), monitor-side offline
/// confirmation ([`OfflineConfirmation`]), and recording session ownership
/// ([`SessionSlot`]) evolve orthogonally so an active recording can observe
/// offline watchdog signals, hold a bounded non-extending quiet period, and
/// serialize at most one in-flight database commit at a time without blocking
/// stop commands or trailing segment persistence.
#[derive(Debug)]
pub struct StreamerFsm {
    pub streamer_id: String,
    pub config: ResolvedActorConfig,
    pub config_revision: u64,
    /// Outer monitoring schedule phase.
    pub monitor: MonitorPhase,
    /// Orthogonal monitor-side offline confirmation counter.
    pub offline_confirmation: OfflineConfirmation,
    /// Independent session lifecycle slot, including two-phase start handshake
    /// and 60-second retroactive reattribution retention.
    pub session: SessionSlot,
    /// Currently in-flight status or credential recovery probe (at most one).
    pub in_flight_probe: Option<InFlightProbe>,
    /// Currently in-flight database commit operation (at most one).
    pub pending_db: Option<PendingDbOp>,
    /// Queued follow-up database writes waiting for `pending_db` to settle.
    pub(super) queued_db: VecDeque<QueuedDbOp>,
    /// Urgent stop intent deferred while a session-start or other DB commit was in flight.
    pub(super) deferred_stop: Option<StopKind>,
    /// Cold-start reconciliation flag: cleared only after the first applied
    /// `Live` or `Offline` database commit; failed or suppressed writes keep it `true`.
    pub initial_reconcile_pending: bool,
    /// Consecutive check/download error counter and backoff state.
    pub errors: ErrorTracker,
    /// Per-streamer sliding window of Mesio network failures for definitive-offline promotion.
    pub network_failures: SlidingFailureWindow,
    /// Set when a stop deadline elapses before physical download/danmu leases
    /// confirm exit. Prevents starting new downloads or danmu on the same
    /// output until [`FsmInput::PhysicalLeaseReleased`] clears it.
    pub lingering_physical_lease: bool,
    /// Whether the most recent offline probe armed a batch-live watch hint.
    pub batch_live_hint_armed: bool,
    /// A check was requested while a status probe ran. The probe may have
    /// started too early to see what the request reports (a Bigo live push,
    /// say), so an offline result checks again at once.
    pub check_requested_during_probe: bool,
    /// Segment discard/dedupe guards for sessions whose DB row already closed
    /// while trailing download segments or danmu `CollectionStopped` still drain.
    pub(super) draining_segment_guards: HashMap<String, SessionSegmentGuard>,
    /// Attempts whose session ended before they reported their own end, with
    /// the cause they were asked to stop with. They are stopped as soon as
    /// their engine exists, and no new attempt starts until they end.
    pub(super) detached_attempts: HashMap<u64, DownloadStopCause>,
    /// Monotonic sequence counter for `probe_id`, `op_id`, `attempt_id`, and `timer_id`.
    pub next_seq: u64,
}

/// Outer monitoring scheduling phase, orthogonal to [`OfflineConfirmation`] and [`SessionSlot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonitorPhase {
    /// Polling on normal or post-live cadence (or parked when `next_check` is `None`).
    Idle {
        next_check: Option<Instant>,
        /// Present only when `next_check` came from a recurring poll interval
        /// and may be brought forward by a faster config update.
        recurring_interval_ms: Option<u64>,
        /// Saved routine offline poll deadline when a batch-live hint brought a check forward.
        batch_routine_deadline: Option<Instant>,
    },
    /// Streamer was observed live but filtered out.
    Filtered {
        reason: FilteredKind,
        next_check: Instant,
        recurring_interval_ms: Option<u64>,
    },
    /// Current broadcast was refused by the engine (e.g. DRM / unsupported stream).
    /// Suppresses `Live` until a probe observes `Offline`.
    RefusedBroadcast {
        next_check: Instant,
        recurring_interval_ms: Option<u64>,
    },
    /// Waiting out a temporary backoff or infrastructure cooldown.
    ///
    /// Persisted `OutOfSpace` streamers remain dormant at startup; `OutputRootCooldown`
    /// only holds a running actor while an output-root rejection is cooling down or retiring.
    Blocked {
        kind: BlockedKind,
        retry_at: Instant,
    },
    /// Actively monitoring a live session via 5-minute stall detection, 2-hour
    /// watchdog floor, and schedule-end boundary hints.
    LiveWatchdog {
        last_activity_at: Instant,
        next_filter_hint: Option<Timestamp>,
        watchdog_backoff_until: Option<Instant>,
    },
    /// Coordinating physical download/danmu shutdown and final DB commit under a deadline.
    Stopping(StoppingState),
    /// Actor has permanently stopped for this generation.
    Terminated,
}

/// Distinguishes schedule-window filtering (which tears down active recordings
/// and uses smart-wake) from metadata filtering (which never interrupts an
/// active recording).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilteredKind {
    OutOfSchedule { smart_wake: Option<Timestamp> },
    MetadataMismatch,
}

/// Reason the monitor is parked in [`MonitorPhase::Blocked`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockedKind {
    TemporalDisabled,
    OutputRootCooldown,
}

/// Reason the FSM entered [`MonitorPhase::Stopping`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopKind {
    /// User or configuration disabled the streamer (20s deadline; sets
    /// `lingering_physical_lease` on expiry, commits `UserDisabled`).
    Disable,
    /// Recording schedule window closed (20s deadline; sets
    /// `lingering_physical_lease` on expiry, commits `OutOfSchedule`).
    OutOfSchedule { smart_wake: Option<Timestamp> },
    /// Managed credential profile retirement for an exact captured `(session_id, binding)`.
    /// Never commits session end if physical download or danmu fail to confirm stop within 20s.
    CredentialRetire {
        session_id: String,
        binding: CredentialBinding,
    },
    /// Streamer deletion retirement; physical quiescence is tracked independently
    /// of control-plane deadline expiry so `reap_deleted` never runs prematurely.
    Retire { bounds: RetirementBounds },
    /// Process-wide shutdown; preserves open sessions and danmu checkpoints.
    Shutdown,
}

/// Active stop coordination state inside [`MonitorPhase::Stopping`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoppingState {
    pub kind: StopKind,
    pub deadline: Instant,
    pub deadline_expired: bool,
    pub download: StopDownload,
    pub danmu: StopDanmu,
    pub db_end: StopDbEnd,
}

impl StoppingState {
    /// Whether every physical resource that was running when stop started has
    /// confirmed termination without hitting an unconfirmed outcome.
    pub fn physical_confirmed(&self) -> bool {
        self.download == StopDownload::Confirmed && self.danmu == StopDanmu::Confirmed
    }
}

/// The download attempt a stop waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopDownload {
    /// Waiting for this attempt to end, even if its session ends first.
    Pending {
        attempt_id: u64,
    },
    Confirmed,
}

/// The danmu collector a stop waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopDanmu {
    /// Waiting for this session's collector to stop.
    Pending {
        session_id: String,
    },
    Confirmed,
    /// The collector could not confirm that it stopped.
    Unconfirmed,
}

/// The stop's own database end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopDbEnd {
    NotDispatched,
    InFlight,
    /// Committed, failed, or settled with nothing to write.
    Settled {
        failed: bool,
    },
}

/// Independent session ownership slot.
#[derive(Debug)]
pub enum SessionSlot {
    /// No open or recently-ended session tracked in memory.
    None,
    /// Two-phase session start/resume handshake awaiting authoritative SQLite
    /// `session_id`, `started_at`, `Created | ReusedActive | SuppressedInactive`,
    /// and committed `CredentialBinding.epoch`.
    CommittingStart {
        op_id: u64,
        probe_payload: Box<LiveProbePayload>,
        from_hysteresis: bool,
        /// Preserves the open session across hysteresis-resume or stalled re-emit
        /// commits so segment guards, danmu state, and quiet-period handles survive
        /// rollback or suppression.
        prior_open: Option<Box<OpenSession>>,
    },
    /// Authoritative open recording session (`end_time IS NULL` in SQLite).
    Open(Box<OpenSession>),
    /// 60-second retention window for the most recently ended session, enabling
    /// `Disable` to retroactively reattribute ambiguous `via_hysteresis` ends
    /// (`Completed` / `Failed`) to `UserDisabled`.
    RecentlyEnded {
        session_id: String,
        evict_at: Instant,
    },
}

/// A started, not yet completed video segment of an [`OpenSession`].
#[derive(Debug)]
pub struct OpenVideoSegment {
    pub segment_index: u32,
    pub segment_path: String,
    pub started_at: Timestamp,
}

/// Per-session CDN failover state governing bounded zero-media re-probes and
/// per-CDN penalty attribution/clearance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CdnFailoverState {
    /// Consecutive zero-media CDN failovers attempted without entering
    /// `QuietPeriod` / `ErrorTracker` backoff. Reset to `0` once media is
    /// delivered or a new session starts.
    pub startup_burst: u8,
    /// Whether the latest probe exposed alternate same-quality CDNs beyond the
    /// primary stream (and whether any remain untried outside the attempt's
    /// bundled multi-source pool).
    pub alternate_cdn: AlternateCdnAvailability,
    /// Canonical lowercase CDN key of the current attempt's active stream.
    /// Updated when an attempt starts, when a post-slot freshness probe picks
    /// fresh streams, or when an engine fails over to a backup source.
    pub active_cdn: Option<String>,
    /// Whether `active_cdn` has already cleared its CDN cooldown penalty after
    /// proving media delivery on the current source.
    pub active_cdn_cleared: bool,
}

impl CdnFailoverState {
    /// Initialize failover state for a newly opened session.
    #[must_use]
    pub fn new(alternate_cdn: AlternateCdnAvailability) -> Self {
        Self {
            startup_burst: 0,
            alternate_cdn,
            active_cdn: None,
            active_cdn_cleared: false,
        }
    }

    /// Record the starting source metadata when launching a download attempt.
    pub fn on_attempt_starting(
        &mut self,
        active_cdn: Option<String>,
        alternate_cdn: Option<AlternateCdnAvailability>,
    ) {
        if let Some(alternate) = alternate_cdn {
            self.alternate_cdn = alternate;
        }
        self.active_cdn = normalize_cdn_key(active_cdn);
        self.active_cdn_cleared = false;
    }

    /// Update the active source or alternate CDN availability observed for the
    /// current attempt (after a post-slot freshness probe or an in-engine
    /// source failover).
    pub fn on_source_observed(
        &mut self,
        active_cdn: Option<String>,
        alternate_cdn: Option<AlternateCdnAvailability>,
    ) {
        if let Some(alternate) = alternate_cdn {
            self.alternate_cdn = alternate;
        }
        let normalized = normalize_cdn_key(active_cdn);
        if normalized.is_some() {
            if self.active_cdn != normalized {
                self.active_cdn = normalized;
                self.active_cdn_cleared = false;
            }
        } else if alternate_cdn.is_some() {
            self.active_cdn = None;
            self.active_cdn_cleared = false;
        }
    }

    /// Reset the zero-media burst counter after media delivery is observed on a
    /// failing attempt without clearing the failing CDN's penalty.
    pub fn reset_startup_burst(&mut self) {
        self.startup_burst = 0;
    }

    /// Record healthy media delivery on the active source, resetting the
    /// startup failover burst and returning the active CDN key the first time
    /// this source proves healthy so its cooldown penalty can be cleared once.
    pub fn on_media_delivered(&mut self) -> Option<String> {
        self.startup_burst = 0;
        if self.active_cdn_cleared {
            return None;
        }
        let cdn = self.active_cdn.clone()?;
        self.active_cdn_cleared = true;
        Some(cdn)
    }

    /// Whether a zero-media startup failure on `engine_type` may trigger an
    /// immediate bounded re-probe rather than entering `QuietPeriod`.
    #[must_use]
    pub fn can_fast_failover(&self, engine_type: EngineType, max_burst: u8) -> bool {
        if self.startup_burst >= max_burst {
            return false;
        }
        match self.alternate_cdn {
            AlternateCdnAvailability::UntriedAvailable => true,
            AlternateCdnAvailability::BundledOnly => engine_type != EngineType::Mesio,
            AlternateCdnAvailability::None => false,
        }
    }

    /// Consume one bounded zero-media failover slot.
    pub fn consume_fast_failover(&mut self) {
        self.startup_burst = self.startup_burst.saturating_add(1);
    }
}

fn normalize_cdn_key(cdn_key: Option<String>) -> Option<String> {
    cdn_key
        .map(|key| key.trim().to_ascii_lowercase())
        .filter(|key| !key.is_empty())
}

/// Active recording session tracked inside [`SessionSlot::Open`].
#[derive(Debug)]
pub struct OpenSession {
    pub session_id: String,
    pub started_at: Timestamp,
    pub title: String,
    pub credential_binding: Option<CredentialBinding>,
    /// Freshly extracted media bundle from a credential recovery diagnostic (30s TTL).
    pub recovered_media: Option<RecoveredMedia>,
    /// Number of credential diagnostic attempts consumed by this session.
    pub diagnostic_attempts: u32,
    /// Download IDs that have already triggered a credential diagnostic in this session.
    pub diagnosed_download_ids: HashSet<String>,
    /// Download attempt lifecycle state.
    pub attempt: AttemptPhase,
    /// Danmu collection lifecycle state.
    pub danmu: DanmuSessionState,
    /// Non-extending quiet-period backstop armed only on ambiguous engine terminals.
    pub quiet_period: Option<QuietPeriod>,
    /// Per-session guard pairing each danmu segment with its video segment's
    /// keep or discard decision.
    pub segment_guard: SessionSegmentGuard,
    /// The current attempt's video segment that has started and not completed.
    /// Danmu collection can come up after that segment started, when its
    /// `StartDanmuSegment` found no collector to deliver to; collection start
    /// replays this segment's danmu start so it still gets an XML file.
    pub open_video_segment: Option<OpenVideoSegment>,
    /// Whether the session has already used its one automatic retry after a
    /// `CredentialsChanged` startup exit.
    pub credentials_changed_retried: bool,
    /// Per-session CDN failover burst, alternate availability, and active CDN
    /// penalty clearance state.
    pub cdn_failover: CdnFailoverState,
}

/// Media extracted by a successful credential diagnostic for reuse by the next
/// download attempt within [`crate::recorder::fsm::credentials::RECOVERED_MEDIA_TTL`] (30 seconds).
///
/// `Debug` redacts headers, extras, credentials, and stream URLs.
#[derive(Clone)]
pub struct RecoveredMedia {
    pub binding: CredentialBinding,
    pub snapshot: Arc<CredentialSnapshot>,
    pub streams: Vec<StreamInfo>,
    pub media_headers: Option<HashMap<String, String>>,
    pub media_extras: Option<HashMap<String, String>>,
    pub alternate_cdn: AlternateCdnAvailability,
    pub extracted_at: Instant,
}

impl std::fmt::Debug for RecoveredMedia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecoveredMedia")
            .field("binding", &self.binding)
            .field("stream_count", &self.streams.len())
            .field("extracted_at", &self.extracted_at)
            .field("network_material", &"[redacted]")
            .finish()
    }
}

/// Download attempt lifecycle inside an [`OpenSession`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptPhase {
    /// No download attempt currently starting or running.
    Idle,
    /// Startup task in flight (preflight -> slot acquire -> freshness -> engine start).
    Starting {
        attempt_id: u64,
        queued: bool,
        credential_binding: Option<CredentialBinding>,
        /// The lifecycle lane reported room again (`RetryAdmission`) while
        /// this attempt was starting.
        admission_rechecked: bool,
    },
    /// Engine actively recording.
    Running {
        attempt_id: u64,
        download_id: String,
        started_at: Timestamp,
        engine_kind: EngineKind,
        engine_type: EngineType,
        protocol: DownloadProtocol,
    },
    /// Session remains open awaiting usable managed credentials.
    WaitingCredentials,
    /// Waiting out diagnostic backoff or running a `Recovery` probe after an
    /// auth/exit download failure.
    DiagnosingCredentials {
        probe_id: Option<u64>,
        backoff_until: Option<Instant>,
        failed_download_id: String,
        original_cause: TerminalCause,
        original_error: String,
    },
    /// Stop requested for an attempt; awaiting terminal confirmation.
    StoppingAttempt {
        attempt_id: u64,
        download_id: Option<String>,
        /// Reissued with the download id when the engine starts after the
        /// stop was requested.
        cause: DownloadStopCause,
    },
}

/// Danmu collection lifecycle inside an [`OpenSession`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DanmuSessionState {
    Off,
    Starting,
    Running { link_down_since: Option<Instant> },
    Stopping,
}

/// Non-extending quiet-period state armed on ambiguous download terminals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietPeriod {
    pub timer_id: u64,
    pub cause: TerminalCause,
    pub entered_at: Timestamp,
    /// Fixed deadline set once when transitioning `None -> Some`; never extended.
    pub backstop_deadline: Instant,
    /// Bounded remaining offline checks frozen when `backstop_deadline` elapses
    /// while a probe or offline-confirmation sequence is already in flight.
    pub grace_remaining_checks: Option<u32>,
    /// `true` after a timer-expiry DB commit failed and is retrying every 1s
    /// under the same `timer_id`.
    pub retrying_commit: bool,
    /// Next 1-second retry instant while `retrying_commit` is `true`.
    pub next_retry_at: Option<Instant>,
}

/// Metadata tracking the single in-flight probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InFlightProbe {
    pub probe_id: u64,
    pub purpose: ProbePurpose,
}

/// Metadata tracking the single in-flight database commit.
#[derive(Debug)]
pub struct PendingDbOp {
    pub op_id: u64,
    pub kind: PendingDbKind,
}

/// Discriminator describing how to reconcile a [`DbCommitOutcome`] when the
/// in-flight database commit completes.
#[derive(Debug)]
pub enum PendingDbKind {
    StartOrResume,
    ResumeHysteresis,
    EndSession {
        session_id: Option<String>,
        cause: TerminalCause,
        via_hysteresis: bool,
        from_quiet_period_timer_id: Option<u64>,
        sets_offline: bool,
        sets_out_of_schedule: bool,
        clears_errors: bool,
        for_stop: bool,
    },
    EndForCredentialRetirement {
        session_id: String,
    },
    RewriteEndedCause {
        for_stop: bool,
    },
    CommitCredentialBinding {
        session_id: String,
        staged_media: Option<Box<StagedRecoveredMedia>>,
        original_cause: TerminalCause,
        original_error: String,
    },
    RecordTransientError {
        error_message: String,
    },
    ClearErrors,
    ClearLastError,
    RecordFatalError {
        new_state: StreamerState,
    },
    RecordFilteredState,
    AddSessionTitle,
    RecordHysteresisEntered,
}

/// Extracted diagnostic media awaiting the authoritative `CredentialBinding.epoch`
/// returned by [`DbCommitOp::CommitCredentialBinding`].
#[derive(Clone)]
pub struct StagedRecoveredMedia {
    pub snapshot: Arc<CredentialSnapshot>,
    pub streams: Vec<StreamInfo>,
    pub media_headers: Option<HashMap<String, String>>,
    pub media_extras: Option<HashMap<String, String>>,
    pub alternate_cdn: AlternateCdnAvailability,
    pub extracted_at: Instant,
}

impl std::fmt::Debug for StagedRecoveredMedia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StagedRecoveredMedia")
            .field("stream_count", &self.streams.len())
            .field("extracted_at", &self.extracted_at)
            .field("network_material", &"[redacted]")
            .finish()
    }
}

/// A queued database write awaiting completion of the currently in-flight `pending_db`.
#[derive(Debug)]
pub(super) struct QueuedDbOp {
    pub op_id: u64,
    pub kind: PendingDbKind,
    pub op: DbCommitOp,
}

/// Events fed into [`StreamerFsm::step`].
#[derive(Debug, Clone)]
pub enum FsmInput {
    /// Earliest deadline returned by [`StreamerFsm::next_deadline`] elapsed.
    TimerFired,
    /// Immediate status check requested externally (manual API, filter change, etc.).
    CheckNow,
    /// Batch precheck signaled this streamer may be live before its routine poll.
    BatchLiveHint,
    /// Scheduler feedback or recording admission capacity recovered.
    RetryAdmission,
    /// Freshly resolved configuration carrying a monotonic revision fence.
    ConfigUpdated {
        revision: u64,
        config: Box<ResolvedActorConfig>,
    },
    /// Operator or output-root gate cleared this streamer's error state.
    ErrorCleared,
    /// Credential profiles or selection changed for an owner covering this streamer.
    CredentialMaterialChanged,
    /// In-flight probe finished.
    ProbeCompleted {
        probe_id: u64,
        result: std::result::Result<ProbeStatus, ProbeFailure>,
    },
    /// In-flight database commit settled.
    DbCommitted {
        op_id: u64,
        result: std::result::Result<DbCommitOutcome, DbCommitFailure>,
    },
    /// Download attempt entered the slot wait queue.
    AttemptQueued { attempt_id: u64, session_id: String },
    /// Queued download attempt exited the wait queue without starting an engine.
    AttemptDequeued { attempt_id: u64, session_id: String },
    /// The attempt's startup committed this credential binding to its session
    /// before starting the engine, possibly switching accounts.
    AttemptBindingCommitted {
        attempt_id: u64,
        session_id: String,
        binding: CredentialBinding,
    },
    /// The attempt observed a fresh or switched active CDN source (from a
    /// post-slot freshness probe or an in-engine multi-source failover).
    AttemptSourceObserved {
        attempt_id: u64,
        session_id: String,
        cdn_key: Option<String>,
        alternate_cdn: Option<AlternateCdnAvailability>,
    },
    /// Download engine started capturing bytes.
    AttemptStarted {
        attempt_id: u64,
        session_id: String,
        download_id: String,
        engine_type: EngineType,
        protocol: DownloadProtocol,
    },
    /// Startup pipeline aborted before the engine started.
    AttemptStartFailed {
        attempt_id: u64,
        session_id: String,
        reason: AttemptStartFailure,
    },
    /// Throttled progress heartbeat from the active download.
    DownloadHeartbeat {
        session_id: String,
        download_id: String,
        progress: Option<DownloadProgress>,
    },
    /// Engine opened a new output segment file.
    SegmentStarted {
        attempt_id: u64,
        session_id: String,
        download_id: String,
        segment_index: u32,
        segment_path: String,
        started_at: Timestamp,
    },
    /// Engine closed an output segment file.
    ///
    /// Session-level persistence is decoupled from attempt generation control:
    /// even if `attempt_id` is stale or the actor is stopping, a non-discarded
    /// trailing segment is still persisted and forwarded to the pipeline.
    SegmentCompleted {
        attempt_id: u64,
        session_id: String,
        download_id: String,
        segment_index: u32,
        segment_path: String,
        started_at: Option<Timestamp>,
        completed_at: Timestamp,
        duration_secs: f64,
        size_bytes: u64,
        effective_size_bytes: u64,
        split_reason_code: Option<String>,
        split_reason_details_json: Option<String>,
        split_by_format_change: bool,
    },
    /// Download attempt reached its terminal outcome.
    DownloadEnded {
        attempt_id: u64,
        event: DownloadTerminalEvent,
    },
    /// Danmu collector connected and started for `session_id`.
    DanmuCollectionStarted { session_id: String },
    /// Danmu XML segment finalized on disk.
    DanmuSegmentCompleted {
        session_id: String,
        segment_index: u32,
        output_path: String,
        message_count: u64,
        size_bytes: u64,
    },
    /// Danmu platform control signal (room title change or stream closed).
    DanmuControl {
        session_id: String,
        control: DanmuControlEvent,
    },
    /// Danmu collector lost its connection and began reconnecting.
    DanmuReconnecting { session_id: String, attempt: u32 },
    /// Danmu collector reconnected.
    DanmuReconnected {
        session_id: String,
        attempts: u32,
        downtime_secs: u64,
    },
    /// Danmu collector exited on the FIFO coordination channel.
    DanmuCollectionStopped {
        session_id: String,
        total_count: u64,
        result: DanmuStopResult,
    },
    /// A lingering physical download or danmu lease that outlived a stop
    /// deadline has now exited.
    PhysicalLeaseReleased,
    /// User or configuration disabled the streamer.
    Disable,
    /// Retire a specific bound credential profile for a captured open session.
    CredentialRetire {
        session_id: String,
        binding: CredentialBinding,
    },
    /// Retire a streamer marked with `deleted_at` before physical row removal.
    Retire { bounds: RetirementBounds },
    /// Graceful process shutdown.
    Shutdown,
}

/// Side effects emitted synchronously by [`StreamerFsm::step`].
#[derive(Debug, Clone)]
pub enum FsmEffect {
    /// Start an asynchronous status or credential recovery probe.
    SpawnProbe(ProbeRequest),
    /// Cancel an in-flight probe.
    CancelProbe { probe_id: u64 },
    /// Execute a serialized database commit (at most one in flight per actor).
    CommitDb { op_id: u64, op: DbCommitOp },
    /// Launch a supervised download attempt.
    StartAttempt(Box<AttemptStartSpec>),
    /// Request an in-flight or active download attempt to stop.
    StopAttempt {
        attempt_id: u64,
        download_id: Option<String>,
        cause: DownloadStopCause,
    },
    /// Request a lossless segment split on the running download after a title change.
    SplitOnTitleChange {
        download_id: String,
        from: String,
        to: String,
    },
    /// Start a paired danmu XML segment.
    StartDanmuSegment {
        session_id: String,
        segment_index: u32,
        video_segment_path: String,
        started_at: Timestamp,
    },
    /// Close (and optionally discard at source) a paired danmu XML segment.
    CloseDanmuSegment(DanmuCloseSegmentSpec),
    /// Stop danmu collection for a session.
    StopDanmu {
        session_id: String,
        reason: DanmuStopKind,
    },
    /// Remove discarded video and/or danmu files from disk.
    DeleteDiscardedFiles {
        video_path: Option<String>,
        danmu_path: Option<String>,
    },
    /// Reverse-clean a danmu media output row that finished before its paired
    /// video segment was discarded.
    RemoveDanmuSegmentOutput {
        session_id: String,
        danmu_path: String,
    },
    /// Persist a non-discarded video segment into `session_segments`.
    PersistVideoSegment(VideoSegmentRecord),
    /// Persist a non-discarded danmu XML segment into `media_outputs`.
    PersistDanmuSegment(DanmuSegmentRecord),
    /// Deliver one of the five post-commit pipeline notifications.
    NotifyPipeline(PipelineNotification),
    /// Publish an updated read-only runtime view snapshot.
    PublishRuntimeView(StreamerRuntimeView),
    /// Record an ephemeral per-streamer CDN failure penalty before the next probe.
    RecordCdnFailure {
        streamer_id: String,
        cdn_key: String,
    },
    /// Clear ephemeral per-streamer CDN penalties (`Some(cdn)` clears only that
    /// CDN on sustained media; `None` clears the streamer on offline end).
    ClearCdnHealth {
        streamer_id: String,
        cdn_key: Option<String>,
    },
    /// Notify the actor loop / supervisor that this actor has terminated.
    ActorStopped { reason: ActorStopReason },
}
