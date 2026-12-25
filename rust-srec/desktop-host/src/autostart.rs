//! Starting the app when the user signs in to the computer.

use std::io;

use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};
use serde::{Deserialize, Serialize};

use crate::host::HostState;

/// Name of the login entry. Entries written by earlier versions have it too, so
/// changing it would leave those behind and start the app twice.
const ENTRY_NAME: &str = "rust-srec";

/// Tells the shell to stay in the tray.
const MINIMIZED: &str = "--minimized";

/// What signing in to the computer does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LoginStart {
    Nothing,
    Tray,
    Window,
}

fn entry(state: &HostState, minimized: bool) -> Result<AutoLaunch, String> {
    let app_path = state
        .app_path
        .as_deref()
        .ok_or_else(|| "Only the installed app can start with the computer".to_string())?;
    AutoLaunchBuilder::new()
        .set_app_name(ENTRY_NAME)
        .set_app_path(&app_path.to_string_lossy())
        .set_args(if minimized { &[MINIMIZED] } else { &[] })
        // An entry for all users could only be removed by an administrator.
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()
        .map_err(|error| format!("Failed to prepare the autostart entry: {error}"))
}

pub(crate) async fn login_start(state: &HostState) -> LoginStart {
    if !is_enabled(state).await {
        LoginStart::Nothing
    } else if state.desktop_settings().start_minimized {
        LoginStart::Tray
    } else {
        LoginStart::Window
    }
}

async fn is_enabled(state: &HostState) -> bool {
    let Ok(entry) = entry(state, false) else {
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

/// Make an existing entry start this app the way the settings say. The path
/// changes with the version of an AppImage and when the app is installed
/// somewhere else.
pub(crate) async fn refresh(state: &HostState) {
    let minimized = state.desktop_settings().start_minimized;
    if !is_enabled(state).await || is_current(state, minimized) {
        return;
    }
    if let Err(error) = write_entry(state, Some(minimized)).await {
        tracing::warn!(%error, "Failed to update the autostart entry");
    }
}

/// macOS may tell the user about a new login item when the file is written, so
/// one that is right stays as it is.
#[cfg(target_os = "macos")]
fn is_current(state: &HostState, minimized: bool) -> bool {
    let (Some(home), Some(app_path)) = (std::env::home_dir(), state.app_path.as_deref()) else {
        return false;
    };
    let file = home.join(format!("Library/LaunchAgents/{ENTRY_NAME}.plist"));
    std::fs::read_to_string(file).is_ok_and(|entry| {
        entry.contains(&format!("<string>{}</string>", app_path.display()))
            && entry.contains(MINIMIZED) == minimized
    })
}

#[cfg(not(target_os = "macos"))]
fn is_current(_state: &HostState, _minimized: bool) -> bool {
    false
}

/// Change what signing in does, and return what it does afterwards.
pub(crate) async fn set_login_start(
    state: &HostState,
    start: LoginStart,
) -> Result<LoginStart, String> {
    let _write_guard = state.settings_write_lock.lock().await;
    let minimized = match start {
        LoginStart::Nothing => None,
        LoginStart::Tray => Some(true),
        LoginStart::Window => Some(false),
    };
    write_entry(state, minimized).await?;
    let mut settings = state.desktop_settings();
    if let Some(minimized) = minimized
        && settings.start_minimized != minimized
    {
        settings.start_minimized = minimized;
        state.commit_desktop_settings(&settings).await?;
    }
    Ok(login_start(state).await)
}

/// Write the entry, starting the app minimized or not, or remove it.
async fn write_entry(state: &HostState, minimized: Option<bool>) -> Result<(), String> {
    let entry = entry(state, minimized.unwrap_or_default())?;
    tokio::task::spawn_blocking(move || {
        if minimized.is_some() {
            return entry
                .enable()
                .map_err(|error| format!("Failed to enable autostart: {error}"));
        }
        match entry.disable() {
            Ok(()) => Ok(()),
            Err(auto_launch::Error::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("Failed to disable autostart: {error}")),
        }
    })
    .await
    .map_err(|error| format!("Failed to update autostart setting: {error}"))?
}
