//! Collection runner for danmu collection sessions.
//!
//! This module provides a state machine for running danmu collection with:
//! - Message buffering and sorting
//! - Segment-based file writing
//! - Reconnection when the chat connection is lost
//! - Periodic buffer flushing

use jiff::Timestamp;
use rand::RngExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use platforms_parser::danmaku::{
    ConnectionConfig, DanmuConnection, DanmuControlEvent, DanmuItem, DanmuProvider, DanmuType,
    message::DanmuMessage,
};

use crate::danmu::XmlDanmuWriter;
use crate::{Error, Result};

use super::events::{CollectionCommand, DanmuAuthentication, DanmuEvent, DanmuEventPublisher};
use super::lifecycle::{CollectionExitReason, CollectionOutcome};
use super::outages::{DanmuOutages, OutageRegistration};
use super::statistics_session::StatisticsSession;
use super::tap::TapRegistration;

/// Configuration constants for the collection runner.
mod config {
    /// Buffer flush interval in milliseconds.
    pub const BUFFER_FLUSH_INTERVAL_MS: u64 = 500;
    /// Maximum number of messages to buffer before forcing a flush.
    pub const MAX_BUFFER_SIZE: usize = 100;
    /// Interval between periodic statistics persists for in-progress sessions.
    pub const STATS_PERSIST_INTERVAL_SECS: u64 = 60;
    /// Interval between aggregator checkpoints. Slower than the statistics
    /// persist because the checkpoint is a much larger blob; a crash costs up to
    /// this much *resume fidelity* while the published statistics stay on the
    /// faster cadence.
    pub const CHECKPOINT_INTERVAL_SECS: u64 = 300;
    /// Delay before the first reconnect attempt, doubling per attempt.
    pub const RECONNECT_BASE_DELAY_MS: u64 = 1_000;
    /// Ceiling for the exponential reconnect back-off.
    pub const RECONNECT_MAX_DELAY_MS: u64 = 60_000;
    /// How long a link may stay down before `DanmuEvent::LinkDown` is emitted
    /// once for the outage. Reconnecting continues regardless; this only marks
    /// the point where an outage is worth an operator's attention.
    pub const RECONNECT_ALERT_AFTER_SECS: u64 = 300;
}

/// Exponential back-off before reconnect `attempt` (counted from 1), doubling
/// from `RECONNECT_BASE_DELAY_MS` up to `RECONNECT_MAX_DELAY_MS`. Up to a
/// quarter is added at random, so links a platform dropped together do not all
/// return at once.
pub fn reconnect_delay(attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(6);
    let millis = config::RECONNECT_BASE_DELAY_MS << shift;
    let jitter = rand::rng().random_range(0..=millis / 4);
    Duration::from_millis((millis + jitter).min(config::RECONNECT_MAX_DELAY_MS))
}

/// Result of command handling - indicates whether to continue or stop.
#[derive(Debug, PartialEq)]
pub(crate) enum CommandResult {
    /// Continue running the collection loop.
    Continue,
    /// Stop the collection loop.
    Stop(CollectionExitReason),
}

/// Transport state for the item channel handed over by `DanmuProvider::connect`.
enum Link {
    /// The connection is open or being opened.
    Up(mpsc::Receiver<DanmuItem>),
    /// The connection is gone. `retry_at` gates the next `DanmuProvider::connect`.
    Down { retry_at: Instant },
}

/// What the run loop woke up for.
///
/// `select!` only *produces* one of these; every handler runs after the
/// `select!` block has ended. That keeps the borrow of `Link` taken by
/// `next_link_event` from overlapping the `&mut self` the handlers need.
enum LoopEvent {
    Command(Option<CollectionCommand>),
    Cancelled,
    Flush,
    Persist,
    Checkpoint,
    Item(DanmuItem),
    /// The item channel closed: the provider's transport is finished.
    LinkClosed,
    /// The reconnect back-off elapsed.
    RetryDue,
}

/// State machine for running a danmu collection session.
///
/// Encapsulates all state and logic for collecting danmu messages,
/// handling segment transitions, and managing reconnections.
pub(crate) struct CollectionRunner {
    // Identity
    session_id: String,
    streamer_id: String,
    room_id: String,

    // Provider and connection
    provider: Arc<dyn DanmuProvider>,
    connection: DanmuConnection,
    /// Retained so `reconnect` can open a new stream with the same cookies and
    /// platform extras the initial `connect` used.
    conn_config: ConnectionConfig,

    // Current segment writer
    current_writer: Option<(String, XmlDanmuWriter)>,
    /// Highest numeric segment id this collection has opened. Session segment
    /// indices only grow, and the recorder may send a segment's start twice
    /// (once with the video segment, once more when collection comes up), so a
    /// start at or below this index is a repeat and must not reopen, and so
    /// truncate, an XML file.
    last_started_segment: Option<u64>,

    // Message buffer for sorting before writing
    message_buffer: Vec<DanmuMessage>,

    statistics: StatisticsSession,

    /// The current outage, or `None` while the link works.
    outage: Option<Outage>,
    outages: Arc<DanmuOutages>,
    /// When the current connection was opened.
    connected_at: Instant,

    events: DanmuEventPublisher,

    /// This collection's claim on its room for live viewers; held for the
    /// runner's lifetime, across reconnects and segments.
    tap: Option<TapRegistration>,
}

/// A lost chat link. [`DanmuItem::Established`] ends it, not a successful
/// `connect`, which returns before the handshake is known to have worked, nor
/// an arriving message, which a server that drops every connection after a few
/// seconds may still send.
struct Outage {
    since: Instant,
    /// Attempts scheduled so far, for the back-off curve.
    attempts: u32,
    /// Whether [`DanmuEvent::LinkDown`] was sent.
    alerted: bool,
    _shown: OutageRegistration,
}

/// Parameters for creating a new collection runner.
pub(crate) struct RunnerParams {
    pub session_id: String,
    pub streamer_id: String,
    pub room_id: String,
    pub provider: Arc<dyn DanmuProvider>,
    pub conn_config: ConnectionConfig,
    pub statistics: StatisticsSession,
    pub outages: Arc<DanmuOutages>,
    pub events: DanmuEventPublisher,
    pub tap: Option<TapRegistration>,
}

impl CollectionRunner {
    /// Create a new collection runner, returning it alongside the item channel
    /// its `run` loop should consume.
    pub async fn new(params: RunnerParams) -> Result<(Self, mpsc::Receiver<DanmuItem>)> {
        let RunnerParams {
            session_id,
            streamer_id,
            room_id,
            provider,
            conn_config,
            statistics,
            outages,
            events,
            tap,
        } = params;

        // Connect to danmu stream
        let stream = provider.connect(&room_id, conn_config.clone()).await?;

        Ok((
            Self {
                session_id,
                streamer_id,
                room_id,
                provider,
                connection: stream.connection,
                conn_config,
                current_writer: None,
                last_started_segment: None,
                message_buffer: Vec::with_capacity(config::MAX_BUFFER_SIZE),
                statistics,
                outage: None,
                outages,
                connected_at: Instant::now(),
                events,
                tap,
            },
            stream.items,
        ))
    }

    /// Run the collection loop until stopped, cancelled, or unrecoverable.
    ///
    /// Always finalizes the active segment and disconnects before returning, so
    /// a failure cannot leave an XML file without its closing `</i>` or skip the
    /// `DanmuEvent::SegmentCompleted` that creates the segment's `media_outputs`
    /// row.
    pub async fn run(
        mut self,
        mut command_rx: mpsc::Receiver<CollectionCommand>,
        items: mpsc::Receiver<DanmuItem>,
        cancel_token: CancellationToken,
    ) -> CollectionOutcome {
        let (reason, error) = match self.run_loop(&mut command_rx, items, &cancel_token).await {
            Ok(reason) => (reason, None),
            Err(error) => (CollectionExitReason::Failed, Some(error)),
        };
        let cleanup_errors = self.shutdown().await;
        let statistics = self.statistics.finish(reason).await;

        CollectionOutcome {
            statistics,
            reason,
            error,
            cleanup_errors,
        }
    }

    async fn run_loop(
        &mut self,
        command_rx: &mut mpsc::Receiver<CollectionCommand>,
        items: mpsc::Receiver<DanmuItem>,
        cancel_token: &CancellationToken,
    ) -> Result<CollectionExitReason> {
        let mut flush_interval =
            tokio::time::interval(Duration::from_millis(config::BUFFER_FLUSH_INTERVAL_MS));
        flush_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut persist_interval =
            tokio::time::interval(Duration::from_secs(config::STATS_PERSIST_INTERVAL_SECS));
        persist_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut checkpoint_interval =
            tokio::time::interval(Duration::from_secs(config::CHECKPOINT_INTERVAL_SECS));
        checkpoint_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut link = Link::Up(items);

        loop {
            let event = tokio::select! {
                biased;

                cmd = command_rx.recv() => LoopEvent::Command(cmd),
                _ = cancel_token.cancelled() => LoopEvent::Cancelled,
                _ = flush_interval.tick() => LoopEvent::Flush,
                _ = persist_interval.tick() => LoopEvent::Persist,
                _ = checkpoint_interval.tick() => LoopEvent::Checkpoint,
                event = Self::next_link_event(&mut link) => event,
            };

            match event {
                // Swapping accounts replaces the transport, which only this loop owns.
                LoopEvent::Command(Some(CollectionCommand::UpdateAuthentication(
                    authentication,
                ))) => {
                    if self.replace_authentication(authentication) {
                        self.drain_pending(&mut link).await?;
                        link = self.reconnect().await;
                    }
                }
                LoopEvent::Command(cmd) => {
                    let boundary_stop = if self.command_closes_current_segment(cmd.as_ref()) {
                        self.drain_segment_boundary(&mut link).await?
                    } else {
                        None
                    };

                    // The boundary command runs even when the drain found a
                    // stopping control event: `start_segment` is what opens the
                    // next segment's XML and, via `finalize_current_segment`,
                    // emits the `DanmuEvent::SegmentCompleted` that gives it a
                    // `media_outputs` row. Skipping it would leave the video
                    // segment without the danmu output
                    // `PipelineCoordinator::try_trigger_paired` requires.
                    let result = self.handle_command(cmd).await?;

                    if let Some(reason) = boundary_stop {
                        self.drain_pending(&mut link).await?;
                        return Ok(reason);
                    }

                    match result {
                        CommandResult::Continue => {}
                        CommandResult::Stop(reason) => {
                            self.drain_pending(&mut link).await?;
                            return Ok(reason);
                        }
                    }
                }
                LoopEvent::Cancelled => {
                    self.drain_pending(&mut link).await?;
                    return Ok(CollectionExitReason::Cancelled);
                }
                LoopEvent::Flush => self.flush_buffer_if_needed().await?,
                LoopEvent::Persist => self.statistics.persist_if_changed().await,
                LoopEvent::Checkpoint => self.statistics.checkpoint_if_changed().await,
                LoopEvent::Item(item) => match self.handle_item(item).await? {
                    CommandResult::Continue => {}
                    CommandResult::Stop(reason) => {
                        self.drain_pending(&mut link).await?;
                        return Ok(reason);
                    }
                },
                LoopEvent::LinkClosed => {
                    link = self.schedule_retry("the connection ended");
                }
                LoopEvent::RetryDue => {
                    link = self.reconnect().await;
                }
            }
        }
    }

    /// Take whatever the provider has already queued before leaving the loop.
    ///
    /// Commands are polled before items (`biased`), so a stop request preempts
    /// messages still sitting in the channel — up to its capacity. Those messages
    /// are part of the recording, so they are collected here instead of being
    /// dropped, and the unconditional flush in `run` writes them to the segment.
    ///
    /// `try_recv` only: this must never wait on a provider that has gone quiet.
    async fn drain_pending(&mut self, link: &mut Link) -> Result<()> {
        let Link::Up(items) = link else {
            return Ok(());
        };

        let mut drained = 0usize;
        while let Ok(item) = items.try_recv() {
            // Control events are skipped rather than breaking the drain: the loop
            // is already ending — a `StreamClosed` is often why — but a control
            // event sitting mid-queue must not strand the messages behind it.
            if let DanmuItem::Message(message) = item {
                self.handle_message(message).await?;
                drained += 1;
            }
        }

        if drained > 0 {
            debug!(
                session_id = %self.session_id,
                drained,
                "danmu: collected queued messages before stopping"
            );
        }
        Ok(())
    }

    /// Consume the items that were already queued when a segment boundary was
    /// observed, before the active writer is closed or replaced.
    ///
    /// A returned reason means a drained control event ends the session. The
    /// caller must still run the boundary command before leaving the loop, so
    /// the drain stops at that item rather than exiting on the caller's behalf.
    async fn drain_segment_boundary(
        &mut self,
        link: &mut Link,
    ) -> Result<Option<CollectionExitReason>> {
        let Link::Up(items) = link else {
            return Ok(None);
        };

        // Snapshot the queue depth so a busy producer cannot postpone segment
        // rotation indefinitely by refilling the channel while it is drained.
        let queued = items.len();
        let mut stop = None;
        let mut drained = 0usize;
        for _ in 0..queued {
            let Ok(item) = items.try_recv() else {
                break;
            };

            if matches!(item, DanmuItem::Message(_)) {
                drained += 1;
            }
            if let CommandResult::Stop(reason) = self.handle_item(item).await? {
                stop = Some(reason);
                break;
            }
        }

        if drained > 0 {
            debug!(
                session_id = %self.session_id,
                drained,
                "danmu: kept queued messages in the segment being closed"
            );
        }
        Ok(stop)
    }

    /// Wait for the next transport event: an item while the link is up, or the
    /// back-off deadline while it is down.
    async fn next_link_event(link: &mut Link) -> LoopEvent {
        match link {
            Link::Up(items) => match items.recv().await {
                Some(item) => LoopEvent::Item(item),
                None => LoopEvent::LinkClosed,
            },
            Link::Down { retry_at, .. } => {
                tokio::time::sleep_until(*retry_at).await;
                LoopEvent::RetryDue
            }
        }
    }

    /// Count a lost or failed connection and schedule the next attempt.
    ///
    /// Never gives up: the runner serves one recording session and its lifetime
    /// is bounded by the cancellation token `stop_collection` fires at session
    /// end. Staying alive keeps `DanmuService::get_handle` answering, so segment
    /// rotation keeps opening one XML file per video segment while the link is
    /// down.
    fn schedule_retry(&mut self, cause: &str) -> Link {
        let outage = self.outage.get_or_insert_with(|| Outage {
            since: Instant::now(),
            attempts: 0,
            alerted: false,
            _shown: self.outages.begin(&self.streamer_id, &self.session_id),
        });
        outage.attempts = outage.attempts.saturating_add(1);
        let downtime = outage.since.elapsed();
        let delay = reconnect_delay(outage.attempts);

        if !outage.alerted && downtime >= Duration::from_secs(config::RECONNECT_ALERT_AFTER_SECS) {
            outage.alerted = true;
            self.events.publish(DanmuEvent::LinkDown {
                session_id: self.session_id.clone(),
                streamer_id: self.streamer_id.clone(),
                downtime_secs: downtime.as_secs(),
            });
        }

        warn!(
            session_id = %self.session_id,
            room_id = %self.room_id,
            attempt = outage.attempts,
            downtime_secs = downtime.as_secs(),
            delay_ms = delay.as_millis() as u64,
            cause,
            "danmu: scheduling reconnect"
        );

        Link::Down {
            retry_at: Instant::now() + delay,
        }
    }

    /// End the current outage, if there is one: the link works again.
    fn end_outage(&mut self) {
        let Some(outage) = self.outage.take() else {
            return;
        };
        // The connection had to hold for a while before this; that time was
        // not downtime.
        let downtime_secs = self
            .connected_at
            .saturating_duration_since(outage.since)
            .as_secs();
        info!(
            session_id = %self.session_id,
            room_id = %self.room_id,
            attempts = outage.attempts,
            downtime_secs,
            "danmu: link recovered"
        );
        if outage.alerted {
            self.events.publish(DanmuEvent::LinkRestored {
                session_id: self.session_id.clone(),
                streamer_id: self.streamer_id.clone(),
                downtime_secs,
            });
        }
    }

    /// Replace the transport with a fresh stream for the same room.
    ///
    /// The aggregator and the open segment writer are untouched, so a reconnect
    /// leaves no seam in the XML or the statistics.
    async fn reconnect(&mut self) -> Link {
        // Release the finished connection first so its provider-side tasks and
        // its slot in the connection semaphore are returned before a new one is
        // acquired.
        if let Err(error) = self.provider.disconnect(&self.connection).await {
            debug!(
                session_id = %self.session_id,
                %error,
                "danmu: disconnect before reconnect failed"
            );
        }

        match self
            .provider
            .connect(&self.room_id, self.conn_config.clone())
            .await
        {
            Ok(stream) => {
                self.connected_at = Instant::now();
                self.connection = stream.connection;
                Link::Up(stream.items)
            }
            // `connect` only fails before the transport task starts; a failed
            // handshake surfaces later as a closed channel instead.
            Err(error) => {
                let cause = error.to_string();
                self.schedule_retry(&cause)
            }
        }
    }

    /// Adopt new account material and proxy for subsequent connections. Returns
    /// whether either differs from what is in use, i.e. whether the link must be
    /// reopened.
    fn replace_authentication(&mut self, authentication: DanmuAuthentication) -> bool {
        if self.conn_config.cookies == authentication.cookies
            && self.conn_config.extras == authentication.extras
            && self.conn_config.proxy == authentication.proxy
        {
            return false;
        }
        self.conn_config.cookies = authentication.cookies;
        self.conn_config.extras = authentication.extras;
        self.conn_config.proxy = authentication.proxy;
        info!(
            session_id = %self.session_id,
            "danmu: reconnecting with the recording's current account"
        );
        true
    }

    /// Handle a command from the channel.
    async fn handle_command(&mut self, cmd: Option<CollectionCommand>) -> Result<CommandResult> {
        match cmd {
            Some(CollectionCommand::StartSegment {
                segment_id,
                output_path,
                start_time,
            }) => {
                if self.is_repeated_start(&segment_id) {
                    debug!(
                        session_id = %self.session_id,
                        %segment_id,
                        "danmu: ignoring a repeated segment start"
                    );
                } else {
                    self.start_segment(segment_id, output_path, start_time)
                        .await?;
                }
                Ok(CommandResult::Continue)
            }
            Some(CollectionCommand::CloseSegment {
                segment_id,
                discard,
                ack,
            }) => {
                let result = self.close_segment(&segment_id, discard).await;
                let _ = ack.send(());
                result?;
                Ok(CommandResult::Continue)
            }
            // `run_loop` applies these itself because they replace the link.
            Some(CollectionCommand::UpdateAuthentication(_)) => Ok(CommandResult::Continue),
            // `run` finalizes the segment and disconnects after the loop ends, so
            // stopping only has to leave the loop.
            Some(CollectionCommand::Stop(reason)) => {
                Ok(CommandResult::Stop(CollectionExitReason::from(reason)))
            }
            None => Ok(CommandResult::Stop(
                CollectionExitReason::CommandChannelClosed,
            )),
        }
    }

    /// Whether `handle_command` would take `current_writer` away from the
    /// segment it currently holds: `start_segment` finalizes any open writer
    /// before opening the next one, while a non-discarding `close_segment`
    /// only acts when the id matches. Discarding closes drop buffered items,
    /// and `Stop` / closed channel leave the writer to `shutdown`.
    fn command_closes_current_segment(&self, cmd: Option<&CollectionCommand>) -> bool {
        let Some((current_segment_id, _)) = &self.current_writer else {
            return false;
        };

        match cmd {
            Some(CollectionCommand::StartSegment { segment_id, .. }) => {
                !self.is_repeated_start(segment_id)
            }
            Some(CollectionCommand::CloseSegment {
                segment_id,
                discard,
                ..
            }) => !discard && segment_id == current_segment_id,
            Some(CollectionCommand::UpdateAuthentication(_))
            | Some(CollectionCommand::Stop(_))
            | None => false,
        }
    }

    /// Whether `segment_id` was already opened by this collection, or precedes
    /// one that was. Non-numeric ids are never treated as repeats.
    fn is_repeated_start(&self, segment_id: &str) -> bool {
        self.last_started_segment
            .zip(segment_id.parse::<u64>().ok())
            .is_some_and(|(last, index)| index <= last)
    }

    /// Start a new segment, flushing and finalizing the old one if present.
    async fn start_segment(
        &mut self,
        segment_id: String,
        output_path: PathBuf,
        start_time: Timestamp,
    ) -> Result<()> {
        // Flush buffer to old segment before switching
        self.flush_buffer().await?;

        // Finalize previous segment if any
        self.finalize_current_segment().await?;

        // Clear buffer for new segment
        self.message_buffer.clear();

        // Create output directory if needed
        srec_core::utils::fs::ensure_parent_dir(&output_path).await?;

        // Start new segment with the provided start time and metadata comments
        let comments = vec![
            format!("Rust-Srec version: {}", env!("CARGO_PKG_VERSION")),
            format!("Platform: {}", self.provider.platform()),
            format!("Room ID: {}", self.room_id),
            format!("Session ID: {}", self.session_id),
            format!("Segment ID: {}", segment_id),
            format!("Start Time: {}", start_time),
        ];
        let writer =
            XmlDanmuWriter::with_start_time_and_comments(&output_path, start_time, comments)
                .await?;
        self.events.publish(DanmuEvent::SegmentStarted {
            session_id: self.session_id.clone(),
            streamer_id: self.streamer_id.clone(),
            segment_id: segment_id.clone(),
            output_path,
            start_time,
        });
        if let Ok(index) = segment_id.parse::<u64>() {
            self.last_started_segment = Some(index);
        }
        self.current_writer = Some((segment_id, writer));

        Ok(())
    }

    /// Close a specific segment by ID, either finalizing and announcing it or
    /// deleting its XML file and suppressing [`DanmuEvent::SegmentCompleted`].
    async fn close_segment(&mut self, target_segment_id: &str, discard: bool) -> Result<()> {
        if let Some((current_id, _)) = &self.current_writer
            && current_id == target_segment_id
        {
            if discard {
                self.message_buffer.clear();
                if let Some((_, writer)) = self.current_writer.take() {
                    let path = writer.output_path().to_path_buf();
                    // Drop the writer before removing so open file handles close on Windows.
                    drop(writer);
                    match tokio::fs::remove_file(&path).await {
                        Ok(()) => debug!(
                            session_id = %self.session_id,
                            segment_id = target_segment_id,
                            path = %path.display(),
                            "Deleted discarded danmu segment"
                        ),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => warn!(
                            session_id = %self.session_id,
                            segment_id = target_segment_id,
                            path = %path.display(),
                            %error,
                            "Failed to delete discarded danmu segment"
                        ),
                    }
                }
            } else {
                // Flush buffer before finalizing
                self.flush_buffer().await?;
                self.finalize_current_segment().await?;
            }
        }
        Ok(())
    }

    /// Shutdown the runner, flushing and finalizing any active segment.
    ///
    /// Idempotent: `finalize_current_segment` takes the writer, `flush_buffer`
    /// no-ops on an empty buffer, and `disconnect` no-ops once the connection is
    /// gone from the provider's map.
    async fn shutdown(&mut self) -> Vec<Error> {
        let mut errors = Vec::new();

        if let Err(error) = self.flush_buffer().await {
            warn!(
                session_id = %self.session_id,
                %error,
                "danmu: failed to flush the final message buffer"
            );
            errors.push(error);
        }

        if let Err(error) = self.finalize_current_segment().await {
            warn!(
                session_id = %self.session_id,
                %error,
                "danmu: failed to finalize the active segment"
            );
            errors.push(error);
        }

        if let Err(error) = self.provider.disconnect(&self.connection).await {
            warn!(
                session_id = %self.session_id,
                %error,
                "danmu: failed to disconnect the collection transport"
            );
            errors.push(error.into());
        }

        errors
    }

    /// Finalize the current segment if one is active.
    async fn finalize_current_segment(&mut self) -> Result<()> {
        if let Some((segment_id, mut writer)) = self.current_writer.take() {
            let count = writer.message_count();
            let path = writer.output_path().to_path_buf();
            writer.finalize().await?;
            self.events.publish(DanmuEvent::SegmentCompleted {
                session_id: self.session_id.clone(),
                streamer_id: self.streamer_id.clone(),
                segment_id,
                output_path: path,
                message_count: count,
            });
        }
        Ok(())
    }

    /// Flush the message buffer if there are messages and a writer is active.
    async fn flush_buffer_if_needed(&mut self) -> Result<()> {
        if self.current_writer.is_some() && !self.message_buffer.is_empty() {
            self.flush_buffer().await?;
        }
        Ok(())
    }

    /// Flush the message buffer to the current writer, sorted by timestamp.
    async fn flush_buffer(&mut self) -> Result<()> {
        if self.message_buffer.is_empty() {
            return Ok(());
        }

        if let Some((_, ref mut writer)) = self.current_writer {
            // Sort messages by timestamp
            self.message_buffer.sort_by_key(|m| m.timestamp);

            // Write all messages, then hand the batch to the OS in one write.
            for message in self.message_buffer.drain(..) {
                writer.write_message(&message).await?;
            }
            writer.flush().await?;
        }

        Ok(())
    }

    async fn handle_item(&mut self, item: DanmuItem) -> Result<CommandResult> {
        match item {
            DanmuItem::Established => {
                self.end_outage();
                Ok(CommandResult::Continue)
            }
            DanmuItem::Message(message) => self.handle_message(message).await,
            DanmuItem::Control(control) => self.handle_control(control).await,
        }
    }

    async fn handle_control(&mut self, control: DanmuControlEvent) -> Result<CommandResult> {
        // Control events are not written to XML.
        //
        // The event is emitted before acting on it so the application can react
        // immediately. For `StreamClosed`, `run` finalizes the active segment
        // after the loop ends (emitting `DanmuEvent::SegmentCompleted` if a
        // segment is open); `DanmuEvent::CollectionStopped` is emitted by the
        // service once the runner returns.
        self.events.publish(DanmuEvent::Control {
            session_id: self.session_id.clone(),
            streamer_id: self.streamer_id.clone(),
            platform: self.provider.platform().to_string(),
            control: control.clone(),
        });

        match control {
            DanmuControlEvent::StreamClosed { .. } => {
                Ok(CommandResult::Stop(CollectionExitReason::StreamClosed))
            }
            DanmuControlEvent::RoomInfoChanged { .. } | DanmuControlEvent::Other { .. } => {
                Ok(CommandResult::Continue)
            }
        }
    }

    /// Handle a received danmu message.
    async fn handle_message(&mut self, message: DanmuMessage) -> Result<CommandResult> {
        // Update session-level statistics.
        self.statistics.record_message(&message);

        if let Some(tap) = &self.tap
            && matches!(message.message_type, DanmuType::Chat | DanmuType::SuperChat)
        {
            tap.publish(&message);
        }

        // Buffer the message (will be written on flush)
        if self.current_writer.is_some() {
            self.message_buffer.push(message);

            // Flush if buffer is full
            if self.message_buffer.len() >= config::MAX_BUFFER_SIZE {
                self.flush_buffer().await?;
            }
        }

        Ok(CommandResult::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::danmu::test_support::{FakeProvider, temp_xml_path};
    use srec_core::domain::DanmuStatisticsConfig;

    use super::super::lifecycle::CollectionStopReason;

    fn chat(content: &str) -> DanmuItem {
        DanmuItem::Message(DanmuMessage::chat("id", "user-1", "User", content))
    }

    /// Build a runner over `provider`, consuming its first queued stream.
    async fn runner_for(
        provider: Arc<FakeProvider>,
        events: DanmuEventPublisher,
    ) -> (CollectionRunner, mpsc::Receiver<DanmuItem>) {
        CollectionRunner::new(RunnerParams {
            session_id: "session-1".to_string(),
            streamer_id: "streamer-1".to_string(),
            room_id: "room-1".to_string(),
            provider,
            conn_config: ConnectionConfig::default(),
            statistics: StatisticsSession::load(
                "session-1".to_string(),
                None,
                DanmuStatisticsConfig::default(),
            )
            .await,
            outages: Arc::default(),
            events,
            tap: None,
        })
        .await
        .expect("first connect succeeds")
    }

    /// The recorder replays the open video segment's start when collection comes
    /// up, so the runner can see a start it already acted on. Reopening would
    /// truncate that segment's XML and announce it twice.
    #[tokio::test]
    async fn repeated_segment_starts_do_not_reopen_a_segment() {
        let (_items_tx, items_rx) = mpsc::channel(8);
        let provider = Arc::new(FakeProvider::new(vec![items_rx]));
        let event_publisher = DanmuEventPublisher::new(64);
        let mut events = event_publisher.subscribe();
        let (runner, items) = runner_for(provider, event_publisher).await;

        let (command_tx, command_rx) = mpsc::channel(8);
        let first = temp_xml_path("repeat-seg-0");
        let second = temp_xml_path("repeat-seg-1");
        for (segment_id, path) in [("0", &first), ("0", &first), ("1", &second), ("0", &first)] {
            command_tx
                .send(CollectionCommand::StartSegment {
                    segment_id: segment_id.to_string(),
                    output_path: path.clone(),
                    start_time: Timestamp::now(),
                })
                .await
                .expect("send segment start");
        }
        command_tx
            .send(CollectionCommand::Stop(CollectionStopReason::SessionEnded))
            .await
            .expect("send stop");

        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            runner.run(command_rx, items, CancellationToken::new()),
        )
        .await
        .expect("runner stops");
        assert!(outcome.error.is_none());

        let mut completed_segments = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let DanmuEvent::SegmentCompleted { segment_id, .. } = event {
                completed_segments.push(segment_id);
            }
        }
        for path in [&first, &second] {
            let _ = tokio::fs::remove_file(path).await;
        }
        assert_eq!(completed_segments, vec!["0".to_string(), "1".to_string()]);
    }

    /// While the chat link is down the runner must keep serving segment rotation,
    /// so every video segment still gets its own XML file, closed and announced.
    /// That 1:1 mapping is what `PipelineCoordinator::try_trigger_paired` needs to
    /// pair a segment's video with its danmu.
    #[tokio::test(start_paused = true)]
    async fn link_outage_still_writes_one_xml_per_segment() {
        let (items_tx, items_rx) = mpsc::channel(8);
        // A single stream, so every reconnect fails and the link stays down.
        let provider = Arc::new(FakeProvider::new(vec![items_rx]));
        let event_publisher = DanmuEventPublisher::new(64);
        let mut events = event_publisher.subscribe();
        let (runner, items) = runner_for(provider.clone(), event_publisher).await;

        let (command_tx, command_rx) = mpsc::channel(8);
        let first = temp_xml_path("outage-seg-0");
        let second = temp_xml_path("outage-seg-1");

        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "0".to_string(),
                output_path: first.clone(),
                start_time: Timestamp::now(),
            })
            .await
            .expect("start first segment");
        items_tx.send(chat("hello")).await.expect("send message");
        // Closing the sender is what the provider does when the connection ends.
        drop(items_tx);

        let outages = runner.outages.clone();
        let handle = tokio::spawn(runner.run(command_rx, items, CancellationToken::new()));

        // Sit in the outage long enough for several reconnect attempts.
        tokio::time::sleep(Duration::from_secs(config::RECONNECT_ALERT_AFTER_SECS + 90)).await;
        assert!(outages.since("streamer-1").is_some());

        // Rotate to a second segment while the link is still down.
        let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
        command_tx
            .send(CollectionCommand::CloseSegment {
                segment_id: "0".to_string(),
                discard: false,
                ack: ack_tx,
            })
            .await
            .expect("end first segment");
        ack_rx.await.expect("close segment acknowledged");
        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "1".to_string(),
                output_path: second.clone(),
                start_time: Timestamp::now(),
            })
            .await
            .expect("start second segment");
        command_tx
            .send(CollectionCommand::Stop(CollectionStopReason::SessionEnded))
            .await
            .expect("send stop");

        let outcome = handle.await.expect("runner task");
        assert_eq!(outcome.reason, CollectionExitReason::SessionStopped);
        assert!(
            outcome.error.is_none(),
            "an outage is not a run failure: {:?}",
            outcome.error.map(|e| e.to_string())
        );
        assert!(
            provider.connects() > 2,
            "the runner must keep retrying rather than giving up (connects={})",
            provider.connects()
        );

        for (label, path) in [("first", &first), ("second", &second)] {
            let xml = tokio::fs::read_to_string(path)
                .await
                .unwrap_or_else(|e| panic!("{label} segment XML missing: {e}"));
            let _ = tokio::fs::remove_file(path).await;
            assert!(
                xml.trim_end().ends_with("</i>"),
                "{label} segment XML must be closed, got: {xml}"
            );
        }

        let mut completed_segments = Vec::new();
        let mut alerts = 0;
        while let Ok(event) = events.try_recv() {
            match event {
                DanmuEvent::SegmentCompleted { segment_id, .. } => {
                    completed_segments.push(segment_id)
                }
                DanmuEvent::LinkDown { .. } => alerts += 1,
                _ => {}
            }
        }
        assert_eq!(
            completed_segments,
            vec!["0".to_string(), "1".to_string()],
            "each segment must be announced so it gets a media_outputs row"
        );
        assert_eq!(
            alerts, 1,
            "a sustained outage should alert once, not once per attempt"
        );
    }

    /// The outage shown on the streamer lasts until the provider reports the link
    /// established: a message can still arrive on a connection that is dropped
    /// seconds later. Only an outage that was alerted is reported as restored, and
    /// none outlives its collection.
    #[tokio::test(start_paused = true)]
    async fn an_outage_lasts_until_the_link_is_established() {
        let (first_tx, first_rx) = mpsc::channel(8);
        let (second_tx, second_rx) = mpsc::channel(8);
        let (third_tx, third_rx) = mpsc::channel(8);
        // Enough connections that end at once to pass the alert threshold.
        let mut streams = vec![first_rx];
        streams.extend((0..12).map(|_| mpsc::channel(1).1));
        streams.extend([second_rx, third_rx]);
        let provider = Arc::new(FakeProvider::new(streams));
        let event_publisher = DanmuEventPublisher::new(64);
        let mut events = event_publisher.subscribe();
        let (runner, items) = runner_for(provider.clone(), event_publisher).await;
        let outages = runner.outages.clone();
        let down = || outages.since("streamer-1").is_some();
        let settle = || tokio::time::sleep(Duration::from_millis(50));
        let (command_tx, command_rx) = mpsc::channel(8);
        let handle = tokio::spawn(runner.run(command_rx, items, CancellationToken::new()));

        settle().await;
        assert!(!down());
        drop(first_tx);
        tokio::time::sleep(Duration::from_secs(900)).await;
        assert_eq!(provider.connects(), 14);
        second_tx.send(chat("hello")).await.expect("send message");
        settle().await;
        assert!(down(), "a message alone does not end the outage");
        second_tx
            .send(DanmuItem::Established)
            .await
            .expect("establish the second link");
        settle().await;
        assert!(!down());

        drop(second_tx);
        settle().await;
        assert!(down());
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(provider.connects(), 15, "the back-off starts over");
        third_tx
            .send(DanmuItem::Established)
            .await
            .expect("establish the third link");
        settle().await;
        assert!(!down());

        drop(third_tx);
        settle().await;
        assert!(down());
        command_tx
            .send(CollectionCommand::Stop(CollectionStopReason::SessionEnded))
            .await
            .expect("send stop");
        handle.await.expect("runner task");
        assert!(!down(), "an outage must not outlive its collection");

        let mut alerts = Vec::new();
        while let Ok(event) = events.try_recv() {
            match event {
                DanmuEvent::LinkDown { downtime_secs, .. } => alerts.push(("down", downtime_secs)),
                DanmuEvent::LinkRestored { downtime_secs, .. } => {
                    alerts.push(("restored", downtime_secs))
                }
                _ => {}
            }
        }
        let [("down", alerted_after), ("restored", downtime)] = alerts[..] else {
            panic!("expected one alert and its recovery, got {alerts:?}");
        };
        assert!(alerted_after >= config::RECONNECT_ALERT_AFTER_SECS);
        assert!(
            (alerted_after..600).contains(&downtime),
            "the time the new link had to hold is not downtime: {downtime}"
        );
    }

    /// Messages already queued when a video segment ends still belong to that
    /// segment. Segment commands have priority in the run loop, so the runner
    /// must drain the item queue before replacing the active writer.
    #[tokio::test(start_paused = true)]
    async fn queued_messages_do_not_cross_segment_boundary() {
        let (items_tx, items_rx) = mpsc::channel(8);
        let provider = Arc::new(FakeProvider::new(vec![items_rx]));
        let (runner, items) = runner_for(provider, DanmuEventPublisher::new(64)).await;

        let (command_tx, command_rx) = mpsc::channel(8);
        let first = temp_xml_path("queued-boundary-0");
        let second = temp_xml_path("queued-boundary-1");
        let first_start = Timestamp::now();
        let second_start = first_start + jiff::SignedDuration::from_secs(5);

        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "seg-0".to_string(),
                output_path: first.clone(),
                start_time: first_start,
            })
            .await
            .expect("start first segment");
        items_tx
            .send(chat("queued-before-boundary"))
            .await
            .expect("queue old-segment message");
        let (ack_tx, _ack_rx) = tokio::sync::oneshot::channel();
        command_tx
            .send(CollectionCommand::CloseSegment {
                segment_id: "seg-0".to_string(),
                discard: false,
                ack: ack_tx,
            })
            .await
            .expect("end first segment");
        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "seg-1".to_string(),
                output_path: second.clone(),
                start_time: second_start,
            })
            .await
            .expect("start second segment");
        command_tx
            .send(CollectionCommand::Stop(CollectionStopReason::SessionEnded))
            .await
            .expect("stop collection");

        let outcome = runner
            .run(command_rx, items, CancellationToken::new())
            .await;
        assert_eq!(outcome.reason, CollectionExitReason::SessionStopped);

        let first_xml = tokio::fs::read_to_string(&first)
            .await
            .expect("read first XML");
        let second_xml = tokio::fs::read_to_string(&second)
            .await
            .expect("read second XML");
        let _ = tokio::fs::remove_file(&first).await;
        let _ = tokio::fs::remove_file(&second).await;

        assert!(
            first_xml.contains("queued-before-boundary"),
            "queued message must remain in the first segment: {first_xml}"
        );
        assert!(
            !second_xml.contains("queued-before-boundary"),
            "queued message leaked into the second segment: {second_xml}"
        );
    }

    /// A `StreamClosed` sitting in the item queue at a segment boundary ends the
    /// session, but the boundary command still has to run: every video segment
    /// needs its own closed XML and `DanmuEvent::SegmentCompleted` for
    /// `PipelineCoordinator::try_trigger_paired` to pair it.
    #[tokio::test(start_paused = true)]
    async fn stream_closed_at_boundary_still_rotates_segment() {
        let (items_tx, items_rx) = mpsc::channel(8);
        let provider = Arc::new(FakeProvider::new(vec![items_rx]));
        let event_publisher = DanmuEventPublisher::new(64);
        let mut events = event_publisher.subscribe();
        let (runner, items) = runner_for(provider, event_publisher).await;

        let (command_tx, command_rx) = mpsc::channel(8);
        let first = temp_xml_path("boundary-closed-0");
        let second = temp_xml_path("boundary-closed-1");
        let first_start = Timestamp::now();

        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "seg-0".to_string(),
                output_path: first.clone(),
                start_time: first_start,
            })
            .await
            .expect("start first segment");
        items_tx
            .send(chat("queued-before-close"))
            .await
            .expect("queue old-segment message");
        items_tx
            .send(DanmuItem::Control(DanmuControlEvent::StreamClosed {
                message: None,
                action: None,
            }))
            .await
            .expect("queue stream close");
        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "seg-1".to_string(),
                output_path: second.clone(),
                start_time: first_start + jiff::SignedDuration::from_secs(5),
            })
            .await
            .expect("start second segment");

        let outcome = runner
            .run(command_rx, items, CancellationToken::new())
            .await;
        assert_eq!(outcome.reason, CollectionExitReason::StreamClosed);

        let first_xml = tokio::fs::read_to_string(&first)
            .await
            .expect("read first XML");
        let second_xml = tokio::fs::read_to_string(&second)
            .await
            .expect("second segment XML must exist even though the stream closed");
        let _ = tokio::fs::remove_file(&first).await;
        let _ = tokio::fs::remove_file(&second).await;

        assert!(
            first_xml.contains("queued-before-close"),
            "queued message must remain in the first segment: {first_xml}"
        );
        assert!(
            second_xml.trim_end().ends_with("</i>"),
            "second segment XML must be closed: {second_xml}"
        );

        let mut completed_segments = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let DanmuEvent::SegmentCompleted { segment_id, .. } = event {
                completed_segments.push(segment_id);
            }
        }
        assert_eq!(
            completed_segments,
            vec!["seg-0".to_string(), "seg-1".to_string()],
            "each segment must be announced so it gets a media_outputs row"
        );
    }

    /// The unconditional shutdown in `run`: even when the loop ends on an error,
    /// the transport is released and statistics survive for the service to
    /// persist.
    #[tokio::test(start_paused = true)]
    async fn loop_error_still_releases_the_transport() {
        let (items_tx, items_rx) = mpsc::channel(8);
        let provider = Arc::new(FakeProvider::new(vec![items_rx]));
        let (runner, items) = runner_for(provider.clone(), DanmuEventPublisher::new(64)).await;

        let (command_tx, command_rx) = mpsc::channel(8);
        items_tx.send(chat("counted")).await.expect("send message");

        let handle = tokio::spawn(runner.run(command_rx, items, CancellationToken::new()));
        tokio::time::sleep(Duration::from_millis(50)).await;

        // A segment path whose parent is a regular file cannot be created on any
        // platform, so `start_segment` fails and the loop returns the error.
        let blocker = temp_xml_path("loop-error-blocker");
        tokio::fs::write(&blocker, b"not a directory")
            .await
            .expect("write blocker file");
        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "0".to_string(),
                output_path: blocker.join("child").join("seg.xml"),
                start_time: Timestamp::now(),
            })
            .await
            .expect("start segment");

        let outcome = handle.await.expect("runner task");
        let _ = tokio::fs::remove_file(&blocker).await;

        assert!(
            outcome.error.is_some(),
            "the failed segment start must be reported"
        );
        assert_eq!(outcome.reason, CollectionExitReason::Failed);
        assert_eq!(
            outcome.statistics.total_count, 1,
            "statistics must survive so the service can persist them"
        );
        assert!(
            provider.disconnects() >= 1,
            "shutdown must run on the error path too"
        );
    }

    /// A transport that closes and then comes back must keep collecting into the
    /// same segment, with no seam in the statistics.
    #[tokio::test(start_paused = true)]
    async fn reconnect_resumes_collection_into_the_same_segment() {
        let (first_tx, first_rx) = mpsc::channel(8);
        let (second_tx, second_rx) = mpsc::channel(8);
        let provider = Arc::new(FakeProvider::new(vec![first_rx, second_rx]));
        let (runner, items) = runner_for(provider.clone(), DanmuEventPublisher::new(64)).await;

        let (command_tx, command_rx) = mpsc::channel(8);
        let path = temp_xml_path("reconnect");
        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "seg-0".to_string(),
                output_path: path.clone(),
                start_time: Timestamp::now(),
            })
            .await
            .expect("send start segment");

        first_tx.send(chat("before")).await.expect("send before");
        drop(first_tx);

        let handle = tokio::spawn(runner.run(command_rx, items, CancellationToken::new()));

        // Let the runner notice the closed channel, back off, and reconnect onto
        // the second stream. Paused time auto-advances through the back-off.
        tokio::time::sleep(Duration::from_millis(config::RECONNECT_BASE_DELAY_MS * 2)).await;

        second_tx.send(chat("after")).await.expect("send after");
        // Commands are polled before items (`biased`), so `Stop` would preempt an
        // item still sitting in the channel. Yield first so the runner drains it.
        tokio::time::sleep(Duration::from_millis(50)).await;
        command_tx
            .send(CollectionCommand::Stop(CollectionStopReason::SessionEnded))
            .await
            .expect("send stop");

        let outcome = handle.await.expect("runner task");
        assert_eq!(outcome.reason, CollectionExitReason::SessionStopped);
        assert!(
            outcome.error.is_none(),
            "a recovered transport is not a failure: {:?}",
            outcome.error.map(|e| e.to_string())
        );
        assert_eq!(
            outcome.statistics.total_count, 2,
            "messages from both connections must be counted"
        );
        assert_eq!(provider.connects(), 2, "exactly one reconnect expected");
        assert!(
            provider.disconnects() >= 1,
            "the dead connection must be released before reconnecting"
        );

        let xml = tokio::fs::read_to_string(&path).await.expect("read xml");
        let _ = tokio::fs::remove_file(&path).await;
        assert!(xml.contains("before") && xml.contains("after"));
        assert!(xml.trim_end().ends_with("</i>"));
    }

    /// A later attempt of the recording that switched accounts or proxies moves
    /// danmu to them at once; re-sending what is already in use does not reconnect.
    #[tokio::test(start_paused = true)]
    async fn authentication_update_reconnects_only_when_the_account_changes() {
        let (_first_tx, first_rx) = mpsc::channel(8);
        let (_second_tx, second_rx) = mpsc::channel(8);
        let (_third_tx, third_rx) = mpsc::channel(8);
        let provider = Arc::new(FakeProvider::new(vec![first_rx, second_rx, third_rx]));
        let (runner, items) = runner_for(provider.clone(), DanmuEventPublisher::new(64)).await;
        let (command_tx, command_rx) = mpsc::channel(8);
        let handle = tokio::spawn(runner.run(command_rx, items, CancellationToken::new()));
        let proxy = platforms_parser::danmaku::DanmuProxy::parse(
            "socks5h://user:secret@proxy.example:1080",
        )
        .expect("proxy");
        let update = |cookies: Option<&str>,
                      proxy: Option<&platforms_parser::danmaku::DanmuProxy>| {
            CollectionCommand::UpdateAuthentication(DanmuAuthentication {
                cookies: cookies.map(str::to_owned),
                extras: None,
                proxy: proxy.cloned(),
            })
        };
        command_tx
            .send(update(None, None))
            .await
            .expect("send unchanged");
        command_tx
            .send(update(Some("account=B"), None))
            .await
            .expect("send switch");
        command_tx
            .send(update(Some("account=B"), Some(&proxy)))
            .await
            .expect("send proxy");
        command_tx
            .send(update(Some("account=B"), Some(&proxy)))
            .await
            .expect("send unchanged proxy");
        tokio::time::sleep(Duration::from_millis(50)).await;
        command_tx
            .send(CollectionCommand::Stop(CollectionStopReason::SessionEnded))
            .await
            .expect("send stop");

        let outcome = handle.await.expect("runner task");
        assert!(outcome.error.is_none());
        assert_eq!(
            provider.connected_cookies(),
            vec![
                None,
                Some("account=B".to_string()),
                Some("account=B".to_string())
            ]
        );
        assert_eq!(
            provider.connected_proxies(),
            vec![None, None, Some(proxy.clone())]
        );
        assert!(
            provider.disconnects() >= 2,
            "each replaced link is released"
        );
        let shown = format!("{:?}", update(Some("account=B"), Some(&proxy)));
        assert!(!shown.contains("account=B") && !shown.contains("secret"));
    }

    /// A stop request must not discard messages already queued by the provider.
    ///
    /// Commands are polled before items, so without the drain a `Stop` preempted
    /// everything sitting in the channel — the final messages of the stream, and
    /// they were missing from the last segment's XML too.
    #[tokio::test(start_paused = true)]
    async fn stop_collects_queued_messages_before_finishing() {
        let (items_tx, items_rx) = mpsc::channel(8);
        let provider = Arc::new(FakeProvider::new(vec![items_rx]));
        let (runner, items) = runner_for(provider, DanmuEventPublisher::new(64)).await;

        let (command_tx, command_rx) = mpsc::channel(8);
        let path = temp_xml_path("stop-drain");
        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "0".to_string(),
                output_path: path.clone(),
                start_time: Timestamp::now(),
            })
            .await
            .expect("start segment");

        // Queue messages and the stop together, so the stop is polled first.
        for i in 0..5 {
            items_tx
                .send(chat(&format!("queued-{i}")))
                .await
                .expect("send message");
        }
        command_tx
            .send(CollectionCommand::Stop(CollectionStopReason::SessionEnded))
            .await
            .expect("send stop");

        let outcome = runner
            .run(command_rx, items, CancellationToken::new())
            .await;

        assert!(outcome.error.is_none());
        assert_eq!(
            outcome.statistics.total_count, 5,
            "queued messages must be counted, not dropped"
        );

        let xml = tokio::fs::read_to_string(&path).await.expect("read xml");
        let _ = tokio::fs::remove_file(&path).await;
        for i in 0..5 {
            assert!(
                xml.contains(&format!("queued-{i}")),
                "queued-{i} must reach the segment XML, got: {xml}"
            );
        }
    }

    /// Shutdown cancels collectors; that is an interruption, not a runtime
    /// failure carrying an error for the shutdown report.
    #[tokio::test]
    async fn cancellation_has_an_explicit_interrupted_outcome() {
        let (_items_tx, items_rx) = mpsc::channel(8);
        let provider = Arc::new(FakeProvider::new(vec![items_rx]));
        let (runner, items) = runner_for(provider, DanmuEventPublisher::new(8)).await;
        let (_command_tx, command_rx) = mpsc::channel(8);
        let cancel_token = CancellationToken::new();
        cancel_token.cancel();

        let outcome = runner.run(command_rx, items, cancel_token).await;

        assert_eq!(outcome.reason, CollectionExitReason::Cancelled);
        assert!(outcome.error.is_none());
    }

    /// Discarding a segment via `CloseSegment { discard: true, ack }` must drop
    /// its writer and delete the XML file on disk, suppress `SegmentCompleted`,
    /// and resolve the acknowledgement once cleanup has happened.
    #[tokio::test(start_paused = true)]
    async fn close_segment_discard_deletes_xml_suppresses_completion_and_acks() {
        let (items_tx, items_rx) = mpsc::channel(8);
        let provider = Arc::new(FakeProvider::new(vec![items_rx]));
        let publisher = DanmuEventPublisher::new(16);
        let mut events = publisher.subscribe();
        let (runner, items) = runner_for(provider, publisher).await;
        let (command_tx, command_rx) = mpsc::channel(8);
        let path = temp_xml_path("discard-close");

        let handle = tokio::spawn(runner.run(command_rx, items, CancellationToken::new()));

        command_tx
            .send(CollectionCommand::StartSegment {
                segment_id: "0".to_string(),
                output_path: path.clone(),
                start_time: Timestamp::now(),
            })
            .await
            .expect("start segment");
        items_tx
            .send(chat("discard-me"))
            .await
            .expect("send message");
        tokio::time::sleep(Duration::from_millis(50)).await;

        let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
        command_tx
            .send(CollectionCommand::CloseSegment {
                segment_id: "0".to_string(),
                discard: true,
                ack: ack_tx,
            })
            .await
            .expect("close segment with discard");

        tokio::time::timeout(Duration::from_secs(2), ack_rx)
            .await
            .expect("discard close must ack promptly")
            .expect("ack channel must resolve");

        assert!(
            !path.exists(),
            "discarded danmu XML file must be removed before ack"
        );

        command_tx
            .send(CollectionCommand::Stop(CollectionStopReason::SessionEnded))
            .await
            .expect("stop runner");
        let outcome = handle.await.expect("runner task");
        assert!(outcome.error.is_none());

        let mut saw_started = false;
        let mut saw_completed = false;
        while let Ok(event) = events.try_recv() {
            match event {
                DanmuEvent::SegmentStarted { segment_id, .. } if segment_id == "0" => {
                    saw_started = true;
                }
                DanmuEvent::SegmentCompleted { segment_id, .. } if segment_id == "0" => {
                    saw_completed = true;
                }
                _ => {}
            }
        }
        assert!(saw_started, "expected SegmentStarted for segment 0");
        assert!(
            !saw_completed,
            "discarded CloseSegment must suppress DanmuEvent::SegmentCompleted"
        );
    }
}
