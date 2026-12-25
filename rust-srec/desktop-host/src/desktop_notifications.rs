use std::io;
use std::path::{Path, PathBuf};

use rust_srec::backend::{NotificationEvent, NotificationPriority};
use serde::{Deserialize, Serialize};

use crate::host::{HostState, lock};
use crate::i18n::{DesktopLocale, t_str_in};
use crate::json_file::write_json_atomically;
use crate::protocol::Event;

#[cfg(any(windows, target_os = "macos"))]
mod system;

pub(crate) const APP_DISPLAY_NAME: &str = "Rust-Srec";

/// A notification for the shell to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopNotification {
    pub(crate) title: String,
    pub(crate) body: String,
    /// What a click opens.
    pub(crate) streamer_id: Option<String>,
    pub(crate) session_id: Option<String>,
}

impl DesktopNotification {
    pub(crate) fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            streamer_id: None,
            session_id: None,
        }
    }

    pub(crate) fn for_event(event: &NotificationEvent, locale: DesktopLocale) -> Self {
        Self {
            title: event.title_in(locale.as_str()),
            body: event.description_in(locale.as_str()),
            streamer_id: event.streamer_id().map(str::to_owned),
            session_id: event.session_id().map(str::to_owned),
        }
    }
}

/// The notification of the test button.
pub(crate) fn test_notification(state: &HostState) -> DesktopNotification {
    DesktopNotification::new(
        APP_DISPLAY_NAME,
        t_str_in!(state.active_locale(), "notifications.test_body"),
    )
}

/// Show a notification from this process, for a shell that cannot: Electron
/// needs a Start menu shortcut on Windows and a signed app on macOS.
pub(crate) async fn show_system_notification(
    state: &HostState,
    title: String,
    body: String,
) -> Result<(), String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let data_dir = state.data_dir.clone();
        // Registry and file access and the delivery itself all block.
        tokio::task::spawn_blocking(move || system::show(&data_dir, &title, &body))
            .await
            .map_err(|error| error.to_string())?
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (state, title, body);
        Err("Only the desktop shell shows notifications on this system".to_string())
    }
}

/// Event types that should trigger native desktop notifications by default.
/// Focus on "stream online" and error conditions.
const DEFAULT_DESKTOP_NOTIFICATION_EVENT_TYPES: &[&str] = &[
    "stream_online",
    "download_error",
    "pipeline_failed",
    "pipeline_queue_critical",
    "fatal_error",
    "out_of_space",
    "credential_refresh_failed",
    "credential_invalid",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopNotificationConfig {
    pub enabled: bool,
    pub min_priority: NotificationPriority,
    pub event_types: Vec<String>,
}

impl Default for DesktopNotificationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_priority: NotificationPriority::Normal,
            event_types: DEFAULT_DESKTOP_NOTIFICATION_EVENT_TYPES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

pub(crate) fn load_or_create_desktop_notifications_config(
    data_dir: &Path,
) -> io::Result<DesktopNotificationConfig> {
    let config_path = desktop_notifications_config_path(data_dir);
    if config_path.exists() {
        let raw = std::fs::read_to_string(&config_path)?;
        let cfg = serde_json::from_str::<DesktopNotificationConfig>(&raw)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        return Ok(cfg);
    }

    let cfg = DesktopNotificationConfig::default();
    persist_desktop_notifications_config(data_dir, &cfg)?;
    Ok(cfg)
}

fn persist_desktop_notifications_config(
    data_dir: &Path,
    cfg: &DesktopNotificationConfig,
) -> io::Result<()> {
    write_json_atomically(&desktop_notifications_config_path(data_dir), cfg)
}

pub(crate) fn should_deliver_desktop_notification(
    cfg: &DesktopNotificationConfig,
    event: &NotificationEvent,
) -> bool {
    if !cfg.enabled {
        return false;
    }

    if event.priority() < cfg.min_priority {
        return false;
    }

    if cfg.event_types.is_empty() {
        return false;
    }

    cfg.event_types.iter().any(|t| t == event.event_type())
}

/// Store `config` and use it from now on.
pub(crate) async fn set_desktop_notifications(
    state: &HostState,
    config: DesktopNotificationConfig,
) -> Result<(), String> {
    let _write_guard = state.notifications_write_lock.lock().await;
    *lock(&state.desktop_notifications) = config.clone();
    state.emit(&Event::NotificationsUpdated(config.clone()));

    let data_dir = state.data_dir.clone();
    tokio::task::spawn_blocking(move || persist_desktop_notifications_config(&data_dir, &config))
        .await
        .map_err(|error| format!("Failed to store the notification settings: {error}"))?
        .map_err(|error| format!("Failed to store the notification settings: {error}"))
}

fn desktop_notifications_config_path(data_dir: &Path) -> PathBuf {
    data_dir.join("desktop_notifications.json")
}

impl HostState {
    pub(crate) fn desktop_notifications(&self) -> DesktopNotificationConfig {
        lock(&self.desktop_notifications).clone()
    }
}
