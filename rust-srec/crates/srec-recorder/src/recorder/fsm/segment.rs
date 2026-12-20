//! Segment discard policy, format-change exemption, paired video/danmu
//! synchronization, and FIFO `CollectionStopped` drain guards.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use jiff::Timestamp;

use crate::danmu::DanmuControlEvent;
use crate::downloader::DownloadStopCause;
use crate::downloader::engine::DownloadProgress;
use crate::session::{OfflineSignal, TerminalCause};
use crate::streamer::download_failure_threshold;
use srec_core::domain::StreamerState;

use super::schedule;
use super::state::{
    AttemptPhase, DanmuSessionState, FsmEffect, MonitorPhase, OpenVideoSegment, PendingDbKind,
    SessionSlot, StepContext, StopDanmu, StreamerFsm,
};
use super::stop::request_stop_open_attempt;
use crate::recorder::ports::{
    DanmuCloseSegmentSpec, DanmuSegmentRecord, DanmuStopKind, DanmuStopResult, DbCommitOp,
    PipelineNotification, VideoSegmentRecord,
};

/// Minimum sustained download bytes (8 MiB) required for a progress heartbeat
/// to clear transient streamer error state when no segment has completed yet.
pub const RECOVERY_PROGRESS_MIN_BYTES: u64 = 8 * 1024 * 1024;

/// Decide whether a completed video segment should be discarded for being
/// smaller than `min_segment_size_bytes`.
///
/// Segments closed for an intentional mid-stream split (codec/resolution
/// change, manual cut, or live title change) are exempt because they contain
/// active broadcast continuity rather than stray start/end clips.
pub fn should_discard_segment(
    effective_size_bytes: u64,
    min_segment_size_bytes: u64,
    split_by_format_change: bool,
) -> bool {
    min_segment_size_bytes > 0
        && effective_size_bytes < min_segment_size_bytes
        && !split_by_format_change
}

/// Derive the paired danmu `.xml` path from a video segment path.
pub fn paired_danmu_path(video_segment_path: &str) -> String {
    let mut path = PathBuf::from(video_segment_path);
    path.set_extension("xml");
    path.to_string_lossy().into_owned()
}

/// Whether a download progress heartbeat proves healthy recording recovery.
pub fn should_record_recovery_from_progress(progress: &DownloadProgress) -> bool {
    progress.segments_completed > 0
        || (progress.bytes_downloaded >= RECOVERY_PROGRESS_MIN_BYTES
            && progress.speed_bytes_per_sec > 0)
}

/// Per-session guard coordinating video/danmu segment discard ordering until
/// both the download has ended and danmu `CollectionStopped` has drained.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionSegmentGuard {
    pub session_id: String,
    /// Video segment indices discarded because they were below `min_segment_size_bytes`,
    /// retained to suppress trailing `DanmuSegmentCompleted` events until `CollectionStopped`.
    pub discarded_segments: HashSet<u32>,
    /// Video segments that started but have not completed, so whether they are
    /// kept or discarded is not known yet.
    pub undecided_video_segments: HashSet<u32>,
    /// Danmu segments that finished before their paired video segment was
    /// decided (e.g. on `StreamClosed` or a transport error). They are neither
    /// persisted nor sent to the pipeline until the video side keeps them, so a
    /// discarded video never leaves a pipeline running on its deleted XML.
    pub held_danmu_segments: HashMap<u32, DanmuSegmentRecord>,
    pub download_ended: bool,
    pub danmu_stopped: bool,
}

/// What to do with a danmu segment that just finished.
#[derive(Debug)]
pub enum DanmuSegmentDisposition {
    /// The paired video segment was discarded: delete the XML.
    Discard(DanmuSegmentRecord),
    /// The paired video segment is still recording; the guard holds the record.
    Held,
    /// Persist the record and notify the pipeline now.
    Release(DanmuSegmentRecord),
}

impl SessionSegmentGuard {
    /// Create a fresh segment guard for `session_id` starting idle (`download_ended`
    /// and `danmu_stopped` both `true` until an attempt or danmu collector starts).
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            download_ended: true,
            danmu_stopped: true,
            ..Self::default()
        }
    }

    /// Record that a video segment started recording.
    pub fn mark_video_started(&mut self, segment_index: u32) {
        self.undecided_video_segments.insert(segment_index);
    }

    /// Record a video-side discard decision. Returns the danmu segment held
    /// for it, whose XML now needs deleting.
    pub fn mark_video_discarded(&mut self, segment_index: u32) -> Option<DanmuSegmentRecord> {
        self.discarded_segments.insert(segment_index);
        self.undecided_video_segments.remove(&segment_index);
        self.held_danmu_segments.remove(&segment_index)
    }

    /// Record a video-side accepted segment. Returns the danmu segment held for
    /// it, which can now be persisted and sent to the pipeline.
    pub fn mark_video_kept(&mut self, segment_index: u32) -> Option<DanmuSegmentRecord> {
        self.undecided_video_segments.remove(&segment_index);
        self.held_danmu_segments.remove(&segment_index)
    }

    /// Decide what to do with a danmu segment that just finished.
    pub fn on_danmu_segment_completed(
        &mut self,
        record: DanmuSegmentRecord,
    ) -> DanmuSegmentDisposition {
        let segment_index = record.segment_index;
        if self.discarded_segments.contains(&segment_index) {
            return DanmuSegmentDisposition::Discard(record);
        }
        if self.undecided_video_segments.contains(&segment_index) {
            self.held_danmu_segments.insert(segment_index, record);
            return DanmuSegmentDisposition::Held;
        }
        DanmuSegmentDisposition::Release(record)
    }

    /// Mark the download ended. Video segments that never completed will not
    /// be decided any more, so their held danmu segments are returned (in
    /// segment order) to be released.
    pub fn end_download(&mut self) -> Vec<DanmuSegmentRecord> {
        self.download_ended = true;
        self.undecided_video_segments.clear();
        let mut held: Vec<_> = std::mem::take(&mut self.held_danmu_segments)
            .into_values()
            .collect();
        held.sort_by_key(|record| record.segment_index);
        held
    }

    /// Whether the guard can be safely evicted (both download and danmu drained).
    pub fn is_drained(&self) -> bool {
        self.download_ended && self.danmu_stopped
    }
}

/// Input bundle for a newly started video segment passed to segment processing.
pub(super) struct SegmentStartedInput {
    pub attempt_id: u64,
    pub session_id: String,
    pub segment_index: u32,
    pub segment_path: String,
    pub started_at: Timestamp,
}

/// Input bundle for a completed video segment passed to segment processing.
pub(super) struct VideoSegmentInput {
    pub attempt_id: u64,
    pub session_id: String,
    pub segment_index: u32,
    pub segment_path: String,
    pub started_at: Option<Timestamp>,
    pub completed_at: Timestamp,
    pub duration_secs: f64,
    pub size_bytes: u64,
    pub effective_size_bytes: u64,
    pub split_reason_code: Option<String>,
    pub split_reason_details_json: Option<String>,
    pub split_by_format_change: bool,
}

impl StreamerFsm {
    /// Handle `SegmentStarted`: refresh activity for the current attempt,
    /// clear `last_error` if set, and start the paired danmu XML segment.
    pub(super) fn on_segment_started(
        &mut self,
        ctx: StepContext,
        input: SegmentStartedInput,
        effects: &mut Vec<FsmEffect>,
    ) {
        let SegmentStartedInput {
            attempt_id,
            session_id,
            segment_index,
            segment_path,
            started_at,
        } = input;
        let is_current = self.matches_current_attempt(&session_id, attempt_id);
        if is_current {
            if let MonitorPhase::LiveWatchdog {
                last_activity_at, ..
            } = &mut self.monitor
            {
                *last_activity_at = ctx.now;
            }
            if !self.errors.is_disabled(ctx.wall_now) && self.errors.has_last_error() {
                self.errors.clear_last_error();
                self.enqueue_or_dispatch_db(
                    PendingDbKind::ClearLastError,
                    DbCommitOp::ClearLastError {
                        streamer_id: self.streamer_id.clone(),
                    },
                    effects,
                );
            }
        }

        if is_current
            && let SessionSlot::Open(open) = &mut self.session
            && open.session_id == session_id
        {
            open.open_video_segment = Some(OpenVideoSegment {
                segment_index,
                segment_path: segment_path.clone(),
                started_at,
            });
        }

        if let Some(guard) = self.segment_guard_if_present_mut(&session_id) {
            guard.mark_video_started(segment_index);
        }

        let danmu_active = matches!(
            &self.session,
            SessionSlot::Open(open)
                if open.session_id == session_id
                    && matches!(
                        open.danmu,
                        DanmuSessionState::Starting | DanmuSessionState::Running { .. }
                    )
        );
        if danmu_active {
            effects.push(FsmEffect::StartDanmuSegment {
                session_id,
                segment_index,
                video_segment_path: segment_path,
                started_at,
            });
        }
    }

    /// Handle `SegmentCompleted`.
    ///
    /// Session-level segment persistence is strictly decoupled from attempt
    /// generation control: even if `attempt_id` is stale or the actor is in
    /// `Stopping` / already ended the session, a non-discarded trailing segment
    /// is still persisted to `session_segments` and forwarded to the pipeline.
    pub(super) fn on_segment_completed(
        &mut self,
        ctx: StepContext,
        input: VideoSegmentInput,
        effects: &mut Vec<FsmEffect>,
    ) {
        let is_current = self.matches_current_attempt(&input.session_id, input.attempt_id);
        if is_current
            && let MonitorPhase::LiveWatchdog {
                last_activity_at, ..
            } = &mut self.monitor
        {
            *last_activity_at = ctx.now;
        }

        if let SessionSlot::Open(open) = &mut self.session
            && open.session_id == input.session_id
            && open
                .open_video_segment
                .as_ref()
                .is_some_and(|segment| segment.segment_index == input.segment_index)
        {
            open.open_video_segment = None;
        }

        let discard = should_discard_segment(
            input.effective_size_bytes,
            self.config.min_segment_size_bytes,
            input.split_by_format_change,
        );

        let danmu_open_for_session = matches!(
            &self.session,
            SessionSlot::Open(open)
                if open.session_id == input.session_id
                    && !matches!(open.danmu, DanmuSessionState::Off)
        ) || self
            .draining_segment_guards
            .get(&input.session_id)
            .is_some_and(|guard| !guard.danmu_stopped);

        if discard {
            let held_danmu = self
                .segment_guard_if_present_mut(&input.session_id)
                .and_then(|guard| guard.mark_video_discarded(input.segment_index));

            if danmu_open_for_session {
                effects.push(FsmEffect::CloseDanmuSegment(DanmuCloseSegmentSpec {
                    session_id: input.session_id.clone(),
                    segment_index: input.segment_index,
                    discard: true,
                }));
            }

            // A held danmu segment was never persisted or sent to the
            // pipeline, so deleting its XML is enough. Otherwise its row may
            // already exist, because it was released without waiting (the
            // guard was evicted, the actor was replaced, or the download ended
            // before this segment completed); the removal is idempotent.
            let (danmu_path, remove_row) = match held_danmu {
                Some(held) => (held.output_path, false),
                None => (paired_danmu_path(&input.segment_path), true),
            };
            effects.push(FsmEffect::DeleteDiscardedFiles {
                video_path: Some(input.segment_path),
                danmu_path: Some(danmu_path.clone()),
            });
            if remove_row {
                effects.push(FsmEffect::RemoveDanmuSegmentOutput {
                    session_id: input.session_id,
                    danmu_path,
                });
            }
            return;
        }

        if is_current {
            self.network_failures.note_successful_segment();
            if let SessionSlot::Open(open) = &mut self.session
                && open.session_id == input.session_id
                && let Some(cdn_key) = open.cdn_failover.on_media_delivered()
            {
                effects.push(FsmEffect::ClearCdnHealth {
                    streamer_id: self.streamer_id.clone(),
                    cdn_key: Some(cdn_key),
                });
            }
        }

        let held_danmu = self
            .segment_guard_if_present_mut(&input.session_id)
            .and_then(|guard| guard.mark_video_kept(input.segment_index));

        if danmu_open_for_session {
            effects.push(FsmEffect::CloseDanmuSegment(DanmuCloseSegmentSpec {
                session_id: input.session_id.clone(),
                segment_index: input.segment_index,
                discard: false,
            }));
        }

        effects.push(FsmEffect::PersistVideoSegment(VideoSegmentRecord {
            session_id: input.session_id.clone(),
            streamer_id: self.streamer_id.clone(),
            segment_index: input.segment_index,
            segment_path: input.segment_path.clone(),
            started_at: input.started_at,
            completed_at: input.completed_at,
            duration_secs: input.duration_secs,
            size_bytes: input.size_bytes,
            split_reason_code: input.split_reason_code,
            split_reason_details_json: input.split_reason_details_json,
        }));

        effects.push(FsmEffect::NotifyPipeline(
            PipelineNotification::VideoSegmentCompleted {
                session_id: input.session_id,
                streamer_id: self.streamer_id.clone(),
                segment_index: input.segment_index,
                path: PathBuf::from(input.segment_path),
                auto_thumbnail_candidate: input.segment_index == 0,
            },
        ));

        if let Some(held) = held_danmu {
            self.release_danmu_segment(held, effects);
        }

        if is_current
            && self.errors.has_transient_error_state()
            && !matches!(
                self.monitor,
                MonitorPhase::Stopping(_) | MonitorPhase::Terminated
            )
        {
            self.schedule_clear_errors_live(ctx, effects);
        }
    }

    /// Handle a throttled `DownloadHeartbeat` for the active attempt.
    pub(super) fn on_download_heartbeat(
        &mut self,
        ctx: StepContext,
        session_id: &str,
        download_id: &str,
        progress: Option<&DownloadProgress>,
        effects: &mut Vec<FsmEffect>,
    ) {
        let matches = matches!(
            &self.session,
            SessionSlot::Open(open)
                if open.session_id == session_id
                    && matches!(
                        &open.attempt,
                        super::state::AttemptPhase::Running { download_id: current, .. }
                            if current == download_id
                    )
        );
        if !matches {
            return;
        }
        if let MonitorPhase::LiveWatchdog {
            last_activity_at, ..
        } = &mut self.monitor
        {
            *last_activity_at = ctx.now;
        }
        if progress.is_some_and(should_record_recovery_from_progress) {
            if let SessionSlot::Open(open) = &mut self.session
                && open.session_id == session_id
                && let Some(cdn_key) = open.cdn_failover.on_media_delivered()
            {
                effects.push(FsmEffect::ClearCdnHealth {
                    streamer_id: self.streamer_id.clone(),
                    cdn_key: Some(cdn_key),
                });
            }
            if self.errors.has_transient_error_state()
                && !matches!(
                    self.monitor,
                    MonitorPhase::Stopping(_) | MonitorPhase::Terminated
                )
            {
                self.schedule_clear_errors_live(ctx, effects);
            }
        }
    }

    /// Handle `DanmuCollectionStarted`.
    pub(super) fn on_danmu_collection_started(
        &mut self,
        session_id: String,
        effects: &mut Vec<FsmEffect>,
    ) {
        if let SessionSlot::Open(open) = &mut self.session
            && open.session_id == session_id
        {
            open.danmu = DanmuSessionState::Running {
                link_down_since: None,
            };
            open.segment_guard.danmu_stopped = false;
            // The segment's own `StartDanmuSegment` is dropped when it ran
            // before the collector was registered. The runner ignores this
            // replay when that start did arrive, or when a later segment's
            // start overtakes it.
            if let Some(segment) = &open.open_video_segment {
                effects.push(FsmEffect::StartDanmuSegment {
                    session_id: session_id.clone(),
                    segment_index: segment.segment_index,
                    video_segment_path: segment.segment_path.clone(),
                    started_at: segment.started_at,
                });
            }
        }
        effects.push(FsmEffect::NotifyPipeline(
            PipelineNotification::DanmuCollectionStarted {
                session_id,
                streamer_id: self.streamer_id.clone(),
            },
        ));
    }

    /// Handle `DanmuSegmentCompleted` through the session segment discard guard.
    pub(super) fn on_danmu_segment_completed(
        &mut self,
        session_id: String,
        segment_index: u32,
        output_path: String,
        message_count: u64,
        size_bytes: u64,
        effects: &mut Vec<FsmEffect>,
    ) {
        let record = DanmuSegmentRecord {
            session_id,
            streamer_id: self.streamer_id.clone(),
            segment_index,
            output_path,
            message_count,
            size_bytes,
        };
        let disposition = match self.segment_guard_if_present_mut(&record.session_id) {
            Some(guard) => guard.on_danmu_segment_completed(record),
            None => DanmuSegmentDisposition::Release(record),
        };
        match disposition {
            DanmuSegmentDisposition::Discard(record) => {
                effects.push(FsmEffect::DeleteDiscardedFiles {
                    video_path: None,
                    danmu_path: Some(record.output_path),
                });
            }
            DanmuSegmentDisposition::Held => {}
            DanmuSegmentDisposition::Release(record) => {
                self.release_danmu_segment(record, effects);
            }
        }
    }

    /// Persist a finished danmu segment and send it to the pipeline.
    fn release_danmu_segment(&self, record: DanmuSegmentRecord, effects: &mut Vec<FsmEffect>) {
        let notification = PipelineNotification::DanmuSegmentCompleted {
            session_id: record.session_id.clone(),
            streamer_id: record.streamer_id.clone(),
            segment_index: record.segment_index,
            path: PathBuf::from(&record.output_path),
            message_count: record.message_count,
        };
        effects.push(FsmEffect::PersistDanmuSegment(record));
        effects.push(FsmEffect::NotifyPipeline(notification));
    }

    /// Record a mid-session title change on the matching open session (`None`
    /// targets any currently open session) and, when configured and a video
    /// segment is open on a running attempt, request a lossless split.
    pub(super) fn apply_open_session_title_change(
        &mut self,
        ctx: StepContext,
        session_id: Option<&str>,
        new_title: &str,
        effects: &mut Vec<FsmEffect>,
    ) {
        let new_title = new_title.trim();
        if new_title.is_empty() {
            return;
        }
        if let SessionSlot::Open(open) = &mut self.session
            && session_id.is_none_or(|id| open.session_id == id)
            && open.title.trim() != new_title
        {
            let updated = new_title.to_owned();
            let previous_title = std::mem::replace(&mut open.title, updated.clone());
            let sid = open.session_id.clone();
            if self.config.split_on_title_change
                && open.open_video_segment.is_some()
                && let AttemptPhase::Running { download_id, .. } = &open.attempt
            {
                effects.push(FsmEffect::SplitOnTitleChange {
                    download_id: download_id.clone(),
                    from: previous_title.trim().to_owned(),
                    to: updated.clone(),
                });
            }
            self.enqueue_or_dispatch_db(
                PendingDbKind::AddSessionTitle,
                DbCommitOp::AddSessionTitle {
                    session_id: sid,
                    title: updated,
                    now: ctx.wall_now,
                },
                effects,
            );
        }
    }

    /// Handle `DanmuControl` (`RoomInfoChanged` title update or `StreamClosed`).
    pub(super) fn on_danmu_control(
        &mut self,
        ctx: StepContext,
        session_id: String,
        control: DanmuControlEvent,
        effects: &mut Vec<FsmEffect>,
    ) {
        match control {
            DanmuControlEvent::RoomInfoChanged {
                title: Some(new_title),
                ..
            } => {
                self.apply_open_session_title_change(ctx, Some(&session_id), &new_title, effects);
            }
            DanmuControlEvent::StreamClosed { .. } => {
                if !self.config.end_stream_on_danmu_stream_closed {
                    return;
                }
                if matches!(
                    self.monitor,
                    MonitorPhase::Stopping(_) | MonitorPhase::Terminated
                ) {
                    return;
                }
                // A delayed `StreamClosed` from an older session must never
                // tear down a successor session.
                let was_in_hysteresis = match &mut self.session {
                    SessionSlot::Open(open) if open.session_id == session_id => {
                        let was_hysteresis = open.quiet_period.take().is_some();
                        request_stop_open_attempt(
                            open,
                            DownloadStopCause::DanmuStreamClosed,
                            effects,
                        );
                        was_hysteresis
                    }
                    _ => return,
                };

                self.offline_confirmation.reset();
                self.monitor = schedule::schedule_idle(
                    &self.config,
                    &self.offline_confirmation,
                    false,
                    self.errors.error_count_u32(),
                    None,
                    ctx,
                );

                let clear_errors = self.errors.has_errors();
                let threshold = download_failure_threshold(self.config.offline_check_count);
                let cause = TerminalCause::DefinitiveOffline {
                    signal: OfflineSignal::DanmuStreamClosed,
                };
                self.enqueue_or_dispatch_db(
                    PendingDbKind::EndSession {
                        session_id: Some(session_id.clone()),
                        cause: cause.clone(),
                        via_hysteresis: was_in_hysteresis,
                        from_quiet_period_timer_id: None,
                        sets_offline: true,
                        sets_out_of_schedule: false,
                        clears_errors: clear_errors,
                        for_stop: false,
                    },
                    DbCommitOp::EndSession {
                        streamer_id: self.streamer_id.clone(),
                        streamer_name: self.config.streamer_name.clone(),
                        session_id: Some(session_id),
                        cause,
                        via_hysteresis: was_in_hysteresis,
                        update_streamer_state: Some(StreamerState::NotLive),
                        clear_errors,
                        checks_restored_threshold: Some(threshold),
                        infra_block: None,
                        suppress_offline_notification: false,
                        now: ctx.wall_now,
                    },
                    effects,
                );
            }
            _ => {}
        }
    }

    /// Handle `DanmuReconnecting` while collection is still active.
    pub(super) fn on_danmu_reconnecting(&mut self, ctx: StepContext, session_id: &str) {
        if let SessionSlot::Open(open) = &mut self.session
            && open.session_id == session_id
            && let DanmuSessionState::Running { link_down_since } = &mut open.danmu
        {
            link_down_since.get_or_insert(ctx.now);
        }
    }

    /// Handle `DanmuReconnected`.
    pub(super) fn on_danmu_reconnected(&mut self, session_id: &str) {
        if let SessionSlot::Open(open) = &mut self.session
            && open.session_id == session_id
            && let DanmuSessionState::Running { link_down_since } = &mut open.danmu
        {
            *link_down_since = None;
        }
    }

    /// Handle `DanmuCollectionStopped`: release the FIFO segment discard guard
    /// when download has also ended, forward `DanmuCollectionStopped` to the
    /// pipeline, and advance any active stop state.
    pub(super) fn on_danmu_collection_stopped(
        &mut self,
        ctx: StepContext,
        session_id: String,
        total_count: u64,
        result: DanmuStopResult,
        effects: &mut Vec<FsmEffect>,
    ) {
        let unconfirmed = matches!(result, DanmuStopResult::Unconfirmed { .. });
        // Only the collector this stop waits for settles its danmu leg.
        let settles_stop = matches!(
            &self.monitor,
            MonitorPhase::Stopping(stopping)
                if matches!(&stopping.danmu, StopDanmu::Pending { session_id: awaited } if *awaited == session_id)
        );
        if let SessionSlot::Open(open) = &mut self.session
            && open.session_id == session_id
        {
            if !unconfirmed {
                open.danmu = DanmuSessionState::Off;
                open.segment_guard.danmu_stopped = true;
            }
        } else if let Some(guard) = self.draining_segment_guards.get_mut(&session_id)
            && !unconfirmed
        {
            guard.danmu_stopped = true;
            if guard.is_drained() {
                self.draining_segment_guards.remove(&session_id);
            }
        }

        if matches!(result, DanmuStopResult::Terminated) {
            effects.push(FsmEffect::NotifyPipeline(
                PipelineNotification::DanmuCollectionStopped {
                    session_id,
                    total_count,
                },
            ));
        }

        if settles_stop && let MonitorPhase::Stopping(stopping) = &mut self.monitor {
            if unconfirmed {
                stopping.danmu = StopDanmu::Unconfirmed;
                self.lingering_physical_lease = true;
            } else {
                stopping.danmu = StopDanmu::Confirmed;
            }
            self.advance_stopping(ctx, effects);
        }
    }

    /// Let go of an open session that left `self.session`: park its segment
    /// guard while trailing segments drain, and detach an attempt that has not
    /// reported its end yet, asking it to stop if nothing has.
    pub(super) fn release_open_session(
        &mut self,
        open: Box<super::state::OpenSession>,
        effects: &mut Vec<FsmEffect>,
    ) {
        let open = *open;
        let ended_session = DownloadStopCause::Other("session ended".to_owned());
        match open.attempt {
            AttemptPhase::Starting { attempt_id, .. } => {
                effects.push(FsmEffect::StopAttempt {
                    attempt_id,
                    download_id: None,
                    cause: ended_session.clone(),
                });
                self.detached_attempts.insert(attempt_id, ended_session);
            }
            AttemptPhase::Running {
                attempt_id,
                download_id,
                ..
            } => {
                effects.push(FsmEffect::StopAttempt {
                    attempt_id,
                    download_id: Some(download_id),
                    cause: ended_session.clone(),
                });
                self.detached_attempts.insert(attempt_id, ended_session);
            }
            AttemptPhase::StoppingAttempt {
                attempt_id, cause, ..
            } => {
                self.detached_attempts.insert(attempt_id, cause);
            }
            AttemptPhase::Idle
            | AttemptPhase::WaitingCredentials
            | AttemptPhase::DiagnosingCredentials { .. } => {}
        }
        self.park_segment_guard_if_draining(open.segment_guard);
    }

    /// Park an open session's segment guard into `draining_segment_guards` if
    /// trailing segments or danmu `CollectionStopped` have not finished draining.
    pub(super) fn park_segment_guard_if_draining(&mut self, mut guard: SessionSegmentGuard) {
        if !guard.is_drained() {
            let sid = guard.session_id.clone();
            if let Some(existing) = self.draining_segment_guards.remove(&sid) {
                guard.discarded_segments.extend(existing.discarded_segments);
                guard
                    .undecided_video_segments
                    .extend(existing.undecided_video_segments);
                for (idx, record) in existing.held_danmu_segments {
                    guard.held_danmu_segments.entry(idx).or_insert(record);
                }
                guard.download_ended |= existing.download_ended;
                guard.danmu_stopped |= existing.danmu_stopped;
            }
            if !guard.is_drained() {
                self.draining_segment_guards.insert(sid, guard);
            }
        }
    }

    /// Mark download ended on a session's segment guard, releasing danmu
    /// segments whose video segment never completed and evicting the guard
    /// if drained.
    pub(super) fn mark_guard_download_ended(
        &mut self,
        session_id: &str,
        effects: &mut Vec<FsmEffect>,
    ) {
        let held = if let SessionSlot::Open(open) = &mut self.session
            && open.session_id == session_id
        {
            open.segment_guard.end_download()
        } else if let Some(guard) = self.draining_segment_guards.get_mut(session_id) {
            let held = guard.end_download();
            if guard.is_drained() {
                self.draining_segment_guards.remove(session_id);
            }
            held
        } else {
            Vec::new()
        };
        for record in held {
            self.release_danmu_segment(record, effects);
        }
    }

    fn segment_guard_if_present_mut(
        &mut self,
        session_id: &str,
    ) -> Option<&mut SessionSegmentGuard> {
        if let SessionSlot::Open(open) = &mut self.session
            && open.session_id == session_id
        {
            return Some(&mut open.segment_guard);
        }
        self.draining_segment_guards.get_mut(session_id)
    }

    fn schedule_clear_errors_live(&mut self, ctx: StepContext, effects: &mut Vec<FsmEffect>) {
        // Deduplicate against an already pending/queued `ClearErrors` instead of
        // clearing `self.errors` optimistically before SQLite commits; `commit.rs`
        // clears `self.errors` once `DbCommitOp::ClearErrors` succeeds.
        let already_scheduled = matches!(
            self.pending_db.as_ref().map(|p| &p.kind),
            Some(PendingDbKind::ClearErrors)
        ) || self
            .queued_db
            .iter()
            .any(|q| matches!(q.kind, PendingDbKind::ClearErrors));
        if already_scheduled {
            return;
        }
        let threshold = download_failure_threshold(self.config.offline_check_count);
        self.enqueue_or_dispatch_db(
            PendingDbKind::ClearErrors,
            DbCommitOp::ClearErrors {
                streamer_id: self.streamer_id.clone(),
                streamer_name: self.config.streamer_name.clone(),
                checks_restored_threshold: threshold,
                set_state: Some(StreamerState::Live),
                now: ctx.wall_now,
            },
            effects,
        );
    }

    /// Stop danmu collection for an open session if it is starting or running.
    pub(super) fn stop_open_danmu(
        open: &mut super::state::OpenSession,
        reason: DanmuStopKind,
        effects: &mut Vec<FsmEffect>,
    ) -> bool {
        match open.danmu {
            DanmuSessionState::Starting | DanmuSessionState::Running { .. } => {
                open.danmu = DanmuSessionState::Stopping;
                effects.push(FsmEffect::StopDanmu {
                    session_id: open.session_id.clone(),
                    reason,
                });
                true
            }
            DanmuSessionState::Stopping => true,
            DanmuSessionState::Off => false,
        }
    }
}
