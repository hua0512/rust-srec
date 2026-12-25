use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::autostart::{self, LoginStart};
use crate::desktop_media::{require_local, validate_existing_directory};
use crate::host::{HostState, lock};
use crate::i18n::DesktopLocale;
use crate::json_file::write_json_atomically;
use crate::protocol::Event;
use crate::storage::{self, database_path};
use crate::updates::UpdateCheck;

/// How long auto-login waits for the backend to finish starting. A database
/// update after an upgrade is part of that and can take a while.
const AUTO_LOGIN_BOOT_WAIT: Duration = Duration::from_secs(600);
const REMOTE_HEALTH_CHECK_TIMEOUT: Duration = Duration::from_secs(8);
/// Answers without a sign-in, which the user has not done yet when they test an
/// address.
const REMOTE_HEALTH_PATH: &str = "/api/health/live";
const MAX_HEALTH_BODY_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BackendMode {
    #[default]
    Local,
    Remote,
}

/// Settings of the desktop app, stored as `desktop_settings.json`.
///
/// `require_login` defaults to off: the app signs its page in without a
/// password. That is safe on a fresh install whose `admin` still has the
/// seeded default password because the built-in backend always runs in local
/// desktop mode (`ServiceContainerConfig::local_desktop_mode`, set in its
/// configuration): a password login for an account that must still change its
/// password never succeeds there, so the seeded password never signs in.
///
/// The stored `require_login` is what the user asked for. In local mode
/// password sign-in is required only while it is on *and* the auto-login
/// account has a password of its own ([`password_sign_in_required`]); until a
/// password is set (`set_desktop_password`) the app keeps signing in
/// automatically, whatever the file or a restored backup says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct DesktopSettings {
    /// Whether sign-in to the computer starts the app without its window.
    pub start_minimized: bool,
    pub close_to_tray: bool,
    /// Whether the user has chosen what the close button does. Until then
    /// closing to the tray asks.
    pub close_choice_made: bool,
    pub minimize_to_tray: bool,
    /// Whether the shell ends the page of a window that stays in the tray, to
    /// free its memory.
    pub hibernate_in_tray: bool,
    pub prevent_sleep_while_recording: bool,
    pub confirm_exit_while_recording: bool,
    pub require_login: bool,
    pub check_updates_on_startup: bool,
    pub skipped_update_version: Option<String>,
    pub backend_mode: BackendMode,
    pub remote_url: Option<String>,
    pub locale: Option<String>,
    /// Whether the first-run page is done with. Settings written before it
    /// existed belong to someone who already uses the app.
    #[serde(default = "setup_done_without_a_record")]
    pub setup_done: bool,
    /// The version whose backend started last.
    pub last_version: Option<String>,
}

fn setup_done_without_a_record() -> bool {
    true
}

impl DesktopSettings {
    /// The persisted locale when it matches a supported desktop catalog.
    pub(crate) fn saved_locale(&self) -> Option<DesktopLocale> {
        self.locale.as_deref().and_then(DesktopLocale::parse)
    }

    /// Address of the remote server to use, or `None` for the built-in
    /// backend. A remote mode without a usable address falls back to that.
    pub(crate) fn remote_backend(&self) -> Option<String> {
        if self.backend_mode != BackendMode::Remote {
            return None;
        }
        normalize_remote_backend_url(self.remote_url.as_deref().unwrap_or_default()).ok()
    }
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self {
            start_minimized: false,
            close_to_tray: true,
            close_choice_made: false,
            minimize_to_tray: true,
            hibernate_in_tray: true,
            prevent_sleep_while_recording: true,
            confirm_exit_while_recording: true,
            require_login: false,
            check_updates_on_startup: true,
            skipped_update_version: None,
            backend_mode: BackendMode::Local,
            remote_url: None,
            locale: None,
            setup_done: false,
            last_version: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopSettingsSnapshot {
    /// The stored settings, except that `require_login` is the effective
    /// value ([`password_sign_in_required`]): off while the local auto-login
    /// account has no password of its own, so the toggle shows what happens
    /// and the next save writes that value back.
    #[serde(flatten)]
    pub settings: DesktopSettings,
    pub login_start: LoginStart,
    pub data_dir: String,
    pub log_dir: String,
    pub output_dir: Option<String>,
    pub active_backend_mode: BackendMode,
    pub app_version: String,
    /// The auto-login account still has its initial password, so a password
    /// has to be set before `require_login` can be turned on.
    pub password_setup_required: bool,
    /// The account auto-login signs in as. `None` in remote mode, before the
    /// local backend is running, or when it has no active admin.
    pub local_username: Option<String>,
    /// The last successful update check since the start.
    pub update_check: Option<UpdateCheck>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteConnectionCheck {
    pub normalized_url: String,
    pub healthy: bool,
    pub status_code: u16,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopAutoLoginSession {
    pub username: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
    pub refresh_expires_in: u64,
    pub roles: Vec<String>,
    pub must_change_password: bool,
}

/// Validate and normalize a remote Rust-Srec backend URL.
///
/// Requires `http://` or `https://` with a non-empty host, strips any trailing
/// slash, and removes a trailing `/api` segment so frontend API requests do not
/// end up targeting `/api/api`.
pub(crate) fn normalize_remote_backend_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Remote server URL cannot be empty".to_string());
    }

    let mut parsed =
        url::Url::parse(trimmed).map_err(|error| format!("Invalid remote server URL: {error}"))?;

    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("Remote server URL must use http:// or https://".to_string());
    }

    if parsed.host_str().is_none_or(str::is_empty) {
        return Err("Remote server URL must include a host".to_string());
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Remote server URL must not include embedded credentials".to_string());
    }

    parsed.set_query(None);
    parsed.set_fragment(None);

    let trimmed_path = parsed.path().trim_end_matches('/');
    let normalized_path = trimmed_path
        .strip_suffix("/api")
        .unwrap_or(trimmed_path)
        .to_string();
    parsed.set_path(&normalized_path);

    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

fn desktop_settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("desktop_settings.json")
}

fn load_or_create_desktop_settings(data_dir: &Path) -> io::Result<DesktopSettings> {
    let path = desktop_settings_path(data_dir);
    match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str::<DesktopSettings>(&raw)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let settings = DesktopSettings {
                setup_done: database_path(data_dir).exists(),
                ..DesktopSettings::default()
            };
            persist_desktop_settings(data_dir, &settings)?;
            Ok(settings)
        }
        Err(e) => Err(e),
    }
}

/// The stored settings, or the defaults when the file cannot be read or
/// parsed. That fallback keeps `require_login` on: the file may be the only
/// record that the user asked for password sign-in, and with
/// [`password_sign_in_required`] it costs a user who never set a password
/// nothing.
pub(crate) fn load_desktop_settings_or_fallback(data_dir: &Path) -> DesktopSettings {
    match load_or_create_desktop_settings(data_dir) {
        Ok(settings) => settings,
        Err(error) => {
            tracing::warn!(
                %error,
                "Failed to load desktop settings, using defaults with password sign-in required"
            );
            DesktopSettings {
                require_login: true,
                setup_done: true,
                ..DesktopSettings::default()
            }
        }
    }
}

/// Whether the local backend requires password sign-in: the user asked for
/// it (`require_login`) and the auto-login account has a password of its own.
/// An account that cannot be looked up (`None`) leaves the stored value as it
/// stands, so a lookup failure never drops the requirement.
pub(crate) fn password_sign_in_required(
    require_login: bool,
    account: Option<&rust_srec::backend::LocalDesktopAccount>,
) -> bool {
    require_login && !account.is_some_and(|account| account.password_setup_required)
}

/// The auto-login account of the running local backend, or `None` without a
/// backend, without an active admin, or when the lookup fails (logged).
async fn local_desktop_account(
    container: Option<&rust_srec::backend::ServiceContainer>,
) -> Option<rust_srec::backend::LocalDesktopAccount> {
    match container?.local_desktop_account().await {
        Ok(account) => account,
        Err(error) => {
            tracing::warn!(%error, "Failed to look up the local desktop account");
            None
        }
    }
}

fn persist_desktop_settings(data_dir: &Path, settings: &DesktopSettings) -> io::Result<()> {
    write_json_atomically(&desktop_settings_path(data_dir), settings)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedLocalDesktopSession {
    session_id: String,
    user_id: String,
}

fn local_desktop_sessions_path(data_dir: &Path) -> PathBuf {
    data_dir.join("local_desktop_sessions.json")
}

/// The `(session_id, user_id)` pairs stored by [`persist_local_desktop_sessions`].
///
/// A missing file is an empty list. A file that cannot be read is an error,
/// because the caller may be about to revoke these sessions and must not take
/// "unreadable" for "none". A file that does not parse holds nothing that can
/// be recovered, so it is logged and read as empty.
fn load_local_desktop_sessions(data_dir: &Path) -> io::Result<Vec<(String, String)>> {
    let raw = match std::fs::read_to_string(local_desktop_sessions_path(data_dir)) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    match serde_json::from_str::<Vec<PersistedLocalDesktopSession>>(&raw) {
        Ok(entries) => Ok(entries
            .into_iter()
            .filter(|entry| !entry.session_id.trim().is_empty() && !entry.user_id.trim().is_empty())
            .map(|entry| (entry.session_id, entry.user_id))
            .collect()),
        Err(error) => {
            tracing::warn!(%error, "Stored local desktop sessions are not valid JSON");
            Ok(Vec::new())
        }
    }
}

fn persist_local_desktop_sessions(
    data_dir: &Path,
    sessions: &[(String, String)],
) -> io::Result<()> {
    let path = local_desktop_sessions_path(data_dir);
    if sessions.is_empty() {
        match std::fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
    }

    let entries: Vec<PersistedLocalDesktopSession> = sessions
        .iter()
        .map(|(session_id, user_id)| PersistedLocalDesktopSession {
            session_id: session_id.clone(),
            user_id: user_id.clone(),
        })
        .collect();
    write_json_atomically(&path, &entries)
}

pub(crate) async fn resolve_configured_output_folder(state: &HostState) -> Option<String> {
    let container = state.backend()?;
    match container.config_service().get_global_config().await {
        Ok(config) => {
            let trimmed = config.output_folder.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Err(error) => {
            tracing::warn!(%error, "Failed to load global config for desktop output folder");
            None
        }
    }
}

/// The recordings folder for the shell to open.
pub(crate) async fn open_recordings_folder(state: &HostState) -> Result<PathBuf, String> {
    require_local(state)?;
    let folder = storage::recordings_folder(state).await;
    tokio::task::spawn_blocking(move || validate_existing_directory(&folder.to_string_lossy()))
        .await
        .map_err(|e| format!("Failed to validate recordings folder: {e}"))?
}

pub(crate) async fn get_desktop_settings(state: &HostState) -> DesktopSettingsSnapshot {
    let settings = state.desktop_settings();
    let login_start = autostart::login_start(state).await;
    let output_dir = resolve_configured_output_folder(state).await;
    let local_account = local_desktop_account(state.backend().as_deref()).await;
    let password_setup_required = local_account
        .as_ref()
        .is_some_and(|account| account.password_setup_required);
    let settings = DesktopSettings {
        require_login: password_sign_in_required(settings.require_login, local_account.as_ref()),
        ..settings
    };

    DesktopSettingsSnapshot {
        settings,
        login_start,
        data_dir: state.data_dir.to_string_lossy().into_owned(),
        log_dir: state.log_dir.to_string_lossy().into_owned(),
        output_dir,
        active_backend_mode: state.active_backend_mode,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        password_setup_required,
        local_username: local_account.map(|account| account.username),
        update_check: state.last_update_check(),
    }
}

pub(crate) async fn update_desktop_settings(
    state: &HostState,
    mut settings: DesktopSettings,
) -> Result<DesktopSettings, String> {
    let raw_remote_url = settings
        .remote_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    settings.remote_url = match (settings.backend_mode, raw_remote_url) {
        (BackendMode::Remote, Some(url)) => Some(normalize_remote_backend_url(url)?),
        (BackendMode::Remote, None) => {
            return Err("Remote server URL is required when remote mode is enabled".to_string());
        }
        // In local mode the address is only kept for switching back later, so
        // one that does not parse is dropped instead of failing the save.
        (BackendMode::Local, url) => url.and_then(|url| normalize_remote_backend_url(url).ok()),
    };

    let _write_guard = state.settings_write_lock.lock().await;

    // These fields have commands of their own. The desktop settings page sends
    // the rest of the struct back, so a write queued concurrently would
    // otherwise undo them.
    let current = state.desktop_settings();
    settings.skipped_update_version = current.skipped_update_version;
    settings.locale = current.locale;
    settings.start_minimized = current.start_minimized;
    settings.setup_done = current.setup_done || settings.backend_mode == BackendMode::Remote;
    settings.last_version = current.last_version;
    settings.close_choice_made =
        current.close_choice_made || settings.close_to_tray != current.close_to_tray;

    // Without a password of its own the account could only be signed in to
    // with the seeded default, so turning sign-in on asks for a password
    // first (`set_desktop_password`). Storing `true` regardless would be safe
    // ([`password_sign_in_required`] ignores it until a password exists);
    // refusing tells the user why nothing changed. In remote mode there is no
    // local account, and the value is stored as given.
    let account = local_desktop_account(state.backend().as_deref()).await;
    if settings.require_login
        && account
            .as_ref()
            .is_some_and(|account| account.password_setup_required)
    {
        return Err(
            "Set a password before turning on password sign-in: this account has no password of its own yet"
                .to_string(),
        );
    }
    if password_sign_in_required(settings.require_login, account.as_ref()) {
        revoke_local_desktop_sessions(state).await?;
    }
    state.commit_desktop_settings(&settings).await
}

/// Revoke every session issued by auto-login and forget the stored list.
///
/// The caller holds `settings_write_lock`, which `desktop_auto_login` also
/// takes, and calls this before it stores `require_login`: no session can be
/// issued in between, and a failure leaves the setting as it was. Without a
/// running local backend (remote mode) nothing can be revoked now, so the
/// stored list is left for [`reconcile_local_desktop_sessions`] at the next
/// local start.
async fn revoke_local_desktop_sessions(state: &HostState) -> Result<(), String> {
    let Some(container) = state.backend() else {
        return Ok(());
    };

    let data_dir = state.data_dir.clone();
    let persisted = tokio::task::spawn_blocking(move || load_local_desktop_sessions(&data_dir))
        .await
        .map_err(|e| format!("Failed to read stored desktop sessions: {e}"))?
        .map_err(|e| format!("Failed to read stored desktop sessions: {e}"))?;

    container
        .revoke_local_desktop_sessions(&persisted)
        .await
        .map_err(|e| format!("Failed to sign out existing desktop sessions: {e}"))?;

    let data_dir = state.data_dir.clone();
    tokio::task::spawn_blocking(move || persist_local_desktop_sessions(&data_dir, &[]))
        .await
        .map_err(|e| format!("Failed to clear stored desktop sessions: {e}"))?
        .map_err(|e| format!("Failed to clear stored desktop sessions: {e}"))
}

/// Bring the stored auto-login sessions in line with
/// [`password_sign_in_required`] once the local backend is up: revoke them
/// while password sign-in is required (it may have been switched on while this
/// backend was not running), otherwise track them again so they keep working
/// across the restart.
pub(crate) async fn reconcile_local_desktop_sessions(
    state: &HostState,
    container: &rust_srec::backend::ServiceContainer,
) {
    let _write_guard = state.settings_write_lock.lock().await;

    let account = local_desktop_account(Some(container)).await;
    if password_sign_in_required(state.desktop_settings().require_login, account.as_ref()) {
        if let Err(error) = revoke_local_desktop_sessions(state).await {
            tracing::warn!(%error, "Retrying at the next start");
        }
        return;
    }

    let data_dir = state.data_dir.clone();
    match tokio::task::spawn_blocking(move || load_local_desktop_sessions(&data_dir)).await {
        Ok(Ok(persisted)) => container.restore_local_desktop_sessions(persisted),
        Ok(Err(error)) => tracing::warn!(%error, "Failed to read stored desktop sessions"),
        Err(error) => tracing::warn!(%error, "Failed to read stored desktop sessions"),
    }
}

/// The server address a redirected health check points at, when the redirect
/// still leads to a health endpoint (an `http` to `https` upgrade, a moved
/// subpath). `None` for any other target, such as a sign-in page.
fn redirected_backend_url(health_url: &str, location: &str) -> Option<String> {
    let mut target = url::Url::parse(health_url).ok()?.join(location).ok()?;
    let base_path = target
        .path()
        .trim_end_matches('/')
        .strip_suffix(REMOTE_HEALTH_PATH)?
        .to_string();
    target.set_path(&base_path);
    normalize_remote_backend_url(target.as_str()).ok()
}

/// Other programs answer unknown paths with a page of their own and HTTP 200.
fn is_liveness_reply(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .is_ok_and(|reply| reply.get("status").is_some_and(|status| status == "alive"))
}

pub(crate) async fn test_remote_backend_connection(
    url: &str,
) -> Result<RemoteConnectionCheck, String> {
    let normalized_url = normalize_remote_backend_url(url)?;

    let client = reqwest::Client::builder()
        .timeout(REMOTE_HEALTH_CHECK_TIMEOUT)
        // The frontend talks to exactly the address that gets saved, so a
        // redirect is reported instead of followed.
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("rust-srec-desktop/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| format!("Failed to initialize HTTP client: {error}"))?;

    let health_url = format!("{normalized_url}{REMOTE_HEALTH_PATH}");
    let mut response = client
        .get(&health_url)
        .send()
        .await
        .map_err(|error| format!("Failed to reach {health_url}: {error}"))?;

    let status = response.status();
    let detail = if status.is_redirection() {
        let suggestion = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|location| location.to_str().ok())
            .and_then(|location| redirected_backend_url(&health_url, location));
        Some(match suggestion {
            Some(address) => format!(
                "Server returned HTTP {} and redirects to {address}; enter that address instead",
                status.as_u16()
            ),
            None => format!(
                "Server returned HTTP {} and redirects elsewhere; check the address",
                status.as_u16()
            ),
        })
    } else {
        let mut body = Vec::with_capacity(1024);
        while body.len() < MAX_HEALTH_BODY_BYTES {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    let remaining = MAX_HEALTH_BODY_BYTES - body.len();
                    body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
                }
                Ok(None) | Err(_) => break,
            }
        }
        if !status.is_success() {
            Some(match String::from_utf8_lossy(&body).trim() {
                "" => format!("Server returned HTTP {}", status.as_u16()),
                body => format!(
                    "Server returned HTTP {}: {}",
                    status.as_u16(),
                    body.chars().take(200).collect::<String>()
                ),
            })
        } else if !is_liveness_reply(&body) {
            Some("Something other than rust-srec answers at this address".to_string())
        } else {
            None
        }
    };
    let healthy = detail.is_none();

    Ok(RemoteConnectionCheck {
        normalized_url,
        healthy,
        status_code: status.as_u16(),
        detail,
    })
}

/// Sign the page in without a password, unless one is required. Called while
/// the backend starts, this waits for it.
pub(crate) async fn desktop_auto_login(
    state: &HostState,
) -> Result<Option<DesktopAutoLoginSession>, String> {
    if state.active_backend_mode != BackendMode::Local {
        return Ok(None);
    }
    // Before taking the lock: the boot takes it as well.
    state.boot_returned_within(AUTO_LOGIN_BOOT_WAIT).await;
    let _write_guard = state.settings_write_lock.lock().await;

    let container = state.backend();
    let account = local_desktop_account(container.as_deref()).await;
    if password_sign_in_required(state.desktop_settings().require_login, account.as_ref()) {
        return Ok(None);
    }
    let Some(container) = container else {
        return Err("Local backend is not ready yet".to_string());
    };

    let (username, auth) = container
        .issue_local_desktop_session()
        .await
        .map_err(|error| format!("Failed to issue local desktop session: {error}"))?;

    // A session missing from the stored list would be forgotten at the next
    // restart and then survive `require_login` being switched on. So when the
    // list cannot be written, the session is revoked again instead of used.
    let sessions = container.list_local_desktop_sessions();
    let data_dir = state.data_dir.clone();
    let stored =
        tokio::task::spawn_blocking(move || persist_local_desktop_sessions(&data_dir, &sessions))
            .await
            .map_err(|e| e.to_string())
            .and_then(|written| written.map_err(|e| e.to_string()));
    if let Err(error) = stored {
        if let Err(revoke_error) = container.revoke_local_desktop_sessions(&[]).await {
            tracing::warn!(
                error = %revoke_error,
                "Failed to revoke a local desktop session that could not be stored"
            );
        }
        return Err(format!(
            "Failed to store the local desktop session: {error}"
        ));
    }

    Ok(Some(DesktopAutoLoginSession {
        username,
        access_token: auth.access_token,
        refresh_token: auth.refresh_token,
        expires_in: auth.expires_in,
        refresh_expires_in: auth.refresh_expires_in,
        roles: auth.roles,
        must_change_password: auth.must_change_password,
    }))
}

/// Give the auto-login account its first password, replacing the initial one.
/// Refused in remote mode and once the account has a password of its own;
/// changing that needs the current password.
pub(crate) async fn set_desktop_password(state: &HostState, password: &str) -> Result<(), String> {
    if state.active_backend_mode != BackendMode::Local {
        return Err("Not available when connected to a remote server".to_string());
    }
    let _write_guard = state.settings_write_lock.lock().await;
    let Some(container) = state.backend() else {
        return Err("Local backend is not ready yet".to_string());
    };
    container
        .set_local_desktop_password(password)
        .await
        .map_err(|error| format!("Failed to set the password: {error}"))
}

/// Store what the user chose for the close button when it asked.
pub(crate) async fn set_close_choice(
    state: &HostState,
    keep_running: bool,
) -> Result<DesktopSettings, String> {
    let _write_guard = state.settings_write_lock.lock().await;
    let mut settings = state.desktop_settings();
    settings.close_to_tray = keep_running;
    settings.close_choice_made = true;
    state.commit_desktop_settings(&settings).await
}

/// Do not show the first-run page again.
pub(crate) async fn finish_setup(state: &HostState) -> Result<DesktopSettings, String> {
    if state.active_backend_mode == BackendMode::Local {
        storage::create_recordings_folder(state).await?;
    }
    let _write_guard = state.settings_write_lock.lock().await;
    let mut settings = state.desktop_settings();
    settings.setup_done = true;
    state.commit_desktop_settings(&settings).await
}

/// Remember that this version has started, so the next one can name it while it
/// updates the database.
pub(crate) async fn record_version(state: &HostState) {
    let _write_guard = state.settings_write_lock.lock().await;
    let mut settings = state.desktop_settings();
    if settings.last_version.as_deref() == Some(env!("CARGO_PKG_VERSION")) {
        return;
    }
    settings.last_version = Some(env!("CARGO_PKG_VERSION").to_string());
    // Neither the shell nor the page uses it before the next start.
    if let Err(error) = state.store_desktop_settings(&settings).await {
        tracing::warn!(error, "Failed to store the version that started");
    }
}

/// Store local mode for the next start, which the shell then triggers.
pub(crate) async fn switch_to_local_backend(state: &HostState) -> Result<DesktopSettings, String> {
    let _write_guard = state.settings_write_lock.lock().await;
    let mut settings = state.desktop_settings();
    settings.backend_mode = BackendMode::Local;
    state.commit_desktop_settings(&settings).await
}

/// Change the language of the tray, dialogs and notifications, and store it in
/// `desktop_settings.json` when `persist` is set.
pub(crate) async fn set_desktop_locale(
    state: &HostState,
    locale: &str,
    persist: bool,
) -> Result<&'static str, String> {
    let canonical = DesktopLocale::parse(locale)
        .ok_or_else(|| format!("Unsupported desktop locale: {locale}"))?;

    let _write_guard = state.settings_write_lock.lock().await;

    let mut settings = state.desktop_settings();
    // A non-persistent startup sync (from `navigator.language` when the user
    // has not explicitly chosen a language) must not override a locale already
    // persisted in `desktop_settings.json`.
    if !persist && let Some(saved) = settings.saved_locale() {
        return Ok(saved.as_str());
    }

    state.set_active_locale(canonical);
    state.update_tray(|tray| tray.set_locale(canonical));

    if persist && settings.saved_locale() != Some(canonical) {
        settings.locale = Some(canonical.as_str().to_string());
        state.commit_desktop_settings(&settings).await?;
    }

    Ok(canonical.as_str())
}

impl HostState {
    pub(crate) fn desktop_settings(&self) -> DesktopSettings {
        lock(&self.desktop_settings).clone()
    }

    /// Store `settings` on disk and in memory, then tell the recording watcher
    /// and the shell. The caller holds `settings_write_lock`.
    ///
    /// Returns the settings as the page sees them, which is also what the
    /// settings-updated event carries: `require_login` is the effective value
    /// ([`password_sign_in_required`]), so a stored `true` that does not apply
    /// yet does not show the toggle as on.
    pub(crate) async fn commit_desktop_settings(
        &self,
        settings: &DesktopSettings,
    ) -> Result<DesktopSettings, String> {
        self.store_desktop_settings(settings).await?;
        self.settings_notify.notify_one();

        let account = local_desktop_account(self.backend().as_deref()).await;
        let reported = DesktopSettings {
            require_login: password_sign_in_required(settings.require_login, account.as_ref()),
            ..settings.clone()
        };
        self.emit(&Event::SettingsUpdated(reported.clone()));
        Ok(reported)
    }

    async fn store_desktop_settings(&self, settings: &DesktopSettings) -> Result<(), String> {
        let data_dir = self.data_dir.clone();
        let to_persist = settings.clone();
        tokio::task::spawn_blocking(move || persist_desktop_settings(&data_dir, &to_persist))
            .await
            .map_err(|e| format!("Failed to persist desktop settings: {e}"))?
            .map_err(|e| format!("Failed to persist desktop settings: {e}"))?;
        *lock(&self.desktop_settings) = settings.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_validates_remote_backend_urls() {
        assert_eq!(
            normalize_remote_backend_url("  https://srec.example.com/  ").unwrap(),
            "https://srec.example.com"
        );
        assert_eq!(
            normalize_remote_backend_url("https://srec.example.com/api/").unwrap(),
            "https://srec.example.com"
        );
        assert_eq!(
            normalize_remote_backend_url("http://192.168.1.20:12555/sub/api").unwrap(),
            "http://192.168.1.20:12555/sub"
        );
        assert_eq!(
            normalize_remote_backend_url("https://srec.example.com/apiary/").unwrap(),
            "https://srec.example.com/apiary"
        );

        assert!(normalize_remote_backend_url("   ").is_err());
        assert!(normalize_remote_backend_url("javascript:alert(1)").is_err());
        assert!(normalize_remote_backend_url("file:///etc/passwd").is_err());
        assert!(normalize_remote_backend_url("http://").is_err());
        assert!(normalize_remote_backend_url("https://user:secret@srec.example.com").is_err());
        assert!(normalize_remote_backend_url("https://user@srec.example.com").is_err());
    }

    #[test]
    fn redirected_health_check_suggests_the_server_address_not_the_health_url() {
        let health_url = "http://srec.example.com/sub/api/health/live";
        assert_eq!(
            redirected_backend_url(health_url, "https://srec.example.com/sub/api/health/live"),
            Some("https://srec.example.com/sub".to_string())
        );
        assert_eq!(
            redirected_backend_url(health_url, "/moved/api/health/live/"),
            Some("http://srec.example.com/moved".to_string())
        );
        assert_eq!(redirected_backend_url(health_url, "/login"), None);
    }

    #[test]
    fn only_rust_srec_counts_as_a_server() {
        assert!(is_liveness_reply(br#"{"status":"alive","uptime_secs":12}"#));
        assert!(!is_liveness_reply(b"<!doctype html><title>Router</title>"));
        assert!(!is_liveness_reply(br#"{"status":"ok"}"#));
    }

    #[test]
    fn unreadable_settings_file_keeps_password_sign_in_required() {
        let data_dir = tempfile::tempdir().expect("create temp dir");
        std::fs::write(desktop_settings_path(data_dir.path()), "{ not json").expect("corrupt file");

        assert!(load_desktop_settings_or_fallback(data_dir.path()).require_login);
    }

    #[test]
    fn settings_file_of_an_older_version_keeps_its_values_and_gets_new_defaults() {
        let data_dir = tempfile::tempdir().expect("create temp dir");
        let legacy_json = r#"{
            "startMinimized": true,
            "closeToTray": true,
            "minimizeToTray": false,
            "preventSleepWhileRecording": true,
            "confirmExitWhileRecording": true,
            "requireLogin": false,
            "checkUpdatesOnStartup": true,
            "skippedUpdateVersion": null,
            "backendMode": "local",
            "remoteUrl": null
        }"#;
        std::fs::write(desktop_settings_path(data_dir.path()), legacy_json)
            .expect("write legacy settings");

        let loaded = load_desktop_settings_or_fallback(data_dir.path());
        assert!(loaded.start_minimized);
        assert!(!loaded.require_login);
        assert_eq!(loaded.locale, None);
        assert!(loaded.setup_done);
        assert!(loaded.hibernate_in_tray);
    }

    #[test]
    fn only_a_folder_without_a_database_needs_the_first_run_page() {
        let data_dir = tempfile::tempdir().expect("create temp dir");
        assert!(!load_desktop_settings_or_fallback(data_dir.path()).setup_done);
        // Closed before the page was done with.
        std::fs::write(database_path(data_dir.path()), "").expect("create database");
        assert!(!load_desktop_settings_or_fallback(data_dir.path()).setup_done);

        std::fs::remove_file(desktop_settings_path(data_dir.path())).expect("lose the settings");
        assert!(load_desktop_settings_or_fallback(data_dir.path()).setup_done);
    }

    #[test]
    fn password_sign_in_is_required_only_once_a_password_exists() {
        let account = |password_setup_required| rust_srec::backend::LocalDesktopAccount {
            username: "admin".to_owned(),
            password_setup_required,
        };
        let seeded = account(true);
        let set = account(false);
        for (require_login, account, required) in [
            (true, Some(&seeded), false),
            (true, Some(&set), true),
            // A failed lookup keeps the stored value.
            (true, None, true),
            (false, Some(&set), false),
            (false, None, false),
        ] {
            assert_eq!(
                password_sign_in_required(require_login, account),
                required,
                "require_login={require_login}, account={account:?}"
            );
        }
    }
}
