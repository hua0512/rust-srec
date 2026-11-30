//! BaiduPCS-Go's no-argument REPL accepts commands on stdin, but normally writes
//! every command to history. Stage its standard config privately and block that
//! history path; import only the successful account after the child is reaped.
//!
//! Protocol: qjfoidnh/BaiduPCS-Go v4.0.1 main.go, pcsliner/args/args.go,
//! pcsliner/linehistory.go and internal/pcsconfig/pcsconfig.go.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use process_utils::{ContainedChild, NoWindowExt};
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::sync::{OwnedRwLockWriteGuard, oneshot};
use tokio::time::Instant;

use super::{
    CONFIG_DIR_ENV, CliOutput, LOGIN_SUCCESS_MARKER, LoginMaterial, LoginOutcome, base_command,
    tool_command,
};
use crate::tool_support::{
    ConfigStage, StageSpec, drain_bounded, parse_env_var_line, reject_json_proxy,
    resolve_relative_to_binary,
};
use srec_core::domain::proxy::{OutputScrubber, ProxyTarget, set_tool_environment};
use srec_core::utils::text::scrub;
use srec_core::{CoreError as Error, CoreResult as Result};

const CONFIG_FILE: &str = "pcs_config.json";
const HISTORY_FILE: &str = "pcs_command_history.txt";
const OUTPUT_LIMIT: usize = 1024 * 1024;
const STAGE_SPEC: StageSpec = StageSpec {
    config_file: CONFIG_FILE,
    history_file: HISTORY_FILE,
    temp_prefix: "rust-srec-baidupcs-login",
    tool_label: "BaiduPCS-Go",
    seed_empty_object: true,
};
// Losing proof of child termination must not reopen account operations. A backend
// restart is the explicit recovery boundary for this otherwise unreachable latch.
static UNCONFIRMED_CLEANUP_LEASE: OnceLock<Arc<OwnedRwLockWriteGuard<()>>> = OnceLock::new();

pub(super) async fn run(
    binary: &str,
    config_dir: Option<&str>,
    proxy: &ProxyTarget,
    material: &LoginMaterial,
    timeout: Duration,
    lease: Arc<OwnedRwLockWriteGuard<()>>,
) -> Result<LoginOutcome> {
    let input = material.login_input()?;
    let binary = binary.to_owned();
    let config_dir = config_dir.map(str::to_owned);
    let proxy = proxy.clone();
    let material = material.clone();
    let (mut response, receiver) = oneshot::channel();
    let deadline = Instant::now() + timeout;
    // The cleanup task retains both the private directory and the account lock.
    // Dropping the request closes its receiver, which cancels/reaps the child.
    tokio::spawn(async move {
        let _lease = lease;
        let mut cleanup_uncertain = false;
        let result = perform(
            &binary,
            config_dir.as_deref(),
            &proxy,
            &input,
            deadline,
            &mut response,
            &mut cleanup_uncertain,
        )
        .await;
        if cleanup_uncertain {
            retain_cleanup_lease(&UNCONFIRMED_CLEANUP_LEASE, _lease.clone());
            tracing::error!(
                "BaiduPCS-Go account access remains locked after unconfirmed child cleanup; backend restart is required"
            );
        }
        let mut secrets: Vec<String> = material.secrets().into_iter().map(str::to_owned).collect();
        if let Some(cookies) = material.cookies.as_deref() {
            secrets.extend(
                cookies
                    .split(';')
                    .filter_map(|cookie| {
                        cookie
                            .split_once('=')
                            .map(|(_, value)| value.trim().to_owned())
                    })
                    .filter(|value| !value.is_empty()),
            );
        }
        secrets.extend(
            OutputScrubber::for_target(&proxy)
                .secrets()
                .map(str::to_owned),
        );
        let escaped: Vec<_> = secrets
            .iter()
            .map(|secret| secret.replace('\\', "\\\\").replace('"', "\\\""))
            .collect();
        secrets.extend(escaped);
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        let secrets: Vec<_> = secrets.iter().map(String::as_str).collect();
        let result = result
            .map(|mut outcome| {
                outcome.message = scrub(&outcome.message, &secrets);
                outcome
            })
            .map_err(|error| Error::Other(scrub(&error.to_string(), &secrets)));
        // A closed receiver means its request was cancelled; cleanup is already complete.
        if response.send(result).is_err() {
            tracing::debug!("BaiduPCS-Go login request ended before cleanup completed");
        }
    });
    // Filesystem calls may remain blocked in the OS. Bound the caller without
    // pretending those calls were cancelled; the cleanup owner keeps its lease.
    tokio::time::timeout_at(deadline + Duration::from_secs(5), receiver)
        .await
        .map_err(|_| {
            Error::Other(
                "BaiduPCS-Go login timed out; account cleanup may still be running".to_owned(),
            )
        })?
        .map_err(|error| Error::Other(format!("BaiduPCS-Go login task failed: {error}")))?
}

fn retain_cleanup_lease(
    slot: &OnceLock<Arc<OwnedRwLockWriteGuard<()>>>,
    lease: Arc<OwnedRwLockWriteGuard<()>>,
) {
    if slot.set(lease).is_err() {
        tracing::debug!("BaiduPCS-Go account cleanup lock was already retained");
    }
}

async fn perform(
    binary: &str,
    config_dir: Option<&str>,
    proxy: &ProxyTarget,
    input: &[u8],
    deadline: Instant,
    response: &mut oneshot::Sender<Result<LoginOutcome>>,
    preserve_stage: &mut bool,
) -> Result<LoginOutcome> {
    let mut probe = base_command(binary, config_dir);
    probe.arg("env");
    let output = capture(probe, &[], deadline, response, preserve_stage).await?;
    let target_dir = config_directory_from(binary, output).await?;
    let proxy_for_check = proxy.clone();
    let staged = tokio::task::spawn_blocking(move || {
        reject_own_proxy(&target_dir, &proxy_for_check)?;
        ConfigStage::prepare(&target_dir, STAGE_SPEC)
    })
    .await
    .map_err(|error| Error::Other(format!("BaiduPCS-Go staging task failed: {error}")))??;
    let mut command = tool_command(binary, None);
    command.env(CONFIG_DIR_ENV, staged.stage_dir());
    set_tool_environment(&mut command, proxy, "BaiduPCS-Go")?;
    let result = capture(command, input, deadline, response, preserve_stage).await;
    if *preserve_stage {
        let path = staged.keep_dir();
        tracing::error!(path = %path.display(), "Retained private BaiduPCS-Go staging directory because child cleanup was not confirmed");
        return result.map(|_| LoginOutcome {
            success: false,
            message: "BaiduPCS-Go child cleanup was not confirmed".to_owned(),
        });
    }
    let output = result?;
    let message = output.combined();
    if !output.status.success() || !has_success_line(&message) {
        return Ok(LoginOutcome {
            success: false,
            message,
        });
    }
    if response.is_closed() {
        return Err(Error::Other(
            "BaiduPCS-Go login request was cancelled".to_owned(),
        ));
    }
    tokio::task::spawn_blocking(move || commit_stage(staged))
        .await
        .map_err(|error| {
            Error::Other(format!("BaiduPCS-Go account commit task failed: {error}"))
        })??;
    Ok(LoginOutcome {
        success: true,
        message,
    })
}

fn has_success_line(output: &str) -> bool {
    output.lines().any(|line| {
        let line = line.trim();
        let line = line
            .strip_prefix("BaiduPCS-Go > ")
            .or_else(|| {
                line.strip_prefix("BaiduPCS-Go:")
                    .and_then(|prompt| prompt.rsplit_once("$ ").map(|(_, rest)| rest))
            })
            .unwrap_or(line);
        line.strip_prefix(LOGIN_SUCCESS_MARKER)
            .is_some_and(|rest| rest.starts_with(':'))
    })
}

async fn capture(
    mut command: tokio::process::Command,
    input: &[u8],
    deadline: Instant,
    response: &mut oneshot::Sender<Result<LoginOutcome>>,
    preserve_stage: &mut bool,
) -> Result<CliOutput> {
    if response.is_closed() || Instant::now() >= deadline {
        return Err(Error::Other(
            "BaiduPCS-Go login cancelled or timed out".to_owned(),
        ));
    }
    command.no_window();
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process_utils::use_system_thp(&mut command);
    let mut child = ContainedChild::spawn(&mut command)
        .map_err(|error| Error::Other(format!("Failed to spawn BaiduPCS-Go: {error}")))?;
    let mut stdin = child
        .take_stdin()
        .ok_or_else(|| Error::Other("Missing BaiduPCS-Go stdin pipe".to_owned()))?;
    let stdout = child
        .take_stdout()
        .ok_or_else(|| Error::Other("Missing BaiduPCS-Go stdout pipe".to_owned()))?;
    let stderr = child
        .take_stderr()
        .ok_or_else(|| Error::Other("Missing BaiduPCS-Go stderr pipe".to_owned()))?;
    let operation = async {
        let write = async move {
            // Unsupported binaries may exit before reading. Their status/output still
            // determines failure, but other write errors are reported explicitly.
            if let Err(error) = stdin.write_all(input).await
                && error.kind() != io::ErrorKind::BrokenPipe
            {
                return Err(error);
            }
            if let Err(error) = stdin.shutdown().await
                && error.kind() != io::ErrorKind::BrokenPipe
            {
                return Err(error);
            }
            // Deliver EOF before waiting for the child and its output pipes.
            drop(stdin);
            Ok(())
        };
        let (write, stdout, stderr, status) = tokio::join!(
            write,
            drain_bounded(stdout, OUTPUT_LIMIT, "BaiduPCS-Go"),
            drain_bounded(stderr, OUTPUT_LIMIT, "BaiduPCS-Go"),
            child.wait(),
        );
        write.map_err(|error| Error::Other(format!("BaiduPCS-Go input failed: {error}")))?;
        Ok(CliOutput {
            status: status
                .map_err(|error| Error::Other(format!("BaiduPCS-Go wait failed: {error}")))?,
            stdout: stdout
                .map_err(|error| Error::Other(format!("BaiduPCS-Go stdout failed: {error}")))?,
            stderr: stderr
                .map_err(|error| Error::Other(format!("BaiduPCS-Go stderr failed: {error}")))?,
        })
    };
    let result = tokio::select! {
        biased;
        _ = response.closed() => Err(Error::Other("BaiduPCS-Go login request was cancelled".to_owned())),
        _ = tokio::time::sleep_until(deadline) => Err(Error::Other("BaiduPCS-Go login timed out".to_owned())),
        result = operation => result,
    };
    if result.is_err()
        && let Err(error) = child
            .terminate_tree_until(Instant::now() + Duration::from_secs(5))
            .await
    {
        *preserve_stage = true;
        return Err(Error::Other(format!(
            "BaiduPCS-Go child cleanup could not be confirmed: {error}"
        )));
    }
    result
}

/// The config directory a `BaiduPCS-Go env` run reported.
pub(super) async fn config_directory_from(binary: &str, output: CliOutput) -> Result<PathBuf> {
    if !output.status.success() {
        return Err(Error::Other(
            "BaiduPCS-Go could not report its config directory".to_owned(),
        ));
    }
    let binary = binary.to_owned();
    tokio::task::spawn_blocking(move || config_directory(&binary, &output.stdout))
        .await
        .map_err(|error| {
            Error::Other(format!(
                "BaiduPCS-Go config resolution task failed: {error}"
            ))
        })?
}

/// Refuses to start BaiduPCS-Go on `proxy` while the config in `directory`
/// sets a proxy of its own: BaiduPCS-Go prefers that one over the
/// environment. The System proxy route leaves the tool's settings to it.
/// A config that cannot be read sets none.
pub(super) fn reject_own_proxy(directory: &Path, proxy: &ProxyTarget) -> Result<()> {
    reject_json_proxy(&directory.join(CONFIG_FILE), proxy, "BaiduPCS-Go")
}

fn config_directory(binary: &str, output: &str) -> Result<PathBuf> {
    let directory = parse_env_var_line(output, CONFIG_DIR_ENV, true).ok_or_else(|| {
        Error::Other("Unsupported BaiduPCS-Go env response: config directory missing".to_owned())
    })?;
    // Upstream resolves relative config overrides against the real executable's
    // directory, including symlinks, rather than the recorder's working directory.
    resolve_relative_to_binary(binary, directory, "BaiduPCS-Go")
}

fn commit_stage(stage: ConfigStage) -> Result<()> {
    stage.commit(|original, staged| {
        let mut original = original
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default()));
        merge_account(&mut original, &staged)?;
        Ok(original)
    })
}

fn merge_account(original: &mut Value, staged: &Value) -> Result<()> {
    let uid = staged
        .get("baidu_active_uid")
        .and_then(Value::as_u64)
        .filter(|uid| *uid != 0)
        .ok_or_else(|| Error::validation("BaiduPCS-Go login did not persist an active account"))?;
    let account = staged
        .get("baidu_user_list")
        .and_then(Value::as_array)
        .and_then(|users| {
            users
                .iter()
                .find(|user| user.get("uid").and_then(Value::as_u64) == Some(uid))
        })
        .ok_or_else(|| {
            Error::validation("BaiduPCS-Go login did not persist the active account details")
        })?
        .clone();
    let object = original
        .as_object_mut()
        .ok_or_else(|| Error::validation("BaiduPCS-Go config must be a JSON object"))?;
    let users = object
        .entry("baidu_user_list")
        .or_insert_with(|| Value::Array(Vec::new()));
    if users.is_null() {
        *users = Value::Array(Vec::new());
    }
    let users = users
        .as_array_mut()
        .ok_or_else(|| Error::validation("Unsupported BaiduPCS-Go account-list config"))?;
    if let Some(existing) = users
        .iter_mut()
        .find(|user| user.get("uid").and_then(Value::as_u64) == Some(uid))
    {
        *existing = account;
    } else {
        users.push(account);
    }
    object.insert("baidu_active_uid".to_owned(), Value::from(uid));
    Ok(())
}

#[cfg(test)]
mod tests;
