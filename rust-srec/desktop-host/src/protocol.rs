//! One JSON message per line between the shell and this process.
//!
//! - Request: `{"id": 1, "method": "...", "params": {...}}`
//! - Reply: `{"id": 1, "ok": ...}` or `{"id": 1, "error": "..."}`
//! - Event: `{"event": "...", "payload": ...}`
//!
//! The TypeScript side of these types is
//! `rust-srec/desktop/src/main/host-protocol.ts`.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::time::Duration;

use rust_srec::backend::ActiveRecordings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::boot_error::{BootFailure, BootStage};
use crate::desktop_notifications::{DesktopNotification, DesktopNotificationConfig};
use crate::desktop_settings::{BackendMode, DesktopSettings};
use crate::tray::{StreamerEntry, TraySnapshot};
use crate::updates::UpdateNotice;

/// Messages waiting for the shell to read them. The largest regular sender is
/// the tray, one message every two seconds while something records, so a shell
/// that stopped reading loses nothing for half an hour.
const OUTGOING_CAPACITY: usize = 1024;
/// Requests read but not yet started. Reading pauses when it is full.
const INCOMING_CAPACITY: usize = 64;
/// How long the last messages may take to reach a shell that no longer reads.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Deserialize)]
pub(crate) struct Request {
    pub(crate) id: u64,
    pub(crate) method: String,
    #[serde(default)]
    pub(crate) params: Value,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Reply<'a> {
    Ok { id: u64, ok: &'a Value },
    Error { id: u64, error: &'a str },
}

/// What the shell needs to open its window, sent once before any other event.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Listening {
    /// Address of the API. In local mode it accepts connections from now on
    /// and answers them after `ready`. `None` when no port could be bound,
    /// which `boot-failed` then explains.
    pub(crate) url: Option<String>,
    pub(crate) mode: BackendMode,
    pub(crate) remote_url: Option<String>,
    pub(crate) app_version: &'static str,
    /// The version that ran before, when it was another one.
    pub(crate) previous_version: Option<String>,
    /// The language chosen in the settings, if any.
    pub(crate) saved_locale: Option<&'static str>,
    /// The language of the texts this process sends.
    pub(crate) locale: &'static str,
    pub(crate) settings: DesktopSettings,
    pub(crate) notifications: DesktopNotificationConfig,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct BootProgress {
    pub(crate) step: usize,
    pub(crate) steps: usize,
}

/// The recordings that are not finished yet.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Drain {
    /// Counts direct downloads as well.
    pub(crate) active_recordings: usize,
    pub(crate) streamers: Vec<StreamerEntry>,
}

impl From<&ActiveRecordings> for Drain {
    fn from(recordings: &ActiveRecordings) -> Self {
        Self {
            active_recordings: recordings.count,
            streamers: recordings.streamers.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(
    tag = "event",
    content = "payload",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Event {
    Listening(Box<Listening>),
    /// The boot reached `stage`.
    Boot {
        stage: BootStage,
        /// How far the update of an existing database is.
        progress: Option<BootProgress>,
    },
    /// The backend answers requests.
    Ready,
    /// The backend did not start. The process stays up to answer requests
    /// about it until it is told to stop.
    BootFailed(BootFailure),
    /// What the tray icon shows. Sent only when something in it changed.
    Tray(TraySnapshot),
    /// Whether the desktop shows tray icons. Linux only; elsewhere it always
    /// does.
    #[cfg(target_os = "linux")]
    TrayArea {
        shown: bool,
    },
    Notify(DesktopNotification),
    /// The process is finishing these recordings and exits when that is done.
    /// Sent again when one is finished.
    Drain(Drain),
    SettingsUpdated(DesktopSettings),
    NotificationsUpdated(DesktopNotificationConfig),
    UpdateAvailable(UpdateNotice),
    /// A license link is waiting. The token is only handed out on request, by
    /// `peek_pending_license_deep_link`.
    LicenseLink,
    /// A critical part of the backend failed. `drain` and the exit follow.
    Fatal {
        message: String,
    },
}

enum Outgoing {
    Line(Vec<u8>),
    Close(oneshot::Sender<()>),
}

/// Sends messages to the shell. Sending never waits for the shell, so one that
/// stopped reading cannot hold up a recording.
#[derive(Clone)]
pub(crate) struct Outbox {
    queue: mpsc::Sender<Outgoing>,
}

impl Outbox {
    /// Start the thread that writes to `output`.
    pub(crate) fn start(output: File) -> io::Result<Self> {
        let (queue, mut messages) = mpsc::channel(OUTGOING_CAPACITY);
        std::thread::Builder::new()
            .name("protocol-writer".to_string())
            .spawn(move || write_messages(output, &mut messages))?;
        Ok(Self { queue })
    }

    /// Send `event`, or drop it when the shell is not reading. Returns whether
    /// it was sent.
    pub(crate) fn emit(&self, event: &Event) -> bool {
        let Some(line) = to_line(event) else {
            return false;
        };
        let sent = self.queue.try_send(Outgoing::Line(line));
        if let Err(mpsc::error::TrySendError::Full(_)) = sent {
            tracing::warn!("The desktop shell stopped reading; dropped an event");
        }
        sent.is_ok()
    }

    /// Answer the request `id`. Replies wait for room in the queue because the
    /// shell keeps a pending call for each.
    pub(crate) async fn reply(&self, id: u64, result: &Result<Value, String>) {
        let reply = match result {
            Ok(ok) => Reply::Ok { id, ok },
            Err(error) => Reply::Error { id, error },
        };
        if let Some(line) = to_line(&reply)
            && self.queue.send(Outgoing::Line(line)).await.is_err()
        {
            tracing::debug!(id, "The desktop shell is gone; dropped a reply");
        }
    }

    /// Wait until everything sent so far has been written.
    pub(crate) async fn flush(&self) {
        let (done, written) = oneshot::channel();
        let flushed = tokio::time::timeout(FLUSH_TIMEOUT, async {
            if self.queue.send(Outgoing::Close(done)).await.is_ok() {
                // An error means the writer ended early, so nothing is left.
                let _ = written.await;
            }
        });
        if flushed.await.is_err() {
            tracing::warn!("The desktop shell did not read the last messages in time");
        }
    }
}

fn to_line(message: &impl Serialize) -> Option<Vec<u8>> {
    match serde_json::to_vec(message) {
        Ok(mut line) => {
            line.push(b'\n');
            Some(line)
        }
        Err(error) => {
            tracing::error!(%error, "Failed to serialize a message for the desktop shell");
            None
        }
    }
}

fn write_messages(mut output: impl Write, messages: &mut mpsc::Receiver<Outgoing>) {
    while let Some(message) = messages.blocking_recv() {
        match message {
            Outgoing::Line(line) => {
                if let Err(error) = output.write_all(&line) {
                    tracing::warn!(%error, "Lost the connection to the desktop shell");
                    return;
                }
            }
            Outgoing::Close(done) => {
                // The receiver may have given up waiting.
                let _ = done.send(());
                return;
            }
        }
    }
}

/// Start the thread that reads requests from `input`. The channel closes when
/// the shell closes its end, which it also does by exiting.
pub(crate) fn read_requests(input: File) -> io::Result<mpsc::Receiver<Request>> {
    let (sender, requests) = mpsc::channel(INCOMING_CAPACITY);
    std::thread::Builder::new()
        .name("protocol-reader".to_string())
        .spawn(move || forward_requests(BufReader::new(input), &sender))?;
    Ok(requests)
}

fn forward_requests(mut input: impl BufRead, requests: &mpsc::Sender<Request>) {
    let mut line = Vec::new();
    loop {
        line.clear();
        match input.read_until(b'\n', &mut line) {
            Ok(0) => return,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "Failed to read from the desktop shell");
                return;
            }
        }
        match serde_json::from_slice(&line) {
            Ok(request) => {
                if requests.blocking_send(request).is_err() {
                    return;
                }
            }
            // The position only: the line itself may hold a password.
            Err(error) => tracing::warn!(
                column = error.column(),
                "Ignored a malformed message from the desktop shell"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_malformed_line_does_not_stop_later_requests() {
        let input: &[u8] = b"{\"id\":1,\"method\":\"first\"}\nnot json\n{\"id\":2,\"method\":\"second\",\"params\":{\"a\":1}}\n";
        let (sender, mut requests) = mpsc::channel(4);

        forward_requests(input, &sender);
        drop(sender);

        let first = requests.blocking_recv().expect("first request");
        assert_eq!((first.id, first.method.as_str()), (1, "first"));
        assert_eq!(first.params, Value::Null);
        let second = requests.blocking_recv().expect("second request");
        assert_eq!((second.id, second.method.as_str()), (2, "second"));
        assert_eq!(second.params, serde_json::json!({ "a": 1 }));
        assert!(requests.blocking_recv().is_none());
    }
}
