//! Manual file rotation shared by recorders and their ordered media pipelines.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tokio::sync::watch;

use crate::split_reason::SplitReason;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualSplitStatus {
    Idle,
    Pending,
    Finalizing,
    Completed,
    Expired,
    Cancelled,
    Failed,
}

impl ManualSplitStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Pending => "pending",
            Self::Finalizing => "finalizing",
            Self::Completed => "completed",
            Self::Expired => "expired",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    pub fn is_pending(self) -> bool {
        matches!(self, Self::Pending | Self::Finalizing)
    }
}

/// Why the last request expired without a cut. Recorded by the media path
/// while a request waits, so the client can tell "nothing arrived" apart from
/// "media arrived but could not start a playable file".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualSplitExpiryReason {
    /// No media arrived that could be examined as a boundary.
    NoMedia,
    /// Video arrived, but no keyframe with the headers needed to start a file.
    NoKeyframe,
    /// HLS segments arrived, but none was marked as independently decodable.
    NoIndependentSegment,
    /// A boundary was available, but earlier files were still being finalized.
    FinalizationBacklog,
}

impl ManualSplitExpiryReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoMedia => "no_media",
            Self::NoKeyframe => "no_keyframe",
            Self::NoIndependentSegment => "no_independent_segment",
            Self::FinalizationBacklog => "finalization_backlog",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualSplitSnapshot {
    pub supported: bool,
    pub unavailable_reason: &'static str,
    pub request_id: u64,
    pub revision: u64,
    pub status: ManualSplitStatus,
    /// Set only while `status` is `Expired`.
    pub expiry_reason: Option<ManualSplitExpiryReason>,
}

impl Default for ManualSplitSnapshot {
    fn default() -> Self {
        Self {
            supported: false,
            unavailable_reason: "unsupported_recording_mode",
            request_id: 0,
            revision: 0,
            status: ManualSplitStatus::Idle,
            expiry_reason: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ManualSplitError {
    #[error("Lossless cutting is unavailable for this recording")]
    Unavailable,
    #[error("The recording is stopping or has ended")]
    Closed,
}

impl State {
    fn expire(&mut self) {
        self.snapshot.status = ManualSplitStatus::Expired;
        self.snapshot.expiry_reason = Some(
            self.deferral
                .take()
                .unwrap_or(ManualSplitExpiryReason::NoMedia),
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreemptKey {
    Manual(u64),
    SplitCode(&'static str),
}

#[derive(Debug, Clone, Default)]
struct State {
    snapshot: ManualSplitSnapshot,
    deadline: Option<Instant>,
    /// The most recent reason a waiting request was not honoured. Kept out of
    /// the snapshot so per-packet deferrals publish nothing until expiry.
    deferral: Option<ManualSplitExpiryReason>,
    /// Queued mid-stream title change `(from, to)` waiting for a safe boundary.
    /// Kept out of the snapshot so automatic cuts never emit manual-split updates.
    pending_title_change: Option<(String, String)>,
    /// Stream titles absorbed by a manual, format, or limit split so the writer
    /// still opens the next segment with the updated `{title}`.
    preempted_titles: VecDeque<(PreemptKey, String)>,
    closed: bool,
    acquisition_ended: bool,
}

/// One controller per recording attempt. The watch lock serializes request,
/// boundary selection, expiration, and shutdown without crossing an await.
#[derive(Debug)]
pub struct ManualSplitControl {
    state: watch::Sender<State>,
}

impl Default for ManualSplitControl {
    fn default() -> Self {
        Self {
            state: watch::channel(State::default()).0,
        }
    }
}

impl ManualSplitControl {
    pub fn snapshot(&self) -> ManualSplitSnapshot {
        self.state.borrow().snapshot.clone()
    }

    /// Cheap check for media paths that must only inspect boundaries while a
    /// request is waiting.
    pub fn is_pending(&self) -> bool {
        self.state.borrow().snapshot.status == ManualSplitStatus::Pending
    }

    /// Whether either a manual cut or a title-change split is waiting for the
    /// next safe media boundary.
    pub fn has_pending_split(&self) -> bool {
        let state = self.state.borrow();
        state.snapshot.status == ManualSplitStatus::Pending || state.pending_title_change.is_some()
    }

    /// Queue a mid-stream title-change split for the next safe media boundary
    /// without mutating `ManualSplitSnapshot` or waking `ManualSplitUpdates` subscribers.
    ///
    /// Consecutive title updates coalesce while waiting (`A -> B` then `B -> C`
    /// becomes `A -> C`, and reverting `A -> B -> A` cancels the pending cut).
    /// Returns whether a title-change split remains queued after applying this update.
    pub fn request_title_change(&self, from: &str, to: &str) -> bool {
        if from == to {
            return self.state.borrow().pending_title_change.is_some();
        }
        let mut queued = false;
        self.state.send_if_modified(|state| {
            if state.closed || state.acquisition_ended {
                return false;
            }
            state.pending_title_change = match state.pending_title_change.take() {
                Some((orig_from, _)) if orig_from == to => None,
                Some((orig_from, _)) => Some((orig_from, to.to_owned())),
                None => Some((from.to_owned(), to.to_owned())),
            };
            queued = state.pending_title_change.is_some();
            false
        });
        queued
    }

    /// Claim either a waiting manual cut or a queued title-change split at a safe
    /// media boundary. Manual cuts take priority and retain any queued new title
    /// for [`Self::take_split_title`] so the newly opened segment uses it.
    pub fn claim_split(&self) -> Option<SplitReason> {
        if !self.has_pending_split() {
            return None;
        }
        let mut reason = None;
        self.state.send_if_modified(|state| {
            if state.closed || state.acquisition_ended {
                return false;
            }
            let mut modified = false;
            if state.snapshot.status == ManualSplitStatus::Pending {
                if state
                    .deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
                {
                    state.expire();
                    state.deadline = None;
                    state.deferral = None;
                    state.snapshot.revision += 1;
                    modified = true;
                } else {
                    let request_id = state.snapshot.request_id;
                    state.snapshot.status = ManualSplitStatus::Finalizing;
                    state.deadline = None;
                    state.deferral = None;
                    state.snapshot.revision += 1;
                    if let Some((_, to)) = state.pending_title_change.take() {
                        state
                            .preempted_titles
                            .push_back((PreemptKey::Manual(request_id), to));
                    }
                    reason = Some(SplitReason::Manual { request_id });
                    return true;
                }
            }
            reason = state
                .pending_title_change
                .take()
                .map(|(from, to)| SplitReason::TitleChange { from, to });
            modified
        });
        reason
    }

    /// Fold any pending title-change split into an already-occurring boundary
    /// `reason` so the stream does not cut a second time one GOP later, while
    /// retaining the new title for the segment opened after `reason`.
    pub fn absorb_into_split(&self, reason: &SplitReason) {
        if matches!(
            reason,
            SplitReason::EndOfStream | SplitReason::TitleChange { .. }
        ) || self.state.borrow().pending_title_change.is_none()
        {
            return;
        }
        self.state.send_if_modified(|state| {
            if state.closed || state.acquisition_ended {
                return false;
            }
            if let Some((_, to)) = state.pending_title_change.take() {
                let key = match reason {
                    SplitReason::Manual { request_id } => PreemptKey::Manual(*request_id),
                    other => PreemptKey::SplitCode(other.code()),
                };
                state.preempted_titles.push_back((key, to));
            }
            false
        });
    }

    /// Return the new stream title to apply to files opened after `reason`,
    /// whether `reason` is a direct [`SplitReason::TitleChange`] or a manual,
    /// format, or limit split that absorbed a queued title change.
    pub fn take_split_title(&self, reason: &SplitReason) -> Option<String> {
        if let SplitReason::TitleChange { to, .. } = reason {
            return Some(to.clone());
        }
        if self.state.borrow().preempted_titles.is_empty() {
            return None;
        }
        let expected = match reason {
            SplitReason::Manual { request_id } => PreemptKey::Manual(*request_id),
            other => PreemptKey::SplitCode(other.code()),
        };
        let mut matched = None;
        self.state.send_if_modified(|state| {
            if state
                .preempted_titles
                .front()
                .is_some_and(|(key, _)| *key == expected)
            {
                matched = state.preempted_titles.pop_front().map(|(_, title)| title);
            }
            false
        });
        matched
    }

    /// Record why the media path could not honour a waiting request here.
    /// Publishes nothing; the reason is reported if the request expires.
    pub fn defer(&self, reason: ManualSplitExpiryReason) {
        if !self.is_pending() {
            return;
        }
        self.state.send_if_modified(|state| {
            if state.snapshot.status == ManualSplitStatus::Pending {
                state.deferral = Some(reason);
            }
            false
        });
    }

    pub fn enable(&self) {
        self.state.send_if_modified(|state| {
            if state.closed || state.acquisition_ended || state.snapshot.supported {
                return false;
            }
            state.snapshot.supported = true;
            state.snapshot.unavailable_reason = "";
            state.snapshot.revision += 1;
            true
        });
    }

    pub fn request(&self, timeout: Duration) -> Result<ManualSplitSnapshot, ManualSplitError> {
        let mut result = Err(ManualSplitError::Unavailable);
        self.state.send_if_modified(|state| {
            if state.closed || state.acquisition_ended {
                result = Err(ManualSplitError::Closed);
                return false;
            }
            if !state.snapshot.supported {
                return false;
            }
            if state.snapshot.status.is_pending() {
                result = Ok(state.snapshot.clone());
                return false;
            }
            state.snapshot.request_id += 1;
            state.snapshot.status = ManualSplitStatus::Pending;
            state.snapshot.expiry_reason = None;
            state.snapshot.revision += 1;
            state.deadline = Some(Instant::now() + timeout);
            state.deferral = None;
            result = Ok(state.snapshot.clone());
            true
        });
        result
    }

    pub fn complete(&self, request_id: u64) {
        self.state.send_if_modified(|state| {
            if state.closed
                || state.snapshot.request_id != request_id
                || state.snapshot.status != ManualSplitStatus::Finalizing
            {
                return false;
            }
            state.snapshot.status = ManualSplitStatus::Completed;
            state.snapshot.revision += 1;
            true
        });
    }

    pub fn fail(&self, request_id: u64) {
        self.state.send_if_modified(|state| {
            if state.closed
                || state.snapshot.request_id != request_id
                || !state.snapshot.status.is_pending()
            {
                return false;
            }
            state.snapshot.status = ManualSplitStatus::Failed;
            state.snapshot.revision += 1;
            state.deadline = None;
            true
        });
    }

    /// EOF rejects new requests but lets a file already cut finish remuxing.
    pub fn end_acquisition(&self) {
        self.state.send_if_modified(|state| {
            if state.closed || state.acquisition_ended {
                return false;
            }
            state.acquisition_ended = true;
            state.snapshot.supported = false;
            state.snapshot.unavailable_reason = "recording_ended";
            if state.snapshot.status == ManualSplitStatus::Pending {
                state.snapshot.status = ManualSplitStatus::Cancelled;
            }
            state.deadline = None;
            state.pending_title_change = None;
            state.snapshot.revision += 1;
            true
        });
    }

    /// Reject new requests and settle an outstanding request on EOF/stop/error.
    pub fn close(&self, failed: bool) {
        self.state.send_if_modified(|state| {
            if state.closed {
                return false;
            }
            state.closed = true;
            state.deadline = None;
            state.pending_title_change = None;
            state.preempted_titles.clear();
            state.snapshot.supported = false;
            state.snapshot.unavailable_reason = "recording_ended";
            if state.snapshot.status.is_pending() {
                state.snapshot.status = if failed {
                    ManualSplitStatus::Failed
                } else {
                    ManualSplitStatus::Cancelled
                };
            }
            state.snapshot.revision += 1;
            true
        });
    }

    pub fn expire(&self) {
        self.state.send_if_modified(|state| {
            if !state
                .deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                return false;
            }
            state.deadline = None;
            state.expire();
            state.snapshot.revision += 1;
            true
        });
    }

    pub fn updates(&self) -> ManualSplitUpdates {
        ManualSplitUpdates {
            receiver: self.state.subscribe(),
        }
    }
}

pub struct ManualSplitUpdates {
    receiver: watch::Receiver<State>,
}

impl ManualSplitUpdates {
    pub async fn changed(&mut self) -> Result<ManualSplitSnapshot, watch::error::RecvError> {
        self.receiver.changed().await?;
        Ok(self.receiver.borrow_and_update().snapshot.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_coalesce_and_only_the_claimed_request_completes() {
        let control = ManualSplitControl::default();
        assert_eq!(
            control.request(Duration::from_secs(30)),
            Err(ManualSplitError::Unavailable)
        );
        control.enable();
        let first = control.request(Duration::from_secs(30)).unwrap();
        assert_eq!(first, control.request(Duration::from_secs(30)).unwrap());
        assert_eq!(
            control.claim_split(),
            Some(SplitReason::Manual {
                request_id: first.request_id,
            })
        );
        assert_eq!(control.claim_split(), None);
        control.complete(first.request_id + 1);
        assert_eq!(control.snapshot().status, ManualSplitStatus::Finalizing);
        control.complete(first.request_id);
        assert_eq!(control.snapshot().status, ManualSplitStatus::Completed);
        assert!(control.request(Duration::from_secs(30)).unwrap().request_id > first.request_id);
    }

    #[test]
    fn expired_or_cancelled_requests_cannot_cut_later() {
        let control = ManualSplitControl::default();
        control.enable();
        control.request(Duration::ZERO).unwrap();
        assert_eq!(control.claim_split(), None);
        assert_eq!(control.snapshot().status, ManualSplitStatus::Expired);
        control.request(Duration::from_secs(30)).unwrap();
        control.close(false);
        control.enable();
        assert_eq!(control.claim_split(), None);
        assert_eq!(control.snapshot().status, ManualSplitStatus::Cancelled);
        assert_eq!(
            control.request(Duration::from_secs(30)),
            Err(ManualSplitError::Closed)
        );
    }

    #[test]
    fn expiration_without_media_and_writer_failure_are_observable() {
        let control = ManualSplitControl::default();
        control.enable();
        control.request(Duration::ZERO).unwrap();
        control.expire();
        assert_eq!(control.snapshot().status, ManualSplitStatus::Expired);
        let request = control.request(Duration::from_secs(30)).unwrap();
        control.claim_split();
        control.close(true);
        control.complete(request.request_id);
        assert_eq!(control.snapshot().status, ManualSplitStatus::Failed);
    }

    #[test]
    fn expiry_reports_the_latest_deferral_and_a_new_request_clears_it() {
        let control = ManualSplitControl::default();
        control.enable();
        control.defer(ManualSplitExpiryReason::NoKeyframe);
        control.request(Duration::ZERO).unwrap();
        let revision = control.snapshot().revision;
        control.defer(ManualSplitExpiryReason::NoKeyframe);
        control.defer(ManualSplitExpiryReason::NoIndependentSegment);
        assert_eq!(control.snapshot().revision, revision);
        control.expire();
        let expired = control.snapshot();
        assert_eq!(expired.status, ManualSplitStatus::Expired);
        assert_eq!(
            expired.expiry_reason,
            Some(ManualSplitExpiryReason::NoIndependentSegment)
        );

        control.request(Duration::ZERO).unwrap();
        assert_eq!(control.snapshot().expiry_reason, None);
        assert_eq!(control.claim_split(), None);
        assert_eq!(
            control.snapshot().expiry_reason,
            Some(ManualSplitExpiryReason::NoMedia)
        );
    }

    #[test]
    fn eof_rejects_requests_but_allows_an_already_cut_file_to_finalize() {
        let control = ManualSplitControl::default();
        control.enable();
        let request = control.request(Duration::from_secs(30)).unwrap();
        control.claim_split();
        control.end_acquisition();
        control.enable();
        assert!(!control.snapshot().supported);
        assert_eq!(
            control.request(Duration::from_secs(30)),
            Err(ManualSplitError::Closed)
        );
        control.complete(request.request_id);
        assert_eq!(control.snapshot().status, ManualSplitStatus::Completed);
    }

    #[test]
    fn title_change_splits_coalesce_and_preserve_title_across_preemption() {
        let control = ManualSplitControl::default();
        control.enable();
        let initial_revision = control.snapshot().revision;

        assert!(!control.request_title_change("A", "A"));
        assert!(control.request_title_change("A", "B"));
        assert!(control.has_pending_split());
        assert!(!control.is_pending());
        assert_eq!(control.snapshot().revision, initial_revision);

        assert!(control.request_title_change("B", "C"));
        let claimed = control.claim_split().unwrap();
        assert_eq!(
            claimed,
            SplitReason::TitleChange {
                from: "A".into(),
                to: "C".into(),
            }
        );
        assert_eq!(control.take_split_title(&claimed).as_deref(), Some("C"));
        assert!(!control.has_pending_split());
        assert_eq!(control.snapshot().revision, initial_revision);

        // Reverting to the original title before a boundary cancels the pending cut.
        assert!(control.request_title_change("A", "B"));
        assert!(!control.request_title_change("B", "A"));
        assert!(!control.has_pending_split());
        assert_eq!(control.claim_split(), None);
        assert_eq!(control.snapshot().revision, initial_revision);

        // A pending manual cut takes priority at the boundary while retaining the
        // new title for the segment opened after that manual cut.
        assert!(control.request_title_change("A", "B"));
        let req = control.request(Duration::from_secs(30)).unwrap();
        let manual = SplitReason::Manual {
            request_id: req.request_id,
        };
        assert_eq!(control.claim_split(), Some(manual.clone()));
        assert!(!control.has_pending_split());
        assert_eq!(control.claim_split(), None);
        assert_eq!(control.take_split_title(&SplitReason::SizeLimit), None);
        assert_eq!(control.take_split_title(&manual).as_deref(), Some("B"));
        assert_eq!(control.take_split_title(&manual), None);
        control.complete(req.request_id);

        // An upstream format/discontinuity split absorbs a queued title change without
        // emitting a second cut, and surfaces the updated title for that split.
        assert!(control.request_title_change("B", "C"));
        let res_split = SplitReason::ResolutionChange {
            from: (1920, 1080),
            to: (1280, 720),
        };
        control.absorb_into_split(&res_split);
        assert!(!control.has_pending_split());
        assert_eq!(control.claim_split(), None);
        assert_eq!(control.take_split_title(&res_split).as_deref(), Some("C"));

        control.end_acquisition();
        assert!(!control.request_title_change("C", "D"));
    }
}
