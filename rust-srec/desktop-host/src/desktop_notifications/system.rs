//! Notifications sent by this process instead of the shell.

use std::path::Path;

/// Identity the notifications are sent under. It is also the app's bundle
/// identifier, so the system's notification settings show one entry.
const APP_ID: &str = "com.hua0512.rust-srec";

#[cfg(target_os = "macos")]
pub(super) fn show(_data_dir: &Path, title: &str, body: &str) -> Result<(), String> {
    // Fails when the identity was set before, which is the state wanted here.
    let _ = notify_rust::set_application(APP_ID);
    notify_rust::Notification::new()
        .summary(title)
        .body(body)
        .show()
        .map(|_| ())
        .map_err(|error| format!("macOS could not submit the notification: {error}"))
}

#[cfg(windows)]
pub(super) fn show(data_dir: &Path, title: &str, body: &str) -> Result<(), String> {
    windows::show(data_dir, title, body).map_err(|error| format!("{error:#}"))
}

#[cfg(windows)]
mod windows {
    use std::path::{Path, PathBuf};

    use anyhow::Context;

    use super::APP_ID;
    use crate::desktop_notifications::APP_DISPLAY_NAME;

    const NOTIFICATION_ICON_FILENAME: &str = "notification.png";
    const NOTIFICATION_ICON_BYTES: &[u8] = include_bytes!("../../../desktop/icons/128x128.png");

    /// Write the bundled notification icon to `data_dir`, refreshing the file on
    /// disk whenever the bundled icon changes across app upgrades.
    fn sync_notification_icon(data_dir: &Path, icon_bytes: &[u8]) -> anyhow::Result<PathBuf> {
        let icon_path = data_dir.join(NOTIFICATION_ICON_FILENAME);
        let up_to_date = std::fs::read(&icon_path)
            .map(|existing| existing == icon_bytes)
            .unwrap_or(false);
        if !up_to_date {
            std::fs::write(&icon_path, icon_bytes).with_context(|| {
                format!(
                    "Failed to write notification icon at {}",
                    icon_path.display()
                )
            })?;
        }
        Ok(icon_path)
    }

    /// Register the identity used to send the toast, including for portable
    /// builds that have never run an installer. Only per-user display metadata
    /// is written; existing installer activation settings and OS notification
    /// preferences are kept.
    pub(super) fn show(data_dir: &Path, title: &str, body: &str) -> anyhow::Result<()> {
        let icon_path = sync_notification_icon(data_dir, NOTIFICATION_ICON_BYTES)?;
        let registration = windows_registry::CURRENT_USER
            .create(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
            .context("Failed to register the Windows notification identity")?;
        registration
            .set_string("DisplayName", APP_DISPLAY_NAME)
            .context("Failed to register the Windows notification display name")?;
        registration
            .set_string("IconUri", icon_path.to_string_lossy())
            .context("Failed to register the Windows notification icon")?;
        registration
            .set_string("IconBackgroundColor", "0")
            .context("Failed to register the Windows notification icon background")?;

        notify_rust::Notification::new()
            .app_id(APP_ID)
            .summary(title)
            .body(body)
            .show()
            .context("Windows could not submit the notification")?;
        Ok(())
    }
}
