//! Starting the app when the user signs in to the computer.

use std::io;

use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};

use crate::host::HostState;

/// Name of the login entry. Entries written by earlier versions have it too, so
/// changing it would leave those behind and start the app twice.
const ENTRY_NAME: &str = "rust-srec";

fn entry(state: &HostState) -> Result<AutoLaunch, String> {
    let app_path = state
        .app_path
        .as_deref()
        .ok_or_else(|| "Only the installed app can start with the computer".to_string())?;
    AutoLaunchBuilder::new()
        .set_app_name(ENTRY_NAME)
        .set_app_path(&app_path.to_string_lossy())
        // An entry for all users could only be removed by an administrator.
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()
        .map_err(|error| format!("Failed to prepare the autostart entry: {error}"))
}

/// Whether the app starts with the computer.
pub(crate) async fn is_enabled(state: &HostState) -> bool {
    let Ok(entry) = entry(state) else {
        return false;
    };
    let queried = tokio::task::spawn_blocking(move || entry.is_enabled()).await;
    match queried {
        Ok(Ok(enabled)) => enabled,
        Ok(Err(error)) => {
            tracing::warn!(%error, "Failed to query the autostart entry");
            false
        }
        Err(error) => {
            tracing::warn!(%error, "Failed to query the autostart entry");
            false
        }
    }
}

/// Point an existing entry to this app. Its path changes with the version of an
/// AppImage and when the app is installed somewhere else.
pub(crate) async fn refresh(state: &HostState) {
    if !is_enabled(state).await || already_names_app(state) {
        return;
    }
    if let Err(error) = set_enabled(state, true).await {
        tracing::warn!(%error, "Failed to update the autostart entry");
    }
}

/// macOS may tell the user about a new login item when the file is written, so
/// one that is right stays as it is.
#[cfg(target_os = "macos")]
fn already_names_app(state: &HostState) -> bool {
    let (Some(home), Some(app_path)) = (std::env::home_dir(), state.app_path.as_deref()) else {
        return false;
    };
    let file = home.join(format!("Library/LaunchAgents/{ENTRY_NAME}.plist"));
    std::fs::read_to_string(file)
        .is_ok_and(|entry| entry.contains(&format!("<string>{}</string>", app_path.display())))
}

#[cfg(not(target_os = "macos"))]
fn already_names_app(_state: &HostState) -> bool {
    false
}

/// Add or remove the login entry and return whether it exists afterwards.
pub(crate) async fn set_enabled(state: &HostState, enabled: bool) -> Result<bool, String> {
    let entry = entry(state)?;
    tokio::task::spawn_blocking(move || {
        if enabled {
            entry
                .enable()
                .map_err(|error| format!("Failed to enable autostart: {error}"))?;
        } else {
            match entry.disable() {
                Ok(()) => {}
                Err(auto_launch::Error::Io(error)) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("Failed to disable autostart: {error}")),
            }
        }
        entry
            .is_enabled()
            .map_err(|error| format!("Failed to query autostart state: {error}"))
    })
    .await
    .map_err(|error| format!("Failed to update autostart setting: {error}"))?
}
