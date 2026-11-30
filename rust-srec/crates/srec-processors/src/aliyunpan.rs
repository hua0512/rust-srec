//! Shared helpers for invoking the `tickstep/aliyunpan` CLI.
//!
//! Used by both `processors::aliyunpan` (uploads) and `api::routes::aliyunpan`
//! (status, interactive OAuth login, drive switching, and logout).
//!
//! Unlike BaiduPCS-Go, `aliyunpan`'s `main()` runs `checkLoginExpiredAndRelogin()`
//! before dispatching *any* subcommand, which calls Aliyun/tickstep APIs and
//! rewrites `aliyunpan_config.json` in place whenever an account is logged in.
//! Uploads also maintain an unlocked `aliyunpan_uploading.json` resume database
//! and a background token-refresh goroutine. Consequently:
//!
//! - [`cli_lock`] is an exclusive mutex serializing every CLI invocation that
//!   touches the real config directory.
//! - [`probe_version`] runs `aliyunpan -v` against an isolated ephemeral
//!   `ALIYUNPAN_CONFIG_DIR`, keeping version checks offline, lock-free, and
//!   side-effect-free even while an upload is running.
//! - [`read_config_snapshot`] reads account and drive metadata directly from
//!   `aliyunpan_config.json` without spawning the CLI, allowing status checks to
//!   remain responsive during long uploads.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

pub use crate::tool_support::{CliOutput, parse_size};
use crate::tool_support::{
    PrivateDirectory, parse_labeled_quota, reject_json_proxy, resolve_executable,
    resolve_relative_to_binary, run_contained_capture, write_private_json_atomic,
};
use srec_core::domain::proxy::ProxyTarget;
use srec_core::{CoreError as Error, CoreResult as Result};

/// Binary name used when neither an explicit path nor [`BINARY_PATH_ENV`]
/// provides one; resolved through `PATH` at spawn time.
pub const DEFAULT_BINARY: &str = "aliyunpan";

/// Environment variable overriding the `aliyunpan` binary path.
pub const BINARY_PATH_ENV: &str = "ALIYUNPAN_PATH";

/// Environment variable `aliyunpan` itself reads to locate its config directory
/// (`aliyunpan_config.json`, `aliyunpan_uploading.json`, logs, plugins).
pub const CONFIG_DIR_ENV: &str = "ALIYUNPAN_CONFIG_DIR";

/// Config filename written by `tickstep/aliyunpan` inside its config directory.
pub const CONFIG_FILE: &str = "aliyunpan_config.json";

/// Marker printed by `aliyunpan login` on success (`阿里云盘登录成功: <name>`).
pub const LOGIN_SUCCESS_MARKER: &str = "阿里云盘登录成功";

/// Marker printed by `aliyunpan drive <id>` on success (`切换到网盘：<name>`).
pub const DRIVE_SWITCH_MARKER: &str = "切换到网盘";

/// Timeout for `aliyunpan login` to print the OAuth authorization URL.
pub const LOGIN_START_TIMEOUT: Duration = Duration::from_secs(25);

/// Timeout for `aliyunpan login` to exchange the ticket after confirmation.
pub const LOGIN_COMPLETE_TIMEOUT: Duration = Duration::from_secs(60);

/// Lifetime of a pending OAuth authorization link (matches upstream's 5-minute TTL).
pub const LOGIN_SESSION_TTL: Duration = Duration::from_secs(300);

// Losing proof of child termination must not reopen account operations because
// upstream rewrites `aliyunpan_config.json` non-atomically in place. A backend
// restart is the explicit recovery boundary for this otherwise unreachable latch.
static UNCONFIRMED_CLEANUP_LEASE: OnceLock<Arc<OwnedMutexGuard<()>>> = OnceLock::new();

pub(crate) fn retain_cleanup_lease(lease: Arc<OwnedMutexGuard<()>>) {
    if UNCONFIRMED_CLEANUP_LEASE.set(lease).is_err() {
        tracing::debug!("aliyunpan account cleanup lock was already retained");
    }
}

/// Resolve the `aliyunpan` binary path: explicit override first, then
/// [`BINARY_PATH_ENV`], then [`DEFAULT_BINARY`].
pub fn resolve_binary_path(explicit: Option<&str>) -> String {
    crate::tool_support::resolve_binary_path(explicit, BINARY_PATH_ENV, DEFAULT_BINARY)
}

/// Process-wide exclusive lock over `aliyunpan` CLI invocations touching the
/// active config directory. API handlers use `try_lock_owned()` so they never
/// stall behind a multi-hour upload.
pub fn cli_lock() -> &'static Arc<Mutex<()>> {
    static LOCK: OnceLock<Arc<Mutex<()>>> = OnceLock::new();
    LOCK.get_or_init(|| Arc::new(Mutex::new(())))
}

/// Match CLI output lines that prove the OAuth refresh token itself is revoked
/// or expired and requires a fresh browser authorization.
///
/// Transient errors (`尝试登录失败`, `未登录账号` on a network blip,
/// `AccessTokenInvalid` / `token has expired` during a routine 2-hour rollover,
/// or upstream's `GetUserInfo` nil-pointer panic) are intentionally excluded so
/// retries can ride out transient failures and trigger `RefreshOpenTokenInNeed`.
pub fn is_hard_relogin_line(line: &str) -> bool {
    line.contains("InvalidParameter.RefreshToken")
        || line.contains("ERROR_NEED_LOGIN_AGAIN")
        || line.contains("RefreshTokenExpired")
}

/// Build a [`Command`] for `binary_path` with [`CONFIG_DIR_ENV`] applied when
/// `config_dir` is a non-empty override.
pub fn tool_command(binary_path: &str, config_dir: Option<&str>) -> Command {
    let mut command = Command::new(binary_path);
    if let Some(dir) = config_dir.map(str::trim).filter(|d| !d.is_empty()) {
        command.env(CONFIG_DIR_ENV, dir);
    }
    command
}

/// Probe `aliyunpan -v` against an isolated ephemeral config directory so
/// `aliyunpan`'s startup `checkLoginExpiredAndRelogin` never touches the real
/// config file or performs outbound network calls.
pub async fn probe_version(binary_path: &str, timeout: Duration) -> Result<CliOutput> {
    let temp_dir = tokio::task::spawn_blocking(|| {
        PrivateDirectory::new_in(&std::env::temp_dir(), "rust-srec-aliyunpan-version")
    })
    .await
    .map_err(|error| Error::Other(format!("aliyunpan version temp-dir task failed: {error}")))?
    .map_err(|error| {
        Error::Other(format!(
            "Could not create aliyunpan temp directory: {error}"
        ))
    })?;

    let mut command = Command::new(binary_path);
    command.env(CONFIG_DIR_ENV, temp_dir.path());
    ProxyTarget::Direct.apply_environment(&mut command);
    command.arg("-v");
    let output = crate::tool_support::run_capture(command, None, timeout, "aliyunpan").await;
    drop(temp_dir);
    output
}

/// Resolve the config directory `aliyunpan` uses for `(binary_path, config_dir)`
/// purely locally without spawning the CLI.
///
/// Matches upstream `internal/config/pan_config.go::GetConfigDir()` so callers
/// never trigger `aliyunpan`'s startup `checkLoginExpiredAndRelogin()` network
/// call or bypass configured proxies.
pub async fn resolve_config_dir(binary_path: &str, config_dir: Option<&str>) -> Result<PathBuf> {
    let explicit = config_dir
        .map(str::trim)
        .filter(|dir| !dir.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            std::env::var(CONFIG_DIR_ENV)
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        });

    if let Some(dir) = explicit {
        let binary = binary_path.to_owned();
        return tokio::task::spawn_blocking(move || {
            resolve_relative_to_binary(&binary, &dir, "aliyunpan")
        })
        .await
        .map_err(|error| {
            Error::Other(format!("aliyunpan config resolution task failed: {error}"))
        })?;
    }

    let binary = binary_path.to_owned();
    tokio::task::spawn_blocking(move || default_config_dir_offline(&binary))
        .await
        .map_err(|error| {
            Error::Other(format!("aliyunpan config resolution task failed: {error}"))
        })?
}

/// Mirror upstream `internal/config/pan_config.go::GetConfigDir()` when
/// `ALIYUNPAN_CONFIG_DIR` is unset and spawning `aliyunpan env` is undesirable.
fn default_config_dir_offline(binary: &str) -> Result<PathBuf> {
    // 2. $XDG_CONFIG_HOME/aliyunpan (or OS default XDG config home)
    if let Some(xdg) = xdg_config_home() {
        let candidate = xdg.join("aliyunpan");
        if candidate.is_dir() {
            return Ok(candidate);
        }
    }
    // 3. /etc/aliyunpan on Linux
    #[cfg(target_os = "linux")]
    {
        let etc = PathBuf::from("/etc/aliyunpan");
        if etc.is_dir() {
            return Ok(etc);
        }
    }
    // 4. ~/.aliyunpan on Linux and Windows
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    if let Some(home) = home_dir() {
        let dot = home.join(".aliyunpan");
        if dot.is_dir() {
            return Ok(dot);
        }
    }
    // 5. Executable directory
    let exe = resolve_executable(binary, "aliyunpan")?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| Error::Other("aliyunpan executable directory unavailable".to_owned()))
}

fn xdg_config_home() -> Option<PathBuf> {
    if let Ok(val) = std::env::var("XDG_CONFIG_HOME")
        && !val.trim().is_empty()
    {
        return Some(PathBuf::from(val));
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        home_dir().map(|h| h.join("Library").join("Application Support"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        home_dir().map(|h| h.join(".config"))
    }
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// Build a [`Command`] configured to reach Aliyun Drive through `proxy`,
/// rejecting execution if `aliyunpan_config.json` sets a conflicting `"proxy"`
/// value of its own when `proxy != ProxyTarget::System`.
pub async fn connected_command(
    binary_path: &str,
    config_dir: Option<&str>,
    proxy: &ProxyTarget,
) -> Result<Command> {
    if *proxy != ProxyTarget::System {
        let directory = resolve_config_dir(binary_path, config_dir).await?;
        let proxy = proxy.clone();
        tokio::task::spawn_blocking(move || {
            reject_json_proxy(&directory.join(CONFIG_FILE), &proxy, "aliyunpan")
        })
        .await
        .map_err(|error| Error::Other(format!("aliyunpan config check task failed: {error}")))??;
    }
    let mut command = tool_command(binary_path, config_dir);
    srec_core::domain::proxy::set_tool_environment(&mut command, proxy, "aliyunpan")?;
    Ok(command)
}

/// Run a short-lived `aliyunpan` command (`who`, `quota`, `drive`) inside a
/// dedicated cleanup-owning task holding `lease`.
///
/// If the caller cancels (e.g. HTTP client disconnect) or `timeout` fires, the
/// spawned task terminates the contained process tree and awaits confirmation
/// before releasing `lease`, preventing concurrent writers from racing
/// `aliyunpan`'s non-atomic in-place `aliyunpan_config.json` rewrites. If
/// process-tree termination cannot be confirmed, `lease` is latched for the
/// lifetime of the process.
pub async fn run_capture_guarded(
    command: Command,
    stdin_input: Option<&[u8]>,
    timeout: Duration,
    lease: Arc<OwnedMutexGuard<()>>,
) -> Result<CliOutput> {
    let stdin_owned = stdin_input.map(|bytes| bytes.to_vec());
    let cancel = CancellationToken::new();
    let _cancel_on_drop = cancel.clone().drop_guard();
    tokio::spawn(async move {
        let lease_for_latch = Arc::clone(&lease);
        let result = run_contained_capture(
            command,
            stdin_owned.as_deref(),
            timeout,
            "aliyunpan",
            Some(&cancel),
            move |error| {
                retain_cleanup_lease(lease_for_latch);
                tracing::error!(
                    %error,
                    "aliyunpan account access remains locked after unconfirmed child cleanup; backend restart is required"
                );
            },
        )
        .await;
        drop(lease);
        result
    })
    .await
    .map_err(|error| Error::Other(format!("aliyunpan capture task failed: {error}")))?
}

/// Atomically clear all signed-in accounts (`activeUID` and `userList`) from
/// `aliyunpan_config.json` while preserving non-credential client fields.
///
/// Works offline and when tokens are expired or revoked (unlike upstream
/// `aliyunpan logout -y`, which silently no-ops whenever `ActiveUser()` fails
/// its network bootstrap or switches to a second account in `userList`).
/// Returns `true` if a signed-in session (or corrupt config) was cleared, and
/// `false` if no account was signed in.
pub async fn clear_local_session(
    binary_path: &str,
    config_dir: Option<&str>,
    _lease: &Arc<OwnedMutexGuard<()>>,
) -> Result<bool> {
    let dir = resolve_config_dir(binary_path, config_dir).await?;
    tokio::task::spawn_blocking(move || clear_local_session_in_dir(&dir))
        .await
        .map_err(|error| Error::Other(format!("aliyunpan logout task failed: {error}")))?
}

fn clear_local_session_in_dir(config_dir: &Path) -> Result<bool> {
    let path = config_dir.join(CONFIG_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(Error::io_path(
                "reading aliyunpan config for logout",
                &path,
                error,
            ));
        }
    };

    let (value, cleared) = match serde_json::from_slice::<Value>(&bytes) {
        Ok(mut parsed) if parsed.is_object() => {
            let object = parsed
                .as_object_mut()
                .ok_or_else(|| Error::validation("aliyunpan config must be a JSON object"))?;
            let had_active = object
                .get("activeUID")
                .and_then(Value::as_str)
                .is_some_and(|uid| !uid.trim().is_empty());
            let had_users = object
                .get("userList")
                .and_then(Value::as_array)
                .is_some_and(|users| !users.is_empty());
            if !had_active && !had_users {
                return Ok(false);
            }
            object.insert("activeUID".to_owned(), Value::String(String::new()));
            object.insert("userList".to_owned(), Value::Array(Vec::new()));
            (parsed, true)
        }
        Ok(_) | Err(_) => {
            tracing::warn!(
                path = %path.display(),
                "Resetting unreadable aliyunpan config file during logout"
            );
            (serde_json::json!({ "activeUID": "", "userList": [] }), true)
        }
    };

    write_private_json_atomic(&path, &value, "rust-srec-aliyunpan-logout", "aliyunpan")?;
    Ok(cleared)
}

/// One Aliyun Drive space listed in `aliyunpan_config.json` (`userList[].driveList`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AliyunDriveInfo {
    pub drive_id: String,
    pub drive_name: String,
    /// Upstream tag: `"File"` (backup drive) or `"Resource"` (resource library).
    pub drive_tag: String,
}

/// Account and drive metadata read directly from `aliyunpan_config.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AliyunConfigSnapshot {
    pub user_id: Option<String>,
    pub nickname: Option<String>,
    pub active_drive_id: Option<String>,
    pub drives: Vec<AliyunDriveInfo>,
}

impl AliyunConfigSnapshot {
    pub fn is_logged_in(&self) -> bool {
        self.user_id.as_deref().is_some_and(|id| !id.is_empty())
    }

    pub fn active_drive(&self) -> Option<&AliyunDriveInfo> {
        let active = self.active_drive_id.as_deref()?;
        self.drives.iter().find(|drive| drive.drive_id == active)
    }

    pub fn drive_id_by_tag(&self, tag: &str) -> Option<&str> {
        self.drives
            .iter()
            .find(|drive| drive.drive_tag.eq_ignore_ascii_case(tag))
            .map(|drive| drive.drive_id.as_str())
    }
}

/// Resolve the `aliyunpan` config directory and read its local account/drive
/// snapshot on a blocking thread. Returns an empty snapshot on any failure.
pub async fn read_config_snapshot_async(
    binary_path: &str,
    config_dir: Option<&str>,
) -> AliyunConfigSnapshot {
    let Ok(dir) = resolve_config_dir(binary_path, config_dir).await else {
        return AliyunConfigSnapshot::default();
    };
    tokio::task::spawn_blocking(move || read_config_snapshot(&dir))
        .await
        .unwrap_or_default()
}

/// Read the active user and drive list from `aliyunpan_config.json` without
/// spawning the CLI. Returns an empty snapshot if the file is absent, invalid,
/// or has no active account.
pub fn read_config_snapshot(config_dir: &Path) -> AliyunConfigSnapshot {
    let path = config_dir.join(CONFIG_FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return AliyunConfigSnapshot::default();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return AliyunConfigSnapshot::default();
    };
    snapshot_from_config_json(&value)
}

pub(crate) fn snapshot_from_config_json(value: &Value) -> AliyunConfigSnapshot {
    let Some(active_uid) = value
        .get("activeUID")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|uid| !uid.is_empty())
    else {
        return AliyunConfigSnapshot::default();
    };
    let Some(user) = value
        .get("userList")
        .and_then(Value::as_array)
        .and_then(|users| {
            users
                .iter()
                .find(|u| u.get("userId").and_then(Value::as_str) == Some(active_uid))
        })
    else {
        return AliyunConfigSnapshot::default();
    };
    let nickname = user
        .get("nickname")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let active_drive_id = user
        .get("activeDriveId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let drives = user
        .get("driveList")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    let drive_id = item
                        .get("driveId")
                        .and_then(Value::as_str)?
                        .trim()
                        .to_owned();
                    if drive_id.is_empty() {
                        return None;
                    }
                    let drive_tag = item
                        .get("driveTag")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    // Upstream `drive` command hides Album drives from upload/switch targets.
                    if drive_tag.eq_ignore_ascii_case("Album") {
                        return None;
                    }
                    let drive_name = item
                        .get("driveName")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    Some(AliyunDriveInfo {
                        drive_id,
                        drive_name,
                        drive_tag,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    AliyunConfigSnapshot {
        user_id: Some(active_uid.to_owned()),
        nickname,
        active_drive_id,
        drives,
    }
}

/// Account identity parsed from `aliyunpan who` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliyunAccount {
    pub user_id: String,
    pub nickname: String,
    pub drive_name: Option<String>,
}

/// Parse `aliyunpan who` output:
/// `当前帐号UID: %s, 昵称: %s, 三方权益包: %s, 当前使用网盘：%s`.
pub fn parse_who(output: &str) -> Option<AliyunAccount> {
    for line in output.lines() {
        let Some(rest) = line
            .split("当前帐号UID:")
            .nth(1)
            .or_else(|| line.split("当前帐号UID：").nth(1))
        else {
            continue;
        };
        let user_id = rest.split(',').next().unwrap_or(rest).trim();
        if user_id.is_empty() {
            continue;
        }
        let nickname = rest
            .split("昵称:")
            .nth(1)
            .or_else(|| rest.split("昵称：").nth(1))
            .map(|part| part.split(',').next().unwrap_or(part).trim().to_owned())
            .unwrap_or_default();
        let drive_name = rest
            .split("当前使用网盘：")
            .nth(1)
            .or_else(|| rest.split("当前使用网盘:").nth(1))
            .map(|part| part.trim().to_owned())
            .filter(|name| !name.is_empty());
        return Some(AliyunAccount {
            user_id: user_id.to_owned(),
            nickname,
            drive_name,
        });
    }
    None
}

/// Storage usage parsed from `aliyunpan quota` output.
pub type AliyunQuota = crate::tool_support::Quota;

/// Parse `aliyunpan quota` output:
/// `账号: %s, uid: %s, 个人空间总额: %s, 个人空间已使用: %s, 比率: %.2f%%`.
pub fn parse_quota(output: &str) -> Option<AliyunQuota> {
    parse_labeled_quota(output, "个人空间总额:", "个人空间已使用:")
}

/// Extract the Aliyun Drive OAuth authorization URL printed by `aliyunpan login`.
pub fn parse_auth_url(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        let Some(start) = trimmed.find("https://") else {
            continue;
        };
        let candidate = trimmed[start..]
            .split_whitespace()
            .next()
            .unwrap_or_default();
        if candidate.contains("/oauth/authorize") {
            return Some(candidate.to_owned());
        }
    }
    None
}

mod login;

pub use login::{
    AliyunLoginOutcome, StartedLoginSession, cancel_login, complete_login, start_login,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_who_extracts_uid_nickname_and_drive() {
        let output = "当前帐号UID: c7a3b1234567890abcdef1234567890a, 昵称: streamer_user, 三方权益包: 未开通, 当前使用网盘：备份盘\n";
        assert_eq!(
            parse_who(output),
            Some(AliyunAccount {
                user_id: "c7a3b1234567890abcdef1234567890a".to_owned(),
                nickname: "streamer_user".to_owned(),
                drive_name: Some("备份盘".to_owned()),
            })
        );
        assert_eq!(parse_who("未登录账号\n"), None);
    }

    #[test]
    fn parse_quota_extracts_total_and_used_bytes() {
        let output = "账号: streamer_user, uid: c7a3b1, 个人空间总额: 2.00TB, 个人空间已使用: 512.00GB, 比率: 25.00%\n";
        assert_eq!(
            parse_quota(output),
            Some(AliyunQuota {
                used_bytes: 512 * 1024u64.pow(3),
                total_bytes: 2 * 1024u64.pow(4),
            })
        );
    }

    #[test]
    fn clear_local_session_clears_all_accounts_offline_and_preserves_client_fields() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join(CONFIG_FILE);
        assert!(!clear_local_session_in_dir(dir.path()).unwrap());
        assert!(!config_path.exists());

        std::fs::write(
            &config_path,
            serde_json::to_vec_pretty(&serde_json::json!({
                "deviceId": "dev-1",
                "clientId": "cli-1",
                "activeUID": "u1",
                "userList": [
                    { "userId": "u1", "nickname": "A" },
                    { "userId": "u2", "nickname": "B" }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        assert!(clear_local_session_in_dir(dir.path()).unwrap());
        let saved: Value = serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
        assert_eq!(saved["activeUID"], "");
        assert_eq!(saved["userList"], serde_json::json!([]));
        assert_eq!(saved["deviceId"], "dev-1");
        assert_eq!(saved["clientId"], "cli-1");
        assert!(!read_config_snapshot(dir.path()).is_logged_in());
        // Second call is an idempotent no-op.
        assert!(!clear_local_session_in_dir(dir.path()).unwrap());
    }

    #[test]
    fn parse_auth_url_extracts_oauth_authorize_link() {
        let output = "参考文档: https://github.com/tickstep/aliyunpan\n\
                      请在浏览器打开以下链接进行登录，链接有效时间为5分钟。\n\
                      注意：你需要进行一次授权一次扫码的两次登录。\n\
                      https://openapi.alipan.com/oauth/authorize?client_id=abc&redirect_uri=https%3A%2F%2Fapi.tickstep.com%2Fauth%2Ftickstep%2Faliyunpan%2Ftoken%2Fopenapi%2Fticket123%2Fauth2  请尽快打开\n\n";
        assert_eq!(
            parse_auth_url(output).as_deref(),
            Some(
                "https://openapi.alipan.com/oauth/authorize?client_id=abc&redirect_uri=https%3A%2F%2Fapi.tickstep.com%2Fauth%2Ftickstep%2Faliyunpan%2Ftoken%2Fopenapi%2Fticket123%2Fauth2"
            )
        );
    }

    #[test]
    fn snapshot_from_config_json_filters_album_and_resolves_tags() {
        let json = serde_json::json!({
            "activeUID": "user-1",
            "userList": [{
                "userId": "user-1",
                "nickname": "Demo",
                "activeDriveId": "111",
                "driveList": [
                    { "driveId": "111", "driveName": "备份盘", "driveTag": "File" },
                    { "driveId": "222", "driveName": "资源库", "driveTag": "Resource" },
                    { "driveId": "333", "driveName": "相册", "driveTag": "Album" }
                ]
            }]
        });
        let snapshot = snapshot_from_config_json(&json);
        assert!(snapshot.is_logged_in());
        assert_eq!(snapshot.nickname.as_deref(), Some("Demo"));
        assert_eq!(snapshot.drives.len(), 2);
        assert_eq!(snapshot.drive_id_by_tag("File"), Some("111"));
        assert_eq!(snapshot.drive_id_by_tag("Resource"), Some("222"));
        assert_eq!(snapshot.drive_id_by_tag("Album"), None);
    }
}
