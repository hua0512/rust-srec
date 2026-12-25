//! Helpers shared by the unit tests of several modules.

use std::path::PathBuf;

use tokio::sync::watch;

use crate::desktop_notifications::DesktopNotificationConfig;
use crate::desktop_settings::DesktopSettings;
use crate::host::{BootPhase, HostSetup, HostState};
use crate::i18n::DesktopLocale;
use crate::protocol::Outbox;

/// The state of a local-mode host that has not started its backend. What it
/// sends to the shell is discarded.
pub(crate) fn host_state() -> HostState {
    let outbox =
        Outbox::start(tempfile::tempfile().expect("create temp file")).expect("start outbox");
    let (_, boot_phase) = watch::channel(BootPhase::Preparing);
    HostState::new(HostSetup {
        outbox,
        boot_phase,
        data_dir: PathBuf::new(),
        log_dir: PathBuf::new(),
        app_path: None,
        videos_dir: None,
        desktop_notifications: DesktopNotificationConfig::default(),
        desktop_settings: DesktopSettings::default(),
        initial_locale: DesktopLocale::En,
        remote_url: None,
    })
}
