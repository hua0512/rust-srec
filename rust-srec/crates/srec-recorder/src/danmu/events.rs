//! Danmu service events and commands.
//!
//! This module defines the events emitted by the danmu service and the
//! internal commands used to control collection sessions.

use std::path::PathBuf;

use jiff::Timestamp;
use tokio::sync::broadcast;
use tracing::{debug, error, trace};

use platforms_parser::danmaku::DanmuControlEvent;
use srec_core::utils::required_channel::{
    Publish, RequiredReceiver, RequiredSender, required_channel,
};

use super::lifecycle::CollectionStopReason;

/// Events emitted by the danmu service.
///
/// These events can be subscribed to via `DanmuService::subscribe()` to
/// monitor the progress and status of danmu collection.
#[derive(Debug, Clone)]
pub enum DanmuEvent {
    /// Collection started for a session
    CollectionStarted {
        session_id: String,
        streamer_id: String,
    },
    /// Collection stopped for a session.
    ///
    /// Carries only the message total, not the full `DanmuStatistics`: the
    /// statistics are persisted by `persist_statistics` before this is emitted,
    /// and the aggregate vectors would otherwise be cloned into the broadcast
    /// channel for every subscriber when the sole consumer wants the count.
    CollectionStopped {
        session_id: String,
        total_count: u64,
    },
    /// Segment file started
    SegmentStarted {
        session_id: String,
        streamer_id: String,
        segment_id: String,
        output_path: PathBuf,
        /// The start time of this segment (for danmu timestamp offset calculation).
        start_time: Timestamp,
    },
    /// Segment file completed
    SegmentCompleted {
        session_id: String,
        streamer_id: String,
        segment_id: String,
        output_path: PathBuf,
        message_count: u64,
    },
    /// Platform control event (best-effort signal derived from danmu stream).
    ///
    /// When a provider emits `DanmuControlEvent::StreamClosed`, the runner will shut down
    /// gracefully, which may be followed by `SegmentCompleted` (if a segment is active) and then
    /// `CollectionStopped`.
    Control {
        session_id: String,
        streamer_id: String,
        platform: String,
        control: DanmuControlEvent,
    },
    /// The chat link has been down long enough to be worth attention. Sent once
    /// per outage. Collection keeps reconnecting until the session ends, so this
    /// is an alert, not a terminal state.
    LinkDown {
        session_id: String,
        streamer_id: String,
        downtime_secs: u64,
    },
    /// An outage that sent [`Self::LinkDown`] is over and chat is collected again.
    LinkRestored {
        session_id: String,
        streamer_id: String,
        downtime_secs: u64,
    },
    /// Error during collection
    Error { session_id: String, error: String },
}

/// Publishes danmu events through the delivery path appropriate to each
/// consumer.
///
/// Runtime coordination uses an unbounded MPSC because these events are
/// low-volume lifecycle transitions and some producers publish from `Drop`,
/// where awaiting capacity is impossible. Broadcast remains a best-effort
/// observer interface and is never the source of runtime state changes.
#[derive(Clone)]
pub(crate) struct DanmuEventPublisher {
    observer_tx: broadcast::Sender<DanmuEvent>,
    coordination_tx: Option<DanmuCoordinationSender>,
}

impl DanmuEventPublisher {
    pub(crate) fn new(observer_capacity: usize) -> Self {
        let (observer_tx, _) = broadcast::channel(observer_capacity);
        Self {
            observer_tx,
            coordination_tx: None,
        }
    }

    pub(crate) fn with_coordination_sender(
        mut self,
        coordination_tx: DanmuCoordinationSender,
    ) -> Self {
        self.coordination_tx = Some(coordination_tx);
        self
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<DanmuEvent> {
        self.observer_tx.subscribe()
    }

    pub(crate) fn publish(&self, event: DanmuEvent) {
        if let Some(sender) = &self.coordination_tx {
            match sender.publish(event.clone()) {
                Publish::Accepted => {}
                // Publishing behind the shutdown marker is the normal tail of a
                // drain, not a fault: `DanmuCoordinationSender::shutdown` closed
                // admission precisely so no further event is applied.
                Publish::ClosedByShutdown => debug!(
                    event = ?event,
                    "Danmu event published after the coordination shutdown marker"
                ),
                Publish::ConsumerGone => error!(
                    event = ?event,
                    "Required danmu coordination event could not be delivered"
                ),
            }
        }

        // Observers are a live view, not a record of what was applied, so they
        // are notified regardless. Suppressing them on a coordination failure
        // would freeze the UI without making the failure any less lost.
        if self.observer_tx.send(event).is_err() {
            trace!("Danmu event had no broadcast observers");
        }
    }
}

/// Sending half of the required runtime coordination channel. The shutdown
/// acknowledgement carries the event failures the consumer sampled.
pub type DanmuCoordinationSender = RequiredSender<DanmuEvent, Vec<String>>;

/// Receiving half of the required runtime coordination channel.
pub type DanmuCoordinationReceiver = RequiredReceiver<DanmuEvent, Vec<String>>;

pub fn danmu_coordination_channel() -> (DanmuCoordinationSender, DanmuCoordinationReceiver) {
    required_channel("danmu coordination")
}

/// Commands sent to the collection task.
///
/// These are internal commands used to control segment file writing
/// and stop collection from the `CollectionHandle`.
#[derive(Debug)]
pub(crate) enum CollectionCommand {
    /// Start a new segment file
    StartSegment {
        segment_id: String,
        output_path: PathBuf,
        /// The start time of this segment (for danmu timestamp offset calculation).
        start_time: Timestamp,
    },
    /// Close the current segment file, optionally deleting the XML file and
    /// suppressing [`DanmuEvent::SegmentCompleted`] before acknowledging.
    CloseSegment {
        segment_id: String,
        discard: bool,
        ack: tokio::sync::oneshot::Sender<()>,
    },
    /// Replace the account material and proxy the collection connects with.
    /// The runner reconnects at once when either differs from what is in use.
    UpdateAuthentication(DanmuAuthentication),
    /// Stop collection entirely
    Stop(CollectionStopReason),
}

/// Account material for a collection's connection. `Debug` never prints it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DanmuAuthentication {
    pub cookies: Option<String>,
    pub extras: Option<std::collections::HashMap<String, String>>,
    /// The account's network path; its `Debug` hides the login.
    pub proxy: Option<platforms_parser::danmaku::DanmuProxy>,
    /// Chat was meant to use an account, and none could be used.
    pub signed_out: bool,
}

impl std::fmt::Debug for DanmuAuthentication {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DanmuAuthentication")
            .field("cookies", &self.cookies.as_ref().map(|_| "[redacted]"))
            .field("extras", &self.extras.as_ref().map(|_| "[redacted]"))
            .field("proxy", &self.proxy)
            .field("signed_out", &self.signed_out)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use srec_core::utils::required_channel::Delivery;

    #[tokio::test]
    async fn coordination_delivery_is_lossless_and_drains_before_shutdown() {
        const EVENT_COUNT: usize = 1_024;

        let (coordination_tx, mut coordination_rx) = danmu_coordination_channel();
        let publisher =
            DanmuEventPublisher::new(1).with_coordination_sender(coordination_tx.clone());
        let _dormant_observer = publisher.subscribe();

        for index in 0..EVENT_COUNT {
            publisher.publish(DanmuEvent::SegmentCompleted {
                session_id: format!("session-{index}"),
                streamer_id: "streamer-1".to_string(),
                segment_id: index.to_string(),
                output_path: PathBuf::from(format!("segment-{index}.xml")),
                message_count: index as u64,
            });
        }

        let consumer = tokio::spawn(async move {
            let mut received = 0;
            let acknowledgement = loop {
                let event = match coordination_rx
                    .recv()
                    .await
                    .expect("coordination channel stays open until shutdown")
                {
                    Delivery::Event(event) => event,
                    Delivery::Shutdown(acknowledgement) => break acknowledgement,
                };
                let DanmuEvent::SegmentCompleted {
                    session_id,
                    segment_id,
                    message_count,
                    ..
                } = event
                else {
                    panic!("unexpected coordination event");
                };
                assert_eq!(session_id, format!("session-{received}"));
                assert_eq!(segment_id, received.to_string());
                assert_eq!(message_count, received as u64);
                received += 1;
            };
            acknowledgement
                .send(Vec::new())
                .expect("shutdown waits for the acknowledgement");
            received
        });

        coordination_tx
            .shutdown()
            .await
            .expect("shutdown is acknowledged after queued events");

        assert_eq!(
            consumer.await.expect("consumer task completes"),
            EVENT_COUNT
        );
        assert!(
            matches!(
                coordination_tx.publish(DanmuEvent::CollectionStopped {
                    session_id: "late-session".to_string(),
                    total_count: 0,
                }),
                Publish::ClosedByShutdown
            ),
            "an event must not be admitted behind the shutdown marker"
        );
    }
}
