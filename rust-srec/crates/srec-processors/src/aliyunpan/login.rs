//! Two-phase interactive OAuth login driver for `tickstep/aliyunpan`.
//!
//! `aliyunpan login` mints a 5-minute OAuth ticket, prints an authorization URL
//! (`https://openapi.alipan.com/oauth/authorize?...`), blocks on `peterh/liner`
//! waiting for `\n` on stdin, then exchanges the ticket and writes the new
//! account into `aliyunpan_config.json`.
//!
//! Protocol: tickstep/aliyunpan v0.4.0 `internal/command/login.go`,
//! `internal/config/pan_config.go`, `cmder/cmdliner/cmdliner.go`, and
//! `peterh/liner` v1.2.1 `promptUnsupported`.
//!
//! Staging shares [`ConfigStage`] with `baidupcs::login`: `aliyunpan login`
//! runs against a private temporary copy of `aliyunpan_config.json` with
//! command history blocked, and only the active account (plus newly
//! initialized client fields when the target file did not yet exist) is merged
//! atomically into the real config after the child exits cleanly.

use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use jiff::Timestamp;
use parking_lot::Mutex as SyncMutex;
use process_utils::{ContainedChild, NoWindowExt};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{OwnedMutexGuard, oneshot};
use tokio::time::Instant;

use super::{
    AliyunDriveInfo, CONFIG_DIR_ENV, CONFIG_FILE, LOGIN_COMPLETE_TIMEOUT, LOGIN_SESSION_TTL,
    LOGIN_START_TIMEOUT, LOGIN_SUCCESS_MARKER, cli_lock, parse_auth_url, read_config_snapshot,
    resolve_config_dir, retain_cleanup_lease, tool_command,
};
use crate::tool_support::{
    ConfigStage, StageSpec, combine_output, drain_bounded, reject_json_proxy,
};
use srec_core::domain::proxy::{OutputScrubber, ProxyTarget, set_tool_environment};
use srec_core::{CoreError as Error, CoreResult as Result};

const HISTORY_FILE: &str = "aliyunpan_command_history.txt";
const OUTPUT_LIMIT: usize = 1024 * 1024;
const STAGE_SPEC: StageSpec = StageSpec {
    config_file: CONFIG_FILE,
    history_file: HISTORY_FILE,
    temp_prefix: "rust-srec-aliyunpan-login",
    tool_label: "aliyunpan",
    seed_empty_object: false,
};

/// Result of [`start_login`]: an active CLI child waiting for user confirmation.
#[derive(Debug, Clone)]
pub struct StartedLoginSession {
    pub session_id: String,
    pub auth_url: String,
    pub expires_at_ms: i64,
}

/// Result of [`complete_login`].
#[derive(Debug, Clone)]
pub struct AliyunLoginOutcome {
    pub success: bool,
    pub user_id: Option<String>,
    pub nickname: Option<String>,
    pub active_drive_id: Option<String>,
    pub drives: Vec<AliyunDriveInfo>,
    pub message: String,
}

struct StartArgs {
    binary_path: String,
    config_dir: Option<String>,
    proxy: ProxyTarget,
    start_timeout: Duration,
    session_ttl: Duration,
    complete_timeout: Duration,
}

enum LoginAction {
    Complete(oneshot::Sender<Result<AliyunLoginOutcome>>),
    Cancel(oneshot::Sender<()>),
}

struct PendingSessionHandle {
    session_id: String,
    action_tx: oneshot::Sender<LoginAction>,
}

fn active_session_slot() -> &'static SyncMutex<Option<PendingSessionHandle>> {
    static SLOT: OnceLock<SyncMutex<Option<PendingSessionHandle>>> = OnceLock::new();
    SLOT.get_or_init(|| SyncMutex::new(None))
}

fn clear_active_session_if(session_id: &str) {
    let mut guard = active_session_slot().lock();
    if guard
        .as_ref()
        .is_some_and(|handle| handle.session_id == session_id)
    {
        *guard = None;
    }
}

fn take_pending_session(session_id: &str) -> Result<PendingSessionHandle> {
    active_session_slot()
        .lock()
        .take_if(|handle| handle.session_id == session_id)
        .ok_or_else(|| Error::not_found("aliyunpan_login_session", session_id))
}

/// Start an interactive `aliyunpan login` session, returning the OAuth URL the
/// user must open in a browser before calling [`complete_login`].
///
/// Fails with [`Error::Conflict`] when an upload or another login/logout is
/// already using the CLI lock.
pub async fn start_login(
    binary_path: &str,
    config_dir: Option<&str>,
    proxy: &ProxyTarget,
) -> Result<StartedLoginSession> {
    start_login_with_timeouts(StartArgs {
        binary_path: binary_path.to_owned(),
        config_dir: config_dir.map(str::to_owned),
        proxy: proxy.clone(),
        start_timeout: LOGIN_START_TIMEOUT,
        session_ttl: LOGIN_SESSION_TTL,
        complete_timeout: LOGIN_COMPLETE_TIMEOUT,
    })
    .await
}

async fn start_login_with_timeouts(args: StartArgs) -> Result<StartedLoginSession> {
    let Ok(lease) = cli_lock().clone().try_lock_owned() else {
        return Err(Error::Conflict(
            "aliyunpan is busy (an upload or another login is in progress); try again later"
                .to_owned(),
        ));
    };
    let lease = Arc::new(lease);
    let caller_deadline = Instant::now() + args.start_timeout + Duration::from_secs(5);
    let (start_tx, start_rx) = oneshot::channel();

    // Run both startup (waiting for the OAuth URL) and the subsequent pending
    // session inside one cleanup-owning task so dropping `start_rx` on client
    // disconnect still reaps the child and retains the lock if cleanup fails.
    tokio::spawn(run_login_lifecycle(args, lease, start_tx));

    tokio::time::timeout_at(caller_deadline, start_rx)
        .await
        .map_err(|_| {
            Error::Other(
                "aliyunpan login start timed out; account cleanup may still be running".to_owned(),
            )
        })?
        .map_err(|_| Error::Other("aliyunpan login task ended unexpectedly".to_owned()))?
}

/// Complete a previously started login session after the user has authorized in
/// their browser.
pub async fn complete_login(session_id: &str) -> Result<AliyunLoginOutcome> {
    let handle = take_pending_session(session_id)?;
    let (reply_tx, reply_rx) = oneshot::channel();
    if handle
        .action_tx
        .send(LoginAction::Complete(reply_tx))
        .is_err()
    {
        return Err(Error::not_found("aliyunpan_login_session", session_id));
    }
    reply_rx
        .await
        .map_err(|_| Error::Other("aliyunpan login task ended unexpectedly".to_owned()))?
}

/// Cancel a pending login session, terminating the child process and releasing
/// [`cli_lock`]. Returns `true` if a matching session was active and cancelled.
pub async fn cancel_login(session_id: &str) -> bool {
    let Ok(handle) = take_pending_session(session_id) else {
        return false;
    };
    let (reply_tx, reply_rx) = oneshot::channel();
    if handle
        .action_tx
        .send(LoginAction::Cancel(reply_tx))
        .is_err()
    {
        return false;
    }
    let _ = reply_rx.await;
    true
}

/// Owns every resource of a spawned `aliyunpan login` child through startup,
/// user wait, completion, or latched teardown.
struct PendingSession {
    session_id: String,
    child: ContainedChild,
    stdin: Option<tokio::process::ChildStdin>,
    stdout_task: tokio::task::JoinHandle<io::Result<String>>,
    stderr_task: tokio::task::JoinHandle<io::Result<String>>,
    stage: ConfigStage,
    target_dir: PathBuf,
    scrubber: OutputScrubber,
    lease: Arc<OwnedMutexGuard<()>>,
    complete_timeout: Duration,
}

impl PendingSession {
    async fn run(mut self, action_rx: oneshot::Receiver<LoginAction>, expires_at: Instant) {
        let action = tokio::select! {
            biased;
            received = action_rx => received.ok(),
            _ = tokio::time::sleep_until(expires_at) => {
                tracing::info!(session_id = %self.session_id, "Expiring abandoned aliyunpan login session");
                None
            }
            status = self.child.wait() => {
                tracing::debug!(session_id = %self.session_id, ?status, "aliyunpan login child exited before confirmation");
                clear_active_session_if(&self.session_id);
                let _ = self.stdout_task.await;
                let _ = self.stderr_task.await;
                return;
            }
        };

        clear_active_session_if(&self.session_id);

        match action {
            Some(LoginAction::Complete(reply_tx)) => {
                let outcome = self.finish().await;
                let _ = reply_tx.send(outcome);
            }
            Some(LoginAction::Cancel(reply_tx)) => {
                self.abort().await;
                let _ = reply_tx.send(());
            }
            None => self.abort().await,
        }
    }

    async fn abort(mut self) {
        self.stdin.take();
        terminate_with_latch(&mut self.child, self.stage, &self.lease).await;
        let _ = self.stdout_task.await;
        let _ = self.stderr_task.await;
    }

    async fn finish(mut self) -> Result<AliyunLoginOutcome> {
        if let Some(mut stdin) = self.stdin.take() {
            if let Err(error) = stdin.write_all(b"\n").await
                && error.kind() != io::ErrorKind::BrokenPipe
            {
                self.abort().await;
                return Err(Error::Other(format!(
                    "Failed sending confirmation to aliyunpan login: {error}"
                )));
            }
            if let Err(error) = stdin.shutdown().await
                && error.kind() != io::ErrorKind::BrokenPipe
            {
                self.abort().await;
                return Err(Error::Other(format!(
                    "Failed closing aliyunpan login stdin: {error}"
                )));
            }
        }

        let complete_timeout = self.complete_timeout;
        let deadline = Instant::now() + complete_timeout;
        let status = match tokio::time::timeout_at(deadline, self.child.wait()).await {
            Ok(Ok(status)) => status,
            Ok(Err(error)) => {
                self.abort().await;
                return Err(Error::Other(format!(
                    "Failed waiting for aliyunpan login: {error}"
                )));
            }
            Err(_) => {
                self.abort().await;
                return Err(Error::Other(format!(
                    "aliyunpan login did not finish within {}s after confirmation",
                    complete_timeout.as_secs()
                )));
            }
        };

        let stdout_text = self
            .stdout_task
            .await
            .map_err(|e| Error::Other(format!("aliyunpan stdout task failed: {e}")))?
            .map_err(|e| Error::Other(format!("aliyunpan stdout read failed: {e}")))?;
        let stderr_text = self
            .stderr_task
            .await
            .map_err(|e| Error::Other(format!("aliyunpan stderr task failed: {e}")))?
            .map_err(|e| Error::Other(format!("aliyunpan stderr read failed: {e}")))?;
        let message = self
            .scrubber
            .scrub(&combine_output(&stdout_text, &stderr_text));

        if !status.success() || !message.contains(LOGIN_SUCCESS_MARKER) {
            return Ok(AliyunLoginOutcome {
                success: false,
                user_id: None,
                nickname: None,
                active_drive_id: None,
                drives: Vec::new(),
                message,
            });
        }

        let stage = self.stage;
        tokio::task::spawn_blocking(move || commit_stage(stage))
            .await
            .map_err(|error| {
                Error::Other(format!("aliyunpan account commit task failed: {error}"))
            })??;

        let target_dir = self.target_dir;
        let snapshot = tokio::task::spawn_blocking(move || read_config_snapshot(&target_dir))
            .await
            .map_err(|error| Error::Other(format!("aliyunpan config read task failed: {error}")))?;

        Ok(AliyunLoginOutcome {
            success: true,
            user_id: snapshot.user_id,
            nickname: snapshot.nickname,
            active_drive_id: snapshot.active_drive_id,
            drives: snapshot.drives,
            message,
        })
    }
}

async fn run_login_lifecycle(
    args: StartArgs,
    lease: Arc<OwnedMutexGuard<()>>,
    mut start_tx: oneshot::Sender<Result<StartedLoginSession>>,
) {
    let scrubber = OutputScrubber::for_target(&args.proxy);
    let target_dir = match resolve_config_dir(&args.binary_path, args.config_dir.as_deref()).await {
        Ok(dir) => dir,
        Err(error) => {
            let _ = start_tx.send(Err(error));
            return;
        }
    };

    let proxy_for_check = args.proxy.clone();
    let target_for_stage = target_dir.clone();
    let stage = match tokio::task::spawn_blocking(move || {
        reject_json_proxy(
            &target_for_stage.join(CONFIG_FILE),
            &proxy_for_check,
            "aliyunpan",
        )?;
        ConfigStage::prepare(&target_for_stage, STAGE_SPEC)
    })
    .await
    {
        Ok(Ok(stage)) => stage,
        Ok(Err(error)) => {
            let _ = start_tx.send(Err(error));
            return;
        }
        Err(error) => {
            let _ = start_tx.send(Err(Error::Other(format!(
                "aliyunpan staging task failed: {error}"
            ))));
            return;
        }
    };

    let mut command = tool_command(&args.binary_path, None);
    command.env(CONFIG_DIR_ENV, stage.stage_dir());
    if let Err(error) = set_tool_environment(&mut command, &args.proxy, "aliyunpan") {
        let _ = start_tx.send(Err(error));
        return;
    }
    command.arg("login");
    command.no_window();
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process_utils::use_system_thp(&mut command);

    let mut child = match ContainedChild::spawn(&mut command) {
        Ok(child) => child,
        Err(error) => {
            let _ = start_tx.send(Err(Error::Other(format!(
                "Failed to spawn aliyunpan: {error}"
            ))));
            return;
        }
    };
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.take_stdin(), child.take_stdout(), child.take_stderr())
    else {
        terminate_with_latch(&mut child, stage, &lease).await;
        let _ = start_tx.send(Err(Error::Other("Missing aliyunpan stdio pipe".to_owned())));
        return;
    };

    let stderr_task = tokio::spawn(drain_bounded(stderr, OUTPUT_LIMIT, "aliyunpan"));
    let mut reader = BufReader::new(stdout);
    let mut pre_url_output = String::new();
    let deadline = Instant::now() + args.start_timeout;

    let auth_url = loop {
        let mut line = String::new();
        let read_event = tokio::select! {
            biased;
            _ = start_tx.closed() => {
                drop(stdin);
                terminate_with_latch(&mut child, stage, &lease).await;
                let _ = stderr_task.await;
                return;
            }
            result = tokio::time::timeout_at(deadline, reader.read_line(&mut line)) => result,
        };
        match read_event {
            Ok(Ok(0)) => {
                drop(stdin);
                terminate_with_latch(&mut child, stage, &lease).await;
                let stderr_text = stderr_task
                    .await
                    .ok()
                    .and_then(std::result::Result::ok)
                    .unwrap_or_default();
                let scrubbed = scrubber.scrub(&combine_output(pre_url_output.trim(), &stderr_text));
                let detail = if scrubbed.trim().is_empty() {
                    "aliyunpan login exited before returning an authorization link".to_owned()
                } else {
                    format!(
                        "aliyunpan login failed before returning an authorization link: {}",
                        scrubbed.trim()
                    )
                };
                let _ = start_tx.send(Err(Error::Other(detail)));
                return;
            }
            Ok(Ok(_)) => {
                if pre_url_output.len() + line.len() <= OUTPUT_LIMIT {
                    pre_url_output.push_str(&line);
                }
                if let Some(url) = parse_auth_url(&line) {
                    break url;
                }
            }
            Ok(Err(error)) => {
                drop(stdin);
                terminate_with_latch(&mut child, stage, &lease).await;
                let _ = stderr_task.await;
                let _ = start_tx.send(Err(Error::Other(format!(
                    "Failed reading aliyunpan login output: {error}"
                ))));
                return;
            }
            Err(_) => {
                drop(stdin);
                terminate_with_latch(&mut child, stage, &lease).await;
                let _ = stderr_task.await;
                let _ = start_tx.send(Err(Error::Other(format!(
                    "aliyunpan login did not produce an authorization URL within {}s",
                    args.start_timeout.as_secs()
                ))));
                return;
            }
        }
    };

    let session_id = uuid::Uuid::new_v4().to_string();
    let expires_at = Instant::now() + args.session_ttl;
    let expires_at_ms = Timestamp::now().as_millisecond()
        + i64::try_from(args.session_ttl.as_millis()).unwrap_or(300_000);
    let (action_tx, action_rx) = oneshot::channel::<LoginAction>();

    // Keep draining stdout in the background while waiting so the child never
    // blocks on a full pipe (for example, printing the prompt string).
    let stdout_task = tokio::spawn(drain_bounded(reader, OUTPUT_LIMIT, "aliyunpan"));
    let session = PendingSession {
        session_id: session_id.clone(),
        child,
        stdin: Some(stdin),
        stdout_task,
        stderr_task,
        stage,
        target_dir,
        scrubber,
        lease,
        complete_timeout: args.complete_timeout,
    };

    let installed = {
        let mut slot = active_session_slot().lock();
        if slot.is_some() {
            false
        } else {
            *slot = Some(PendingSessionHandle {
                session_id: session_id.clone(),
                action_tx,
            });
            true
        }
    };
    if !installed {
        // Practically impossible under `cli_lock`, guarded defensively.
        session.abort().await;
        let _ = start_tx.send(Err(Error::Conflict(
            "Another aliyunpan login session is already active".to_owned(),
        )));
        return;
    }

    if start_tx
        .send(Ok(StartedLoginSession {
            session_id: session_id.clone(),
            auth_url,
            expires_at_ms,
        }))
        .is_err()
    {
        clear_active_session_if(&session_id);
        session.abort().await;
        return;
    }

    session.run(action_rx, expires_at).await;
}

async fn terminate_with_latch(
    child: &mut ContainedChild,
    stage: ConfigStage,
    lease: &Arc<OwnedMutexGuard<()>>,
) {
    if let Err(error) = child
        .terminate_tree_until(Instant::now() + Duration::from_secs(5))
        .await
    {
        let retained = stage.keep_dir();
        retain_cleanup_lease(lease.clone());
        tracing::error!(
            path = %retained.display(),
            %error,
            "aliyunpan account access remains locked after unconfirmed child cleanup; backend restart is required"
        );
    }
}

fn commit_stage(stage: ConfigStage) -> Result<()> {
    stage.commit(|original, staged| match original {
        Some(original) => {
            merge_account(original, &staged)?;
            Ok(original.clone())
        }
        None => {
            validate_staged_account(&staged)?;
            Ok(staged)
        }
    })
}

fn validate_staged_account(staged: &Value) -> Result<(String, Value)> {
    let uid = staged
        .get("activeUID")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|uid| !uid.is_empty())
        .ok_or_else(|| Error::validation("aliyunpan login did not persist an active account"))?;
    let account = staged
        .get("userList")
        .and_then(Value::as_array)
        .and_then(|users| {
            users
                .iter()
                .find(|user| user.get("userId").and_then(Value::as_str) == Some(uid))
        })
        .ok_or_else(|| {
            Error::validation("aliyunpan login did not persist the active account details")
        })?
        .clone();
    Ok((uid.to_owned(), account))
}

fn merge_account(original: &mut Value, staged: &Value) -> Result<()> {
    let (uid, account) = validate_staged_account(staged)?;
    let object = original
        .as_object_mut()
        .ok_or_else(|| Error::validation("aliyunpan config must be a JSON object"))?;
    let users = object
        .entry("userList")
        .or_insert_with(|| Value::Array(Vec::new()));
    if users.is_null() {
        *users = Value::Array(Vec::new());
    }
    let users = users
        .as_array_mut()
        .ok_or_else(|| Error::validation("Unsupported aliyunpan userList config"))?;
    if let Some(existing) = users
        .iter_mut()
        .find(|user| user.get("userId").and_then(Value::as_str) == Some(uid.as_str()))
    {
        *existing = account;
    } else {
        users.push(account);
    }
    object.insert("activeUID".to_owned(), Value::String(uid));
    // Preserve deviceId / clientId generated by aliyunpan when the existing
    // config lacked them so token refreshes stay bound to the same client.
    for key in ["deviceId", "deviceName", "clientId"] {
        let missing = object
            .get(key)
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty());
        if missing
            && let Some(val) = staged
                .get(key)
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        {
            object.insert(key.to_owned(), val.clone());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_start_args(binary_path: &str, config_dir: &str, session_ttl: Duration) -> StartArgs {
        StartArgs {
            binary_path: binary_path.to_owned(),
            config_dir: Some(config_dir.to_owned()),
            proxy: ProxyTarget::Direct,
            start_timeout: Duration::from_secs(10),
            session_ttl,
            complete_timeout: Duration::from_secs(10),
        }
    }

    #[test]
    fn merge_account_updates_existing_and_preserves_other_settings() {
        let mut original = serde_json::json!({
            "configVer": "1.0",
            "activeUID": "old-user",
            "deviceId": "existing-dev",
            "maxUploadParallel": 5,
            "userList": [
                { "userId": "old-user", "nickname": "Old" },
                { "userId": "new-user", "nickname": "Stale" }
            ]
        });
        let staged = serde_json::json!({
            "configVer": "1.0",
            "activeUID": "new-user",
            "deviceId": "staged-dev",
            "clientId": "staged-client",
            "userList": [
                { "userId": "new-user", "nickname": "Fresh", "activeDriveId": "111" }
            ]
        });

        merge_account(&mut original, &staged).unwrap();
        assert_eq!(original["activeUID"], "new-user");
        assert_eq!(original["maxUploadParallel"], 5);
        assert_eq!(original["deviceId"], "existing-dev");
        assert_eq!(original["clientId"], "staged-client");
        let users = original["userList"].as_array().unwrap();
        assert_eq!(users.len(), 2);
        assert_eq!(users[0]["userId"], "old-user");
        assert_eq!(users[1]["nickname"], "Fresh");

        // Merging into a config with null/missing userList appends cleanly.
        let mut bare = serde_json::json!({ "configVer": "1.0", "userList": null });
        merge_account(&mut bare, &staged).unwrap();
        let bare_users = bare["userList"].as_array().unwrap();
        assert_eq!(bare_users.len(), 1);
        assert_eq!(bare_users[0]["userId"], "new-user");
    }

    #[test]
    fn stage_rejects_commit_when_config_changed_externally() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join(CONFIG_FILE);
        std::fs::write(&config_path, r#"{"activeUID":"","userList":[]}"#).unwrap();

        let stage = ConfigStage::prepare(dir.path(), STAGE_SPEC).unwrap();
        std::fs::write(
            stage.stage_dir().join(CONFIG_FILE),
            r#"{"activeUID":"u1","userList":[{"userId":"u1","nickname":"A"}]}"#,
        )
        .unwrap();
        // External edit while login was in flight
        let external = r#"{"activeUID":"","maxUploadParallel":8,"userList":[]}"#;
        std::fs::write(&config_path, external).unwrap();

        let err = commit_stage(stage).unwrap_err();
        assert!(
            err.to_string().contains("changed during login"),
            "unexpected error: {err}"
        );
        assert_eq!(std::fs::read_to_string(&config_path).unwrap(), external);
    }

    #[tokio::test]
    async fn start_complete_and_cancel_login_lifecycle_with_fake_cli() {
        let dir = tempfile::tempdir().unwrap();
        let fake_src = dir.path().join("fake_aliyunpan.rs");
        let fake_bin = dir
            .path()
            .join(format!("fake_aliyunpan{}", std::env::consts::EXE_SUFFIX));
        let stage_record = dir.path().join("last_stage_dir.txt");
        let fail_sentinel = dir.path().join("force_fail");
        let src = format!(
            r##"
use std::env;
use std::fs;
use std::io::{{self, BufRead, Write}};
use std::path::PathBuf;

fn main() {{
    let args: Vec<String> = env::args().collect();
    if args.get(1).map(String::as_str) == Some("login") {{
        let cfg_dir = PathBuf::from(env::var("ALIYUNPAN_CONFIG_DIR").unwrap());
        let _ = fs::write({stage_record:?}, cfg_dir.to_string_lossy().as_bytes());
        println!("请在浏览器打开以下链接进行登录，链接有效时间为5分钟。");
        println!("https://openapi.alipan.com/oauth/authorize?client_id=test&redirect_uri=https%3A%2F%2Fapi.tickstep.com%2Fauth");
        print!("请在浏览器里面完成扫码登录，然后再按Enter键继续...");
        let _ = io::stdout().flush();
        let mut line = String::new();
        let _ = io::stdin().lock().read_line(&mut line);
        if PathBuf::from({fail_sentinel:?}).exists() {{
            println!("获取token失败: ticket expired");
            return;
        }}
        let cfg = r#"{{
            "configVer": "1.0",
            "activeUID": "user-42",
            "deviceId": "dev-42",
            "userList": [{{
                "userId": "user-42",
                "nickname": "Tester",
                "activeDriveId": "drive-file",
                "driveList": [
                    {{ "driveId": "drive-file", "driveName": "备份盘", "driveTag": "File" }},
                    {{ "driveId": "drive-res", "driveName": "资源库", "driveTag": "Resource" }}
                ]
            }}]
        }}"#;
        fs::write(cfg_dir.join("aliyunpan_config.json"), cfg).unwrap();
        println!("阿里云盘登录成功: Tester");
    }}
}}
"##,
            stage_record = stage_record.to_string_lossy(),
            fail_sentinel = fail_sentinel.to_string_lossy(),
        );
        std::fs::write(&fake_src, src).unwrap();
        let compile_src = fake_src.clone();
        let compile_bin = fake_bin.clone();
        let status = tokio::task::spawn_blocking(move || {
            std::process::Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
                .arg("--edition=2024")
                .arg(&compile_src)
                .arg("-o")
                .arg(&compile_bin)
                .status()
                .expect("compile fake_aliyunpan")
        })
        .await
        .unwrap();
        assert!(status.success());

        let config_dir = dir.path().join("cfg");
        std::fs::create_dir_all(&config_dir).unwrap();
        let cfg_str = config_dir.to_string_lossy().into_owned();
        let bin_str = fake_bin.to_string_lossy().into_owned();
        let last_stage_path = || PathBuf::from(std::fs::read_to_string(&stage_record).unwrap());

        // 1. Start + cancel releases lock, removes stage dir, and leaves config untouched.
        let started =
            start_login_with_timeouts(test_start_args(&bin_str, &cfg_str, Duration::from_secs(30)))
                .await
                .unwrap();
        assert!(started.auth_url.contains("oauth/authorize"));
        let cancel_stage = last_stage_path();
        assert!(cancel_stage.exists());
        // Concurrent login is rejected while the session holds `cli_lock`.
        let busy = start_login(&bin_str, Some(&cfg_str), &ProxyTarget::Direct).await;
        assert!(matches!(busy, Err(Error::Conflict(_))));
        assert!(cancel_login(&started.session_id).await);
        assert!(!config_dir.join(CONFIG_FILE).exists());
        assert!(!cancel_stage.exists(), "cancel must delete staging dir");

        // 2. Expired TTL automatically reaps the child, cleans up stage, and frees `cli_lock`.
        let expiring = start_login_with_timeouts(test_start_args(
            &bin_str,
            &cfg_str,
            Duration::from_millis(120),
        ))
        .await
        .unwrap();
        let ttl_stage = last_stage_path();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while cli_lock().try_lock().is_err() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "cli_lock was not released after session TTL expiry"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(matches!(
            complete_login(&expiring.session_id).await,
            Err(Error::NotFound { .. })
        ));
        assert!(!ttl_stage.exists(), "TTL expiry must delete staging dir");

        // 3. Failed login (no success marker) returns success=false without writing config.
        std::fs::write(&fail_sentinel, b"1").unwrap();
        let failing =
            start_login_with_timeouts(test_start_args(&bin_str, &cfg_str, Duration::from_secs(30)))
                .await
                .unwrap();
        let fail_stage = last_stage_path();
        let failed_outcome = complete_login(&failing.session_id).await.unwrap();
        assert!(!failed_outcome.success);
        assert!(failed_outcome.message.contains("ticket expired"));
        assert!(!config_dir.join(CONFIG_FILE).exists());
        assert!(!fail_stage.exists(), "failed login must delete staging dir");
        std::fs::remove_file(&fail_sentinel).unwrap();

        // 4. Start + complete persists the staged account atomically.
        let started =
            start_login_with_timeouts(test_start_args(&bin_str, &cfg_str, Duration::from_secs(30)))
                .await
                .unwrap();
        let ok_stage = last_stage_path();
        let outcome = complete_login(&started.session_id).await.unwrap();
        assert!(outcome.success, "expected success: {}", outcome.message);
        assert_eq!(outcome.user_id.as_deref(), Some("user-42"));
        assert_eq!(outcome.nickname.as_deref(), Some("Tester"));
        assert_eq!(outcome.active_drive_id.as_deref(), Some("drive-file"));
        assert_eq!(outcome.drives.len(), 2);
        assert!(config_dir.join(CONFIG_FILE).exists());
        assert!(
            !ok_stage.exists(),
            "completed login must delete staging dir"
        );
    }
}
