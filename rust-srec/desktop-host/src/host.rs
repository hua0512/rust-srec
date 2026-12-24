//! State of the running host, and how it starts and stops.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rust_srec::backend::{self, ActiveRecordings};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::args::Args;
use crate::autostart;
use crate::boot;
use crate::commands;
use crate::desktop_notifications::{
    DesktopNotificationConfig, load_or_create_desktop_notifications_config,
};
use crate::desktop_settings::{BackendMode, DesktopSettings, load_desktop_settings_or_fallback};
use crate::i18n::{self, DesktopLocale, t_str_in};
use crate::protocol::{self, Event, Listening, Outbox};
use crate::signals;
use crate::stdio::ProtocolStdio;
use crate::tray::TrayState;
use crate::updates::{self, UpdateCheck};

/// Cooperative drain budget handed to `ServiceContainer::shutdown_with_hard_cap`.
const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(30);

/// Wall-clock cap on the whole drain.
///
/// Past this cap `shutdown_with_hard_cap` aborts the remaining tasks, which is
/// what kills their ffmpeg and streamlink children. Ending the process without
/// it, or being killed by the shell before it, would leave them running.
const SHUTDOWN_HARD_CAP: Duration = Duration::from_secs(60);

/// Wall-clock cap on waiting for the boot task before the exit path contains
/// the backend.
///
/// `ServiceContainer::initialize` is not cancellable and must not overlap
/// `shutdown_with_hard_cap`, or work spawned after the drain would outlive it.
/// An exit requested while services are starting therefore waits for the boot
/// task to return. Past this cap the exit path proceeds anyway: a boot wedged
/// that long is already beyond cooperative cleanup.
const BOOT_SETTLE_CAP: Duration = Duration::from_secs(60);

/// The longest a host holds the database after it began to stop.
const LONGEST_STOP: Duration = BOOT_SETTLE_CAP.saturating_add(SHUTDOWN_HARD_CAP);

/// How often the shell hears which recordings are not finished yet.
const DRAIN_REPORT_INTERVAL: Duration = Duration::from_millis(250);

/// Boot progress as seen by the exit path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BootPhase {
    /// Nothing that can own a recording process has been started.
    Preparing,
    /// `ServiceContainer::initialize` has been entered: actors, downloads and
    /// pipeline workers may exist from here on.
    Services,
    /// The boot task returned; the exit path owns the container from here on.
    Settled,
}

/// Outcome of waiting for the boot task before containing the backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BootSettle {
    /// The boot task never entered `BootPhase::Services`, and once cancelled it
    /// cannot enter it any more.
    NotStarted,
    Settled,
    /// The boot task ended without settling (a panic dropped its sender).
    Abandoned,
    TimedOut,
}

/// Wait until the boot task can no longer be inside
/// `ServiceContainer::initialize`.
///
/// Caller contract: cancel the boot task (`HostState::init_cancel`) before
/// calling this. The boot task publishes `BootPhase::Services` before it checks
/// that token, so a `Preparing` reading here proves the boot task will observe
/// the cancellation and return before starting services.
async fn wait_for_boot_settled(
    mut boot_phase: watch::Receiver<BootPhase>,
    cap: Duration,
) -> BootSettle {
    if *boot_phase.borrow() == BootPhase::Preparing {
        return BootSettle::NotStarted;
    }
    match tokio::time::timeout(
        cap,
        boot_phase.wait_for(|phase| *phase == BootPhase::Settled),
    )
    .await
    {
        Ok(Ok(_)) => BootSettle::Settled,
        Ok(Err(_)) => BootSettle::Abandoned,
        Err(_) => BootSettle::TimedOut,
    }
}

pub(crate) struct HostState {
    pub(crate) outbox: Outbox,
    container: Mutex<Option<Arc<backend::ServiceContainer>>>,
    log_guard: Mutex<Option<tracing_appender::non_blocking::WorkerGuard>>,
    /// Held until the process ends, so no other backend opens the database.
    lease: Mutex<Option<backend::RuntimeLease>>,

    /// Cancelled when an exit is requested. The boot task checks it between
    /// steps, and it also tells the rest of the process that it is stopping.
    pub(crate) init_cancel: CancellationToken,
    /// The exit code once an exit is requested. The first request decides it.
    exit: watch::Sender<Option<u8>>,
    /// Published by the boot task; read by the exit path through
    /// `wait_for_boot_settled`.
    boot_phase: watch::Receiver<BootPhase>,

    pub(crate) data_dir: PathBuf,
    pub(crate) log_dir: PathBuf,
    /// Program that sign-in to the computer starts, when the shell named one.
    pub(crate) app_path: Option<PathBuf>,
    /// The user's videos folder, when the shell named it.
    pub(crate) videos_dir: Option<PathBuf>,
    pub(crate) desktop_notifications: Mutex<DesktopNotificationConfig>,
    pub(crate) desktop_settings: Mutex<DesktopSettings>,
    active_locale: AtomicU8,
    pub(crate) settings_write_lock: tokio::sync::Mutex<()>,
    pub(crate) notifications_write_lock: tokio::sync::Mutex<()>,
    pub(crate) active_backend_mode: BackendMode,
    pub(crate) active_remote_url: Option<String>,
    pub(crate) settings_notify: tokio::sync::Notify,
    pub(crate) tray: Mutex<TrayState>,
    pending_license_token: Mutex<Option<String>>,
    update_check: Mutex<Option<UpdateCheck>>,
}

/// What [`HostState::new`] cannot work out itself.
pub(crate) struct HostSetup {
    pub(crate) outbox: Outbox,
    pub(crate) boot_phase: watch::Receiver<BootPhase>,
    pub(crate) data_dir: PathBuf,
    pub(crate) log_dir: PathBuf,
    pub(crate) app_path: Option<PathBuf>,
    pub(crate) videos_dir: Option<PathBuf>,
    pub(crate) desktop_notifications: DesktopNotificationConfig,
    pub(crate) desktop_settings: DesktopSettings,
    pub(crate) initial_locale: DesktopLocale,
    /// Address of the remote server, or `None` in local mode.
    pub(crate) remote_url: Option<String>,
}

impl HostState {
    pub(crate) fn new(setup: HostSetup) -> Self {
        let remote_host = setup.remote_url.as_deref().map(format_remote_host);
        Self {
            outbox: setup.outbox,
            container: Mutex::new(None),
            log_guard: Mutex::new(None),
            lease: Mutex::new(None),
            init_cancel: CancellationToken::new(),
            exit: watch::Sender::new(None),
            boot_phase: setup.boot_phase,
            data_dir: setup.data_dir,
            log_dir: setup.log_dir,
            app_path: setup.app_path,
            videos_dir: setup.videos_dir,
            desktop_notifications: Mutex::new(setup.desktop_notifications),
            desktop_settings: Mutex::new(setup.desktop_settings),
            active_locale: AtomicU8::new(setup.initial_locale as u8),
            settings_write_lock: tokio::sync::Mutex::new(()),
            notifications_write_lock: tokio::sync::Mutex::new(()),
            active_backend_mode: if setup.remote_url.is_some() {
                BackendMode::Remote
            } else {
                BackendMode::Local
            },
            active_remote_url: setup.remote_url,
            settings_notify: tokio::sync::Notify::new(),
            tray: Mutex::new(TrayState::new(remote_host, setup.initial_locale)),
            pending_license_token: Mutex::new(None),
            update_check: Mutex::new(None),
        }
    }

    pub(crate) fn last_update_check(&self) -> Option<UpdateCheck> {
        lock(&self.update_check).clone()
    }

    pub(crate) fn set_last_update_check(&self, check: UpdateCheck) {
        *lock(&self.update_check) = Some(check);
    }

    /// Send `event` to the shell. Returns whether it was sent.
    pub(crate) fn emit(&self, event: &Event) -> bool {
        self.outbox.emit(event)
    }

    pub(crate) fn set_pending_license_token(&self, token: String) {
        *lock(&self.pending_license_token) = Some(token);
    }

    pub(crate) fn peek_pending_license_token(&self) -> Option<String> {
        lock(&self.pending_license_token).clone()
    }

    /// Clear the pending token only if it still matches `expected`, preserving
    /// any newer deep-link token that arrived while the previous prompt was active.
    pub(crate) fn clear_pending_license_token(&self, expected: &str) -> bool {
        let mut token = lock(&self.pending_license_token);
        if token.as_deref() != Some(expected) {
            return false;
        }
        *token = None;
        true
    }

    pub(crate) fn active_locale(&self) -> DesktopLocale {
        DesktopLocale::from_u8(self.active_locale.load(Ordering::Acquire))
    }

    pub(crate) fn set_active_locale(&self, locale: DesktopLocale) {
        self.active_locale.store(locale as u8, Ordering::Release);
    }

    pub(crate) fn set_container(&self, container: Arc<backend::ServiceContainer>) {
        *lock(&self.container) = Some(container);
    }

    pub(crate) fn set_log_guard(&self, log_guard: tracing_appender::non_blocking::WorkerGuard) {
        *lock(&self.log_guard) = Some(log_guard);
    }

    pub(crate) fn set_lease(&self, lease: backend::RuntimeLease) {
        *lock(&self.lease) = Some(lease);
    }

    pub(crate) fn backend(&self) -> Option<Arc<backend::ServiceContainer>> {
        lock(&self.container).clone()
    }

    /// Whether the boot task returns within `cap`. A boot task that ended
    /// without settling (a panic dropped its sender) counts as returned.
    pub(crate) async fn boot_returned_within(&self, cap: Duration) -> bool {
        let mut boot_phase = self.boot_phase.clone();
        tokio::time::timeout(
            cap,
            boot_phase.wait_for(|phase| *phase == BootPhase::Settled),
        )
        .await
        .is_ok()
    }

    pub(crate) fn active_recordings(&self) -> ActiveRecordings {
        self.backend()
            .map(|container| container.active_recordings())
            .unwrap_or_default()
    }

    /// Stop the process with `code` once the backend is drained. Later
    /// requests change nothing.
    pub(crate) fn request_exit(&self, code: u8, reason: &'static str) {
        let first = self.exit.send_if_modified(|exit| {
            let first = exit.is_none();
            exit.get_or_insert(code);
            first
        });
        if first {
            tracing::info!(reason, code, "Desktop host is stopping");
            // The drain that follows reads the boot phase after this; see
            // `wait_for_boot_settled` for the ordering it relies on.
            self.init_cancel.cancel();
        }
    }

    /// Whether an exit has been requested.
    pub(crate) fn exiting(&self) -> bool {
        self.init_cancel.is_cancelled()
    }

    async fn exit_requested(&self) -> u8 {
        let mut exit = self.exit.subscribe();
        // The sender lives in `self`, so waiting cannot fail.
        exit.wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|code| *code)
            .unwrap_or_default()
    }
}

/// Lock `mutex`. The values here are replaced whole, so one written by a task
/// that panicked is still complete.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn format_remote_host(remote_url: &str) -> String {
    match url::Url::parse(remote_url) {
        Ok(url) => match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_string(),
            _ => remote_url.to_string(),
        },
        Err(_) => remote_url.to_string(),
    }
}

/// Serve the shell until an exit is requested, then drain the backend.
pub(crate) async fn serve(args: Args, stdio: ProtocolStdio) -> ExitCode {
    backend::install_rustls_provider();

    let connected = Outbox::start(stdio.output)
        .and_then(|outbox| Ok((outbox, protocol::read_requests(stdio.input)?)));
    let (outbox, requests) = match connected {
        Ok(connected) => connected,
        Err(error) => {
            eprintln!("Failed to start the connection to the desktop shell: {error}");
            return ExitCode::FAILURE;
        }
    };

    let folders = std::fs::create_dir_all(&args.data_dir)
        .and_then(|()| std::fs::create_dir_all(&args.log_dir));
    let desktop_settings = load_desktop_settings_or_fallback(&args.data_dir);
    let desktop_notifications =
        load_or_create_desktop_notifications_config(&args.data_dir).unwrap_or_default();
    let saved_locale = desktop_settings.saved_locale();
    let initial_locale = i18n::resolve_initial_locale(saved_locale);
    let remote_url = desktop_settings.remote_backend();

    let (target, url) = match &remote_url {
        Some(url) => (boot::Target::Remote, Some(url.clone())),
        None => {
            let listener = boot::bind_api(args.port);
            let url = listener
                .as_ref()
                .ok()
                .and_then(|listener| listener.local_addr().ok())
                .map(|address| format!("http://{address}"));
            (boot::Target::Local(listener), url)
        }
    };

    let (boot_phase_tx, boot_phase) = watch::channel(BootPhase::Preparing);
    let state = Arc::new(HostState::new(HostSetup {
        outbox,
        boot_phase,
        data_dir: args.data_dir,
        log_dir: args.log_dir,
        app_path: args.app_path,
        videos_dir: args.videos_dir,
        desktop_notifications: desktop_notifications.clone(),
        desktop_settings: desktop_settings.clone(),
        initial_locale,
        remote_url,
    }));
    state.emit(&Event::Listening(Box::new(Listening {
        url,
        mode: state.active_backend_mode,
        remote_url: state.active_remote_url.clone(),
        app_version: env!("CARGO_PKG_VERSION"),
        previous_version: desktop_settings
            .last_version
            .clone()
            .filter(|version| version != env!("CARGO_PKG_VERSION")),
        saved_locale: saved_locale.map(DesktopLocale::as_str),
        locale: initial_locale.as_str(),
        settings: desktop_settings,
        notifications: desktop_notifications,
    })));
    state.update_tray(|_| {});
    #[cfg(target_os = "linux")]
    tokio::spawn(crate::tray_area::report(state.clone()));
    // Before requests are answered: one of them may turn it off.
    autostart::refresh(&state).await;

    tokio::spawn(commands::serve_requests(state.clone(), requests));
    match signals::stop_requested() {
        Ok(stop) => {
            let state = state.clone();
            tokio::spawn(async move {
                stop.await;
                state.request_exit(0, "asked by the operating system");
            });
        }
        Err(error) => tracing::warn!(%error, "Failed to listen for stop signals"),
    }
    tokio::spawn(boot::run(state.clone(), folders, target, boot_phase_tx));
    tokio::spawn(updates::announce_startup_update(state.clone()));

    let code = state.exit_requested().await;
    drain(&state).await;
    state.outbox.flush().await;
    // Dropping the guard writes the log lines that are still buffered.
    drop(lock(&state.log_guard).take());
    ExitCode::from(code)
}

/// Finalize the recordings and stop the backend, so no recording child
/// outlives the process.
async fn drain(state: &Arc<HostState>) {
    if lock(&state.lease).is_some()
        && let Err(error) = std::fs::write(stopping_file(&state.data_dir), "")
    {
        tracing::warn!(%error, "Could not leave a note that this process is stopping");
    }
    let mut recordings = state.active_recordings();
    state.update_tray(|tray| tray.set_shutting_down(recordings.clone()));
    state.emit(&Event::Drain((&recordings).into()));

    // On a task of its own, so a panic inside the drain does not skip the rest
    // of the exit.
    let mut contained = tokio::spawn(contain_backend(state.clone()));
    let result = loop {
        tokio::select! {
            result = &mut contained => break result,
            () = tokio::time::sleep(DRAIN_REPORT_INTERVAL) => {}
        }
        let left = state.active_recordings();
        if left.count != recordings.count
            || !left
                .streamers
                .iter()
                .map(|streamer| &streamer.id)
                .eq(recordings.streamers.iter().map(|streamer| &streamer.id))
        {
            state.emit(&Event::Drain((&left).into()));
        }
        recordings = left;
    };
    if result.is_err() {
        tracing::error!("Backend drain ended abnormally; continuing with the exit");
    }
}

/// Waits for the boot task first: `ServiceContainer::initialize` may still be
/// spawning the very work a concurrent drain would miss.
async fn contain_backend(state: Arc<HostState>) {
    if wait_for_boot_settled(state.boot_phase.clone(), BOOT_SETTLE_CAP).await
        == BootSettle::TimedOut
    {
        tracing::warn!(
            waited = ?BOOT_SETTLE_CAP,
            "The backend was still starting; continuing without waiting further"
        );
    }
    let Some(container) = state.backend() else {
        return;
    };
    if let Err(error) = container
        .shutdown_with_hard_cap(SHUTDOWN_GRACE_PERIOD, SHUTDOWN_HARD_CAP)
        .await
    {
        tracing::error!(%error, "Failed to shut the backend down cleanly");
    }
}

/// Written by a host that begins to stop and removed by the next one.
fn stopping_file(data_dir: &Path) -> PathBuf {
    data_dir.join("stopping")
}

/// Whether another host is finishing its recordings, so the database is free
/// soon. The user may open the app again while the process of a crashed one
/// still does that.
pub(crate) fn another_host_is_stopping(data_dir: &Path) -> bool {
    std::fs::metadata(stopping_file(data_dir))
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|began| began.elapsed().is_ok_and(|elapsed| elapsed < LONGEST_STOP))
}

/// Forget the host that stopped. Call it with the database's lease.
pub(crate) fn clear_stopping(data_dir: &Path) {
    if let Err(error) = std::fs::remove_file(stopping_file(data_dir))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "Could not remove the note of the stopped process");
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExitAction {
    Quit,
    Restart,
}

/// Texts of the question the shell asks before it stops running recordings.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExitPrompt {
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) confirm: String,
    pub(crate) cancel: String,
}

impl HostState {
    /// The question to ask before `action`, or `None` when nothing records or
    /// the user turned the question off.
    pub(crate) fn exit_prompt(&self, action: ExitAction) -> Option<ExitPrompt> {
        let active_count = self.active_recordings().count;
        if active_count == 0
            || self.exiting()
            || !self.desktop_settings().confirm_exit_while_recording
        {
            return None;
        }
        Some(action.prompt(active_count, self.active_locale()))
    }
}

impl ExitAction {
    fn prompt(self, active_count: usize, locale: DesktopLocale) -> ExitPrompt {
        let count = active_count.to_string();
        let (message, confirm) = match self {
            Self::Quit => (
                if active_count == 1 {
                    t_str_in!(locale, "dialog.quit.message_one")
                } else {
                    t_str_in!(locale, "dialog.quit.message_other", count = count.as_str())
                },
                t_str_in!(locale, "dialog.quit.confirm"),
            ),
            Self::Restart => (
                if active_count == 1 {
                    t_str_in!(locale, "dialog.restart.message_one")
                } else {
                    t_str_in!(
                        locale,
                        "dialog.restart.message_other",
                        count = count.as_str()
                    )
                },
                t_str_in!(locale, "dialog.restart.confirm"),
            ),
        };

        ExitPrompt {
            title: t_str_in!(locale, "dialog.active_recordings_title"),
            message,
            confirm,
            cancel: t_str_in!(locale, "dialog.keep_recording"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn boot_settle_does_not_wait_before_services_start() {
        let (_tx, rx) = watch::channel(BootPhase::Preparing);

        assert_eq!(
            wait_for_boot_settled(rx, Duration::from_secs(5)).await,
            BootSettle::NotStarted
        );
    }

    #[tokio::test]
    async fn boot_settle_waits_for_the_boot_task_to_return() {
        let (tx, rx) = watch::channel(BootPhase::Services);
        let waiter = tokio::spawn(wait_for_boot_settled(rx, Duration::from_secs(5)));
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());

        tx.send_replace(BootPhase::Settled);

        assert_eq!(waiter.await.expect("waiter task"), BootSettle::Settled);
    }

    #[tokio::test]
    async fn boot_settle_treats_a_dropped_boot_task_as_settled() {
        let (tx, rx) = watch::channel(BootPhase::Services);
        drop(tx);

        assert_eq!(
            wait_for_boot_settled(rx, Duration::from_secs(5)).await,
            BootSettle::Abandoned
        );
    }

    #[tokio::test]
    async fn boot_settle_gives_up_after_the_cap() {
        let (_tx, rx) = watch::channel(BootPhase::Services);

        assert_eq!(
            wait_for_boot_settled(rx, Duration::from_millis(20)).await,
            BootSettle::TimedOut
        );
    }

    #[test]
    fn clear_pending_license_token_preserves_newer_token() {
        let state = crate::test_support::host_state();

        state.set_pending_license_token("token_a".to_string());
        assert_eq!(
            state.peek_pending_license_token().as_deref(),
            Some("token_a")
        );

        // Newer token arrives before token_a is cleared.
        state.set_pending_license_token("token_b".to_string());
        assert!(!state.clear_pending_license_token("token_a"));
        assert_eq!(
            state.peek_pending_license_token().as_deref(),
            Some("token_b")
        );

        // Clearing the matching token empties the slot.
        assert!(state.clear_pending_license_token("token_b"));
        assert_eq!(state.peek_pending_license_token(), None);
    }
}
