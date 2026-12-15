//! The scheduler reactor: the single task that owns the control plane.
//!
//! Owns the `SegmentStateStore` (never shared, never locked), runs the
//! protocol's [`SegmentPlanner`] on each manifest snapshot, drives bounded
//! fetch-and-process tasks through a `JoinSet`, applies their outcomes, and
//! forwards `AssemblerInput` items downstream via permit-reserve. The loop
//! never blocks: network I/O lives in the spawned tasks, AES in the crypto
//! executor, and every `select!` arm stays live under backpressure.
//!
//! Concurrency is bounded by the dispatch gate's
//! `inflight.len() < max_concurrency` check — the reactor is the sole
//! spawner, so the JoinSet length is the limit; no semaphore needed.

use std::sync::Arc;
use std::time::Instant;

use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::DownloadError;
use crate::session::DownloadEvent;

use super::control::{SegmentPlanner, SourceFailure, TerminalCause};
use super::fetch::{FetchContext, fetch_and_process};
use super::input::{AssemblerInput, PendingQueue};
use super::store::{MediaWindow, SegmentOutcome, SegmentStateStore, StoreConfig};
use super::throttle::RateLimitHolds;

/// Why the reactor stopped. Reported to the runtime for logging; the
/// consumer-visible effect (StreamEnded / nothing / `Err`) is delivered
/// through the assembler channel before this returns.
pub enum Terminal {
    /// Authoritative end drained: every known segment completed,
    /// terminalized, or was skipped, and `AssemblerInput::End` was forwarded.
    AuthoritativeEnd,
    /// Caller-initiated stop. In-flight work aborted, nothing emitted.
    Cancelled,
    /// The assembler dropped its receiver. Surfaced, never swallowed.
    DownstreamClosed,
    /// Watcher failure, task panic, or other pipeline error. The error itself
    /// was forwarded as `AssemblerInput::Fatal`.
    PipelineError(Arc<str>),
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::AuthoritativeEnd => "AuthoritativeEnd",
            Self::Cancelled => "Cancelled",
            Self::DownstreamClosed => "DownstreamClosed",
            Self::PipelineError(_) => "PipelineError([redacted])",
        })
    }
}

pub struct ReactorConfig {
    pub store: StoreConfig,
    pub max_concurrency: usize,
    pub max_pending_payload_bytes: u64,
    pub max_pending_items: usize,
    pub live: bool,
    pub rate_limit_holds: Arc<RateLimitHolds>,
    /// The assembler's emit cursor. Live admission is bounded while output
    /// waits for known rate-limited media; VOD admission is always bounded.
    ///
    /// Media is then admitted only while the segments and bytes beyond the
    /// cursor stay inside the reorder buffer's limits
    /// (`buffer_limits.max_segments` and `max_bytes`, when set). The
    /// assembler skips the segment it waits for once the buffer reaches a
    /// limit, so without this bound a segment that is slow or retried while
    /// later ones complete would be skipped although it is still coming.
    pub emit_cursor: Option<watch::Receiver<u64>>,
}

pub async fn run_reactor<P: SegmentPlanner>(
    mut snapshot_rx: watch::Receiver<P::Snapshot>,
    assembler_tx: mpsc::Sender<AssemblerInput>,
    mut planner: P,
    fetch_ctx: Arc<FetchContext>,
    config: ReactorConfig,
    cancel: CancellationToken,
) -> Terminal {
    let mut store =
        SegmentStateStore::new(config.store.clone(), Arc::clone(&config.rate_limit_holds));
    let mut holds_changed = config.rate_limit_holds.subscribe();
    let mut pending = PendingQueue::new();
    let mut inflight: JoinSet<SegmentOutcome> = JoinSet::new();
    let budget = Arc::clone(&fetch_ctx.budget);
    let max_concurrency = config.max_concurrency.max(1);
    let limits = &fetch_ctx.config.output.buffer_limits;
    let window_segments = u64::try_from(limits.max_segments).unwrap_or(u64::MAX);
    // Download estimates can be off, so stay clear of the assembler's own
    // byte limit.
    let window_bytes = u64::try_from(limits.max_bytes).unwrap_or(u64::MAX) / 5 * 4;
    let mut emit_cursor = config
        .emit_cursor
        .filter(|_| window_segments > 0 || window_bytes > 0);

    // `ending`: a terminal cause was seen — drain known work, then finish.
    // `no_more_inits_queued`: AssemblerInput::NoMoreInits enqueued once all inits finish.
    // `end_queued`: AssemblerInput::End enqueued exactly once.
    let mut ending = false;
    let mut no_more_inits_queued = false;
    let mut end_queued = false;

    // Pipeline-error exits forward the error as Fatal so the consumer sees a
    // terminal Err, not a silent close.
    let mut fatal: Option<DownloadError> = None;

    // The generation-0 snapshot (which for VOD already carries the end) is
    // retained in the channel; process it before entering the loop.
    {
        let snapshot = snapshot_rx.borrow_and_update().clone();
        if let Some(err) = process_snapshot(
            &snapshot,
            &mut planner,
            &mut store,
            &mut pending,
            &mut ending,
        ) {
            let reason: Arc<str> = Arc::from(err.to_string());
            if assembler_tx.send(AssemblerInput::Fatal(err)).await.is_err() {
                debug!("Assembler closed before initial manifest error was delivered");
            }
            return Terminal::PipelineError(reason);
        }
    }

    let terminal = loop {
        // Once the stream is ending and no initialization segment remains in
        // flight or pending retry, notify the assembler so any fMP4 media
        // waiting on a nonexistent map fails instead of stalling the window.
        if ending && !no_more_inits_queued && !store.has_unfinished_inits() {
            pending.push(AssemblerInput::NoMoreInits);
            no_more_inits_queued = true;
        }

        // Authoritative end: enqueue End only once *all lifecycle work is
        // finished* — `has_unfinished_work()` includes future-deadline
        // retries, so a final-window segment waiting on a retry holds the
        // stream open (the retry-deadline arm wakes the loop to run it).
        if ending && !store.has_unfinished_work() {
            if !end_queued {
                pending.push(AssemblerInput::End);
                end_queued = true;
            } else if pending.is_empty() {
                // End has been forwarded; nothing left to do.
                break Terminal::AuthoritativeEnd;
            }
        }

        // Top-up gate: slots ∧ pending-bytes ∧ pending-items. Download bytes
        // gate via the admission reservation inside `next_ready_jobs_within`, not a
        // separate read. This runs while `ending` too — the final window is
        // ready work that must download before the drain above can
        // be satisfied.
        if inflight.len() < max_concurrency
            && pending.payload_bytes() < config.max_pending_payload_bytes
            && pending.len() < config.max_pending_items
        {
            let slots = max_concurrency - inflight.len();
            let window = emit_cursor.as_mut().map(|cursor| {
                let cursor = *cursor.borrow_and_update();
                let bounded = !config.live
                    || config
                        .rate_limit_holds
                        .active_until(cursor, Instant::now())
                        .is_some();
                // A later live hold must account for bytes admitted before it.
                MediaWindow {
                    cursor,
                    segments: if bounded { window_segments } else { 0 },
                    bytes: if bounded { window_bytes } else { 0 },
                }
            });
            let (jobs, admission_inputs) = store.next_ready_jobs_within(
                slots,
                inflight.len(),
                Instant::now(),
                &budget,
                window,
            );
            for input in admission_inputs {
                pending.push(input);
            }
            for job in jobs {
                inflight.spawn(fetch_and_process(job, Arc::clone(&fetch_ctx)));
            }
        }

        // Promote due retries on every pass — not only at admission. If a
        // deadline elapsed while the dispatch gate was closed, the entry must
        // leave the retry heap (it becomes Queued ready work) or
        // `next_retry_deadline` would keep returning a past instant and the
        // retry-wake arm below would complete instantly on every poll,
        // busy-spinning the loop until the gate reopens.
        store.promote_due_retries(Instant::now());

        // `next_retry_deadline` returns None when no retry is pending; the
        // arm is disabled rather than spinning.
        let retry_deadline = store.next_retry_deadline();

        tokio::select! {
            _ = cancel.cancelled() => break Terminal::Cancelled,

            // Discovery. `if !ending` disables this arm once ending starts,
            // so a closed watch (changed() erring forever) cannot hot-loop.
            // Also gated on pending capacity so snapshot-derived pushes
            // cannot grow `pending` unbounded — the watch retains the latest
            // value, nothing is lost while suspended.
            changed = snapshot_rx.changed(),
                if !ending && pending.len() < config.max_pending_items =>
            {
                match changed {
                    Ok(()) => {
                        let snapshot = snapshot_rx.borrow_and_update().clone();
                        if let Some(err) = process_snapshot(
                            &snapshot,
                            &mut planner,
                            &mut store,
                            &mut pending,
                            &mut ending,
                        ) {
                            fatal = Some(err);
                            break Terminal::PipelineError(Arc::from("manifest failure"));
                        }
                    }
                    // Sender dropped WITHOUT a terminal snapshot first: the
                    // watcher died, not a clean end. (An unseen terminal value
                    // is always delivered as Ok before changed() errors.)
                    Err(_) => {
                        if cancel.is_cancelled() {
                            break Terminal::Cancelled;
                        }
                        fatal = Some(planner.failure_error(SourceFailure::Lost));
                        break Terminal::PipelineError(Arc::from("watcher failed"));
                    }
                }
            }

            // Completion: apply_outcome returns the assembler items this
            // outcome implies (Payload on success, TerminalFailed when the
            // store terminalizes). All cross the same ordered boundary.
            Some(joined) = inflight.join_next() => {
                match joined {
                    Ok(outcome) => {
                        let effects = store.apply_outcome(outcome, Instant::now());
                        if let Some(notice) = effects.retry_notice
                            && let Some(events) = &fetch_ctx.events
                        {
                            events.emit(DownloadEvent::RetryScheduled {
                                resource: Some(notice.descriptor.resource_id()),
                                attempt: notice.attempt,
                                delay: notice.delay,
                                reason: notice.reason,
                            });
                        }
                        for item in effects.assembler_inputs {
                            pending.push(item);
                        }
                    }
                    Err(e) if e.is_cancelled() => {}
                    Err(e) => {
                        fatal = Some(DownloadError::Internal {
                            reason: format!("segment task panicked: {e}"),
                        });
                        break Terminal::PipelineError(Arc::from("segment task panicked"));
                    }
                }
            }

            // Forward: only when an item is buffered AND downstream has a
            // permit. Never `send().await` in an arm — that would stall every
            // other arm whenever the assembler is backpressured.
            permit = assembler_tx.reserve(), if !pending.is_empty() => {
                match permit {
                    Ok(permit) => permit.send(pending.pop().expect("guarded non-empty")),
                    Err(_) => break Terminal::DownstreamClosed,
                }
            }

            // The assembler stopped on its own (it ended the stream with an
            // error): nothing more is needed, even with nothing to forward.
            () = assembler_tx.closed(), if pending.is_empty() => {
                // On cancellation the assembler may stop first.
                if cancel.is_cancelled() {
                    break Terminal::Cancelled;
                }
                break Terminal::DownstreamClosed;
            }

            _ = tokio::time::sleep_until(
                tokio::time::Instant::from_std(
                    retry_deadline.unwrap_or_else(|| Instant::now() + std::time::Duration::from_secs(3600))
                )
            ), if retry_deadline.is_some() => {
                // Wake to promote due retries in the next top-up pass.
            }

            // Wake to admit the media the advanced cursor lets in.
            advanced = async {
                match emit_cursor.as_mut() {
                    Some(cursor) => cursor.changed().await.is_ok(),
                    None => std::future::pending().await,
                }
            }, if emit_cursor.is_some() => {
                if !advanced {
                    // The assembler is gone and the loop ends with it; a
                    // closed channel must not wake the loop again.
                    emit_cursor = None;
                }
            }

            Ok(()) = holds_changed.changed() => {}
        }
    };

    match &terminal {
        Terminal::AuthoritativeEnd => {
            info!("reactor finished: authoritative end drained");
        }
        Terminal::Cancelled => {
            debug!("reactor cancelled; aborting in-flight segment tasks");
            // JoinSet drop aborts the spawned tasks (the reason it is a
            // JoinSet and not detached handles).
        }
        Terminal::DownstreamClosed => {
            warn!("assembler channel closed; reactor stopping with error");
        }
        Terminal::PipelineError(reason) => {
            warn!(reason = %crate::redact::redact_diagnostic(reason), "reactor stopping on pipeline error");
        }
    }

    if let Some(err) = fatal {
        let reason: Arc<str> = Arc::from(err.to_string());
        // Buffered output is dropped, not drained, on the error path.
        pending.clear();
        if assembler_tx.send(AssemblerInput::Fatal(err)).await.is_err() {
            debug!("Assembler closed before terminal pipeline error was delivered");
        }
        return Terminal::PipelineError(reason);
    }

    terminal
}

/// Plan and ingest one snapshot. Returns the pipeline error when the snapshot
/// carries a failure cause or the planner reports a reset.
fn process_snapshot<P: SegmentPlanner>(
    snapshot: &P::Snapshot,
    planner: &mut P,
    store: &mut SegmentStateStore,
    pending: &mut PendingQueue,
    ending: &mut bool,
) -> Option<DownloadError> {
    let planned = planner.plan(snapshot);
    match &planned.terminal {
        Some(TerminalCause::Failed(error)) => return Some(error.to_error()),
        // An end snapshot still carries the final window: it is planned and
        // ingested *before* `ending` is set, or its segments are lost.
        Some(TerminalCause::End) | None => {}
    }
    if let Some(kind) = planned.reset {
        // Output continuity cannot be preserved across a reset (the
        // assembler's emit cursor never regresses), so surface it as a
        // terminal pipeline error rather than silently downloading-and-
        // discarding the re-based window forever.
        return Some(planner.failure_error(SourceFailure::Reset(kind)));
    }
    let stats = store.ingest(planned.descriptors, Instant::now());
    debug!(
        generation = planned.generation,
        discovered = stats.discovered,
        refreshed = stats.refreshed,
        deduplicated = stats.deduplicated,
        missing = planned.missing.len(),
        skipped = planned.skipped.len(),
        "snapshot planned"
    );
    for (from_msn, to_msn) in planned.missing {
        pending.push(AssemblerInput::Skipped { from_msn, to_msn });
    }
    for (from_msn, to_msn) in planned.skipped {
        pending.push(AssemblerInput::Skipped { from_msn, to_msn });
    }
    for (from_msn, to_msn) in planned.filtered {
        pending.push(AssemblerInput::Filtered { from_msn, to_msn });
    }
    // Snapshot-derived notices cross the same ordered boundary as payloads,
    // keeping the client channel single-producer.
    for notice in planned.notices {
        pending.push(AssemblerInput::Notice(notice));
    }
    if matches!(planned.terminal, Some(TerminalCause::End)) {
        *ending = true;
    }
    // Prune under the window invariant: only entries below the new window
    // start are eligible (see SegmentStateStore::prune_below).
    if let Some(window) = planned.prune {
        for dropped in store.prune_below(window.start, window.len) {
            pending.push(dropped);
        }
    }
    None
}
