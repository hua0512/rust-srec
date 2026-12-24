//! What the running backend triggers outside its own API: tray updates,
//! notifications, and keeping the computer awake.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rust_srec::backend::{
    DownloadManagerEvent, DownloadProgressEvent, NotificationEvent, ServiceContainer,
};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::desktop_notifications::{DesktopNotification, should_deliver_desktop_notification};
use crate::host::HostState;
use crate::protocol::Event;
use crate::sleep_inhibitor::SleepInhibitorWorker;

/// Minimum interval between progress-driven tray refreshes while recording.
const TRAY_PROGRESS_THROTTLE: Duration = Duration::from_secs(2);

/// Follow `container` until it stops.
pub(crate) fn spawn(state: &Arc<HostState>, container: &Arc<ServiceContainer>) {
    tokio::spawn(stop_on_runtime_failure(state.clone(), container.clone()));
    tokio::spawn(forward_notifications(
        state.clone(),
        container.notification_service().subscribe(),
        container.cancellation_token(),
    ));
    tokio::spawn(follow_recordings(state.clone(), container.clone()));
}

/// End the process when a critical part of the backend fails. The shell starts
/// it again.
async fn stop_on_runtime_failure(state: Arc<HostState>, container: Arc<ServiceContainer>) {
    let cancellation_token = container.cancellation_token();
    let failure = tokio::select! {
        biased;
        failure = container.wait_for_runtime_failure() => failure,
        _ = cancellation_token.cancelled() => return,
    };
    let message = failure.to_string();
    tracing::error!(failure = %message, "Critical backend failure");
    state.emit(&Event::Fatal { message });
    state.request_exit(1, "a critical part of the backend failed");
}

/// Keep the tray status and the sleep inhibitor in line with the recordings
/// and the settings.
async fn follow_recordings(state: Arc<HostState>, container: Arc<ServiceContainer>) {
    let sleep_inhibitor = SleepInhibitorWorker::spawn();
    let mut events = container.subscribe_download_events();
    let cancellation_token = container.cancellation_token();

    let sync_now = || {
        let summary = container.active_recording_summary();
        sleep_inhibitor.sync(
            state.desktop_settings().prevent_sleep_while_recording,
            summary.active_count,
        );
        state.update_tray(|tray| tray.set_activity(summary));
    };

    sync_now();
    let mut last_sync = Instant::now();
    let mut progress_dirty = false;

    loop {
        let flush_deadline = tokio::time::Instant::from_std(last_sync + TRAY_PROGRESS_THROTTLE);

        let sync = tokio::select! {
            _ = cancellation_token.cancelled() => return,
            _ = state.settings_notify.notified() => true,
            _ = tokio::time::sleep_until(flush_deadline), if progress_dirty => true,
            event = events.recv() => match event {
                Ok(DownloadManagerEvent::Terminal(_))
                | Ok(DownloadManagerEvent::Progress(DownloadProgressEvent::DownloadStarted {
                    ..
                })) => true,
                Ok(DownloadManagerEvent::Progress(DownloadProgressEvent::Progress { .. })) => {
                    progress_dirty = true;
                    last_sync.elapsed() >= TRAY_PROGRESS_THROTTLE
                }
                Ok(DownloadManagerEvent::Progress(_)) => false,
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "Tray updates fell behind the download events");
                    true
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
        };
        if sync {
            sync_now();
            last_sync = Instant::now();
            progress_dirty = false;
        }
    }
}

/// Hand the events the user wants to hear about to the shell.
async fn forward_notifications(
    state: Arc<HostState>,
    mut events: broadcast::Receiver<NotificationEvent>,
    cancellation_token: CancellationToken,
) {
    loop {
        let event = tokio::select! {
            _ = cancellation_token.cancelled() => return,
            event = events.recv() => event,
        };
        match event {
            Ok(event) => {
                if should_deliver_desktop_notification(&state.desktop_notifications(), &event) {
                    state.emit(&Event::Notify(DesktopNotification::for_event(
                        &event,
                        state.active_locale(),
                    )));
                }
            }
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                tracing::warn!(
                    missed,
                    "Desktop notifications fell behind the backend events"
                );
            }
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}
