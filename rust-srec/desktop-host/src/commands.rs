//! The requests the shell can make.

use std::sync::Arc;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::autostart::LoginStart;
use crate::desktop_notifications::DesktopNotificationConfig;
use crate::desktop_settings::{self, DesktopSettings};
use crate::host::{ExitAction, HostState};
use crate::protocol::Request;
use crate::storage::{self, DiskOf};
use crate::{autostart, deep_link, desktop_media, desktop_notifications, tool_check, updates};

/// Answer requests until the shell closes its end, then stop the process.
///
/// Each request runs on its own task: checking for updates or for a remote
/// server can take seconds and must not hold up the others.
pub(crate) async fn serve_requests(state: Arc<HostState>, mut requests: mpsc::Receiver<Request>) {
    while let Some(Request { id, method, params }) = requests.recv().await {
        let state = state.clone();
        tokio::spawn(async move {
            let call = tokio::spawn({
                let state = state.clone();
                async move { call(&state, &method, params).await }
            });
            // The shell waits for an answer, so a panic becomes one as well.
            let result = call
                .await
                .unwrap_or_else(|error| Err(format!("Internal error: {error}")));
            state.outbox.reply(id, &result).await;
        });
    }
    state.request_exit(0, "the desktop shell is gone");
}

fn params<T: DeserializeOwned>(params: Value) -> Result<T, String> {
    serde_json::from_value(params).map_err(|error| format!("Invalid parameters: {error}"))
}

fn ok(value: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| format!("Failed to encode the result: {error}"))
}

#[derive(Deserialize)]
struct SettingsParams {
    settings: DesktopSettings,
}

#[derive(Deserialize)]
struct LocaleParams {
    locale: String,
    persist: Option<bool>,
}

#[derive(Deserialize)]
struct LoginStartParams {
    start: LoginStart,
}

#[derive(Deserialize)]
struct CloseChoiceParams {
    keep: bool,
}

#[derive(Deserialize)]
struct DiskUsageParams {
    of: DiskOf,
}

#[derive(Deserialize)]
struct NotificationConfigParams {
    config: DesktopNotificationConfig,
}

#[derive(Deserialize)]
struct NotificationParams {
    title: String,
    body: String,
}

#[derive(Deserialize)]
struct VersionParams {
    version: Option<String>,
}

#[derive(Deserialize)]
struct UrlParams {
    url: String,
}

#[derive(Deserialize)]
struct UrlsParams {
    urls: Vec<String>,
}

#[derive(Deserialize)]
struct PasswordParams {
    password: String,
}

#[derive(Deserialize)]
struct TokenParams {
    token: String,
}

#[derive(Deserialize)]
struct PathParams {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordingParams {
    output_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DirectDownloadParams {
    download_id: String,
    file_index: usize,
}

#[derive(Deserialize)]
struct ExitPromptParams {
    action: ExitAction,
}

/// Methods named `open_*` return the checked path for the shell to open.
async fn call(state: &HostState, method: &str, arguments: Value) -> Result<Value, String> {
    match method {
        "get_desktop_settings" => ok(desktop_settings::get_desktop_settings(state).await),
        "update_desktop_settings" => {
            let SettingsParams { settings } = params(arguments)?;
            ok(desktop_settings::update_desktop_settings(state, settings).await?)
        }
        "set_desktop_locale" => {
            let LocaleParams { locale, persist } = params(arguments)?;
            ok(
                desktop_settings::set_desktop_locale(state, &locale, persist.unwrap_or(true))
                    .await?,
            )
        }
        "set_login_start" => {
            let LoginStartParams { start } = params(arguments)?;
            ok(autostart::set_login_start(state, start).await?)
        }
        "set_close_choice" => {
            let CloseChoiceParams { keep } = params(arguments)?;
            ok(desktop_settings::set_close_choice(state, keep).await?)
        }
        "finish_setup" => ok(desktop_settings::finish_setup(state).await?),
        "set_recordings_folder" => {
            let PathParams { path } = params(arguments)?;
            ok(storage::set_recordings_folder(state, &path).await?)
        }
        "disk_usage" => {
            let DiskUsageParams { of } = params(arguments)?;
            ok(storage::disk_usage(state, of).await?)
        }
        "switch_to_local_backend" => ok(desktop_settings::switch_to_local_backend(state).await?),
        "test_remote_backend_connection" => {
            let UrlParams { url } = params(arguments)?;
            ok(desktop_settings::test_remote_backend_connection(&url).await?)
        }
        "desktop_auto_login" => ok(desktop_settings::desktop_auto_login(state).await?),
        "set_desktop_password" => {
            let PasswordParams { password } = params(arguments)?;
            ok(desktop_settings::set_desktop_password(state, &password).await?)
        }
        "check_desktop_tools" => ok(tool_check::check_desktop_tools(state).await),

        "check_for_updates" => ok(updates::fetch_update_info(state).await?),
        "check_for_updates_from_tray" => ok(updates::check_from_tray(state).await),
        "skip_update_version" => {
            let VersionParams { version } = params(arguments)?;
            ok(updates::skip_update_version(state, version).await?)
        }

        "set_desktop_notifications" => {
            let NotificationConfigParams { config } = params(arguments)?;
            ok(desktop_notifications::set_desktop_notifications(state, config).await?)
        }
        "test_desktop_notifications" => ok(desktop_notifications::test_notification(state)),
        "show_system_notification" => {
            let NotificationParams { title, body } = params(arguments)?;
            ok(desktop_notifications::show_system_notification(state, title, body).await?)
        }

        "open_directory_in_explorer" => {
            let PathParams { path } = params(arguments)?;
            ok(desktop_media::open_directory_in_explorer(state, path).await?)
        }
        "open_recordings_folder" => ok(desktop_settings::open_recordings_folder(state).await?),
        "open_recording_in_player" => {
            let RecordingParams { output_id } = params(arguments)?;
            ok(desktop_media::open_recording_in_player(state, &output_id).await?)
        }
        "open_direct_download_in_player" => {
            let DirectDownloadParams {
                download_id,
                file_index,
            } = params(arguments)?;
            ok(
                desktop_media::open_direct_download_in_player(state, &download_id, file_index)
                    .await?,
            )
        }

        "open_deep_links" => {
            let UrlsParams { urls } = params(arguments)?;
            deep_link::handle_deep_link_urls(state, &urls);
            Ok(Value::Null)
        }
        "peek_pending_license_deep_link" => ok(state.peek_pending_license_token()),
        "clear_pending_license_deep_link" => {
            let TokenParams { token } = params(arguments)?;
            ok(state.clear_pending_license_token(&token))
        }

        "exit_prompt" => {
            let ExitPromptParams { action } = params(arguments)?;
            ok(state.exit_prompt(action))
        }
        "shutdown" => {
            state.request_exit(0, "asked by the desktop shell");
            Ok(Value::Null)
        }
        _ => Err(format!("Unknown method '{method}'")),
    }
}
