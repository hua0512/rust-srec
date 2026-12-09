//! Shared process-execution, security-isolation, and config-staging helpers
//! for external CLI tools (`BaiduPCS-Go`, `aliyunpan`).

#[cfg(windows)]
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use process_utils::{ContainedChild, ContainmentError, NoWindowExt};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use srec_core::domain::proxy::ProxyTarget;
use srec_core::{CoreError as Error, CoreResult as Result};

/// Captured output of a one-shot external CLI invocation.
#[derive(Debug)]
pub struct CliOutput {
    pub status: std::process::ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl CliOutput {
    /// Stdout followed by stderr, for marker searches that don't care which
    /// stream a message was printed on.
    pub fn combined(&self) -> String {
        combine_output(&self.stdout, &self.stderr)
    }
}

/// Join stdout and stderr with a single newline separator when stderr is
/// non-empty, for marker and error-detail extraction.
pub(crate) fn combine_output(stdout: &str, stderr: &str) -> String {
    let mut combined = stdout.to_owned();
    if !stderr.trim().is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(stderr);
    }
    combined
}

/// Resolve an external tool binary path: explicit (per-job or per-request)
/// value first, then `env_var`, then `default_binary`.
pub fn resolve_binary_path(explicit: Option<&str>, env_var: &str, default_binary: &str) -> String {
    if let Some(path) = explicit.map(str::trim).filter(|p| !p.is_empty()) {
        return path.to_string();
    }
    std::env::var(env_var)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default_binary.to_string())
}

const CAPTURE_OUTPUT_LIMIT: usize = 4 * 1024 * 1024;
const CAPTURE_TERMINATE_GRACE: Duration = Duration::from_secs(5);
const CAPTURE_PIPE_DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Typed outcome when a short-lived contained CLI capture fails.
#[derive(Debug)]
pub(crate) enum CaptureError {
    /// Executable could not be located (`io::ErrorKind::NotFound`).
    BinaryNotFound(String),
    /// Capture was stopped because the caller's cancellation token triggered.
    Cancelled,
    /// Any other spawn, timeout, or wait failure.
    Failed(Error),
}

impl CaptureError {
    pub(crate) fn into_core_error(self, tool_label: &str) -> Error {
        match self {
            Self::BinaryNotFound(msg) => Error::Other(msg),
            Self::Cancelled => Error::Other(format!("{tool_label} command cancelled")),
            Self::Failed(err) => err,
        }
    }
}

/// Run a short-lived CLI command to completion inside a [`ContainedChild`] so
/// timeouts and cancellations reap the entire process tree cleanly.
pub async fn run_capture(
    command: Command,
    stdin_input: Option<&[u8]>,
    timeout: Duration,
    tool_label: &str,
) -> Result<CliOutput> {
    run_contained_capture(command, stdin_input, timeout, tool_label, None, |_| {}).await
}

/// Run a short-lived CLI command inside a [`ContainedChild`] with concurrent
/// bounded stdout/stderr draining, explicit cancellation handling, and a
/// callback invoked if process-tree termination cannot be confirmed.
pub(crate) async fn run_contained_capture(
    command: Command,
    stdin_input: Option<&[u8]>,
    timeout: Duration,
    tool_label: &str,
    cancel: Option<&CancellationToken>,
    on_unconfirmed_cleanup: impl FnOnce(ContainmentError),
) -> Result<CliOutput> {
    run_contained_capture_typed(
        command,
        stdin_input,
        timeout,
        tool_label,
        cancel,
        on_unconfirmed_cleanup,
    )
    .await
    .map_err(|err| err.into_core_error(tool_label))
}

/// [`run_contained_capture`] returning a typed [`CaptureError`] so callers can
/// distinguish a missing binary or cancellation from per-file probe failures.
pub(crate) async fn run_contained_capture_typed(
    mut command: Command,
    stdin_input: Option<&[u8]>,
    timeout: Duration,
    tool_label: &str,
    cancel: Option<&CancellationToken>,
    on_unconfirmed_cleanup: impl FnOnce(ContainmentError),
) -> std::result::Result<CliOutput, CaptureError> {
    command.no_window();
    command.stdin(if stdin_input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    process_utils::use_system_thp(&mut command);

    let mut child = ContainedChild::spawn(&mut command).map_err(|e| match &e {
        ContainmentError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound => {
            CaptureError::BinaryNotFound(format!("Failed to spawn {tool_label}: {e}"))
        }
        _ => CaptureError::Failed(Error::Other(format!("Failed to spawn {tool_label}: {e}"))),
    })?;

    let stdout_label = tool_label.to_owned();
    let stdout_task = child.take_stdout().map(|stdout| {
        tokio::spawn(
            async move { drain_bounded(stdout, CAPTURE_OUTPUT_LIMIT, &stdout_label).await },
        )
    });
    let stderr_label = tool_label.to_owned();
    let stderr_task = child.take_stderr().map(|stderr| {
        tokio::spawn(
            async move { drain_bounded(stderr, CAPTURE_OUTPUT_LIMIT, &stderr_label).await },
        )
    });

    if let Some(bytes) = stdin_input
        && let Some(mut stdin) = child.take_stdin()
    {
        let _ = stdin.write_all(bytes).await;
        let _ = stdin.shutdown().await;
    }

    let deadline = Instant::now() + timeout;
    let cancelled = async {
        match cancel {
            Some(token) => token.cancelled().await,
            None => std::future::pending::<()>().await,
        }
    };

    enum Outcome {
        Exited(std::result::Result<std::process::ExitStatus, ContainmentError>),
        TimedOut,
        Cancelled,
    }

    let outcome = tokio::select! {
        wait_res = child.wait() => Outcome::Exited(wait_res),
        _ = tokio::time::sleep_until(deadline) => Outcome::TimedOut,
        _ = cancelled => Outcome::Cancelled,
    };

    let status = match outcome {
        Outcome::Exited(Ok(status)) => status,
        Outcome::Exited(Err(e)) => {
            if let Err(err) = child
                .terminate_tree_until(Instant::now() + CAPTURE_TERMINATE_GRACE)
                .await
            {
                on_unconfirmed_cleanup(err);
            }
            abort_capture_readers(stdout_task, stderr_task);
            return Err(CaptureError::Failed(Error::Other(format!(
                "Failed to wait for {tool_label}: {e}"
            ))));
        }
        Outcome::TimedOut => {
            if let Err(err) = child
                .terminate_tree_until(Instant::now() + CAPTURE_TERMINATE_GRACE)
                .await
            {
                on_unconfirmed_cleanup(err);
            }
            abort_capture_readers(stdout_task, stderr_task);
            return Err(CaptureError::Failed(Error::Other(format!(
                "{tool_label} did not finish within {}s",
                timeout.as_secs()
            ))));
        }
        Outcome::Cancelled => {
            if let Err(err) = child
                .terminate_tree_until(Instant::now() + CAPTURE_TERMINATE_GRACE)
                .await
            {
                on_unconfirmed_cleanup(err);
            }
            abort_capture_readers(stdout_task, stderr_task);
            return Err(CaptureError::Cancelled);
        }
    };

    let mut on_unconfirmed = Some(on_unconfirmed_cleanup);
    let stdout = collect_capture_reader(stdout_task, &mut child, &mut on_unconfirmed).await;
    let stderr = collect_capture_reader(stderr_task, &mut child, &mut on_unconfirmed).await;

    Ok(CliOutput {
        status,
        stdout,
        stderr,
    })
}

fn abort_capture_readers(
    stdout_task: Option<tokio::task::JoinHandle<io::Result<String>>>,
    stderr_task: Option<tokio::task::JoinHandle<io::Result<String>>>,
) {
    if let Some(task) = stdout_task {
        task.abort();
    }
    if let Some(task) = stderr_task {
        task.abort();
    }
}

async fn collect_capture_reader<F: FnOnce(ContainmentError)>(
    task: Option<tokio::task::JoinHandle<io::Result<String>>>,
    child: &mut ContainedChild,
    on_unconfirmed_cleanup: &mut Option<F>,
) -> String {
    let Some(mut task) = task else {
        return String::new();
    };
    match tokio::time::timeout(CAPTURE_PIPE_DRAIN_GRACE, &mut task).await {
        Ok(Ok(Ok(text))) => text,
        Ok(Ok(Err(_))) | Ok(Err(_)) => String::new(),
        Err(_) => {
            if let Err(err) = child
                .terminate_tree_until(Instant::now() + CAPTURE_TERMINATE_GRACE)
                .await
                && let Some(callback) = on_unconfirmed_cleanup.take()
            {
                callback(err);
            }
            task.abort();
            String::new()
        }
    }
}

/// Drain an async output stream up to `limit` bytes. Returns `Ok(None)` when
/// the stream exceeds `limit`, discarding the buffered prefix (so a secret cut
/// in half cannot evade full-value redaction) while still draining to EOF.
pub(crate) async fn drain_bounded_raw(
    mut reader: impl AsyncRead + Unpin,
    limit: usize,
) -> io::Result<Option<String>> {
    let mut output = Vec::new();
    let mut truncated = false;
    let mut buffer = [0_u8; 8192];
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            return Ok((!truncated).then(|| String::from_utf8_lossy(&output).into_owned()));
        }
        if count > limit.saturating_sub(output.len()) {
            truncated = true;
            output.clear();
        }
        if !truncated {
            output.extend_from_slice(&buffer[..count]);
        }
    }
}

/// Drain an async output stream up to `limit` bytes, returning a placeholder
/// notice if the stream exceeded `limit`.
pub(crate) async fn drain_bounded(
    reader: impl AsyncRead + Unpin,
    limit: usize,
    tool_label: &str,
) -> io::Result<String> {
    Ok(drain_bounded_raw(reader, limit).await?.unwrap_or_else(|| {
        format!("{tool_label} output exceeded the capture limit and was omitted")
    }))
}

/// Storage quota parsed from a netdisk CLI `quota` command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quota {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

/// Parse a single-line `quota` output carrying `total_label` and `used_label`
/// followed by comma-delimited [`parse_size`] values.
pub(crate) fn parse_labeled_quota(
    output: &str,
    total_label: &str,
    used_label: &str,
) -> Option<Quota> {
    for line in output.lines() {
        let Some(total_bytes) = line
            .split(total_label)
            .nth(1)
            .and_then(|part| part.split(',').next())
            .and_then(parse_size)
        else {
            continue;
        };
        let Some(used_bytes) = line
            .split(used_label)
            .nth(1)
            .and_then(|part| part.split(',').next())
            .and_then(parse_size)
        else {
            continue;
        };
        return Some(Quota {
            used_bytes,
            total_bytes,
        });
    }
    None
}

/// Parse `VAR_NAME="value"` (or unquoted `VAR_NAME=value` when `require_quotes`
/// is `false`) from a CLI's `env` output.
pub(crate) fn parse_env_var_line<'a>(
    output: &'a str,
    var_name: &str,
    require_quotes: bool,
) -> Option<&'a str> {
    let prefix = format!("{var_name}=");
    output.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(&prefix)?;
        let value = if require_quotes {
            rest.strip_prefix('"')?.strip_suffix('"')?
        } else {
            rest.strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(rest)
                .trim()
        };
        (!value.is_empty()).then_some(value)
    })
}

/// Resolve `raw_dir` directly if absolute, or relative to `binary`'s canonical
/// executable directory (matching how Go netdisk CLIs interpret relative config
/// directories).
pub(crate) fn resolve_relative_to_binary(
    binary: &str,
    raw_dir: &str,
    tool_label: &str,
) -> Result<PathBuf> {
    let path = PathBuf::from(raw_dir);
    if path.is_absolute() {
        return Ok(path);
    }
    let exe = resolve_executable(binary, tool_label)?;
    let parent = exe
        .parent()
        .ok_or_else(|| Error::Other(format!("{tool_label} executable directory unavailable")))?;
    Ok(parent.join(path))
}

/// Parse a size in Go `converter.ConvertFileSize` format: an integer byte
/// count (`123B`) or a decimal with a binary-multiple unit and no space
/// (`1.234567GB`, `2.00TB`).
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let unit_start = s.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let (number, unit) = s.split_at(unit_start);
    let value: f64 = number.parse().ok()?;
    let multiplier: f64 = match unit.trim().to_ascii_uppercase().as_str() {
        "B" => 1.0,
        "KB" | "KIB" => 1024.0,
        "MB" | "MIB" => 1024f64.powi(2),
        "GB" | "GIB" => 1024f64.powi(3),
        "TB" | "TIB" => 1024f64.powi(4),
        "PB" | "PIB" => 1024f64.powi(5),
        _ => return None,
    };
    Some((value * multiplier).max(0.0) as u64)
}

/// Refuse to start a tool on `proxy` while its own JSON config at `config_path`
/// sets a non-empty `"proxy"` field that takes precedence over environment
/// proxy variables. The `System` route leaves the tool's own settings alone.
/// A missing or unreadable config file sets no proxy.
pub(crate) fn reject_json_proxy(
    config_path: &Path,
    proxy: &ProxyTarget,
    tool_label: &str,
) -> Result<()> {
    if *proxy == ProxyTarget::System {
        return Ok(());
    }
    let own_proxy = std::fs::read(config_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|config| {
            config
                .get("proxy")
                .and_then(Value::as_str)
                .map(|proxy| !proxy.trim().is_empty())
        })
        .unwrap_or(false);
    if own_proxy {
        return Err(Error::validation(format!(
            "{tool_label}'s own proxy setting in {} takes precedence over the proxy route; clear it there, or choose System proxy for this route",
            config_path.display()
        )));
    }
    Ok(())
}

/// Resolve a binary name or path to its canonical executable file path, for
/// tools that resolve relative config directories against the executable's
/// directory (including symlinks) rather than the current working directory.
pub(crate) fn resolve_executable(binary: &str, tool_label: &str) -> Result<PathBuf> {
    let path = Path::new(binary);
    let candidates = if path.components().count() > 1 || path.is_absolute() {
        vec![path.to_path_buf()]
    } else {
        let mut directories = Vec::new();
        #[cfg(windows)]
        directories
            .push(std::env::current_dir().map_err(|error| {
                Error::Other(format!("Current directory unavailable: {error}"))
            })?);
        directories.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        directories
            .into_iter()
            .map(|directory| directory.join(path))
            .collect()
    };
    for candidate in candidates {
        let alternatives = vec![candidate.clone()];
        #[cfg(windows)]
        let alternatives = {
            let mut alternatives = alternatives;
            if candidate.extension().is_none() {
                alternatives.push(candidate.with_extension("exe"));
            }
            alternatives
        };
        for candidate in alternatives {
            if candidate.is_file() {
                return std::fs::canonicalize(&candidate).map_err(|error| {
                    Error::io_path("resolving CLI executable", &candidate, error)
                });
            }
        }
    }
    Err(Error::Other(format!(
        "Cannot resolve {tool_label} executable for its relative config directory"
    )))
}

/// Atomically replace `target` with pretty-printed JSON `value` protected by
/// owner-only permissions, staging the replacement inside an atomically
/// private sibling directory so no other user can pre-open its handle before
/// its ACL is protected.
pub(crate) fn write_private_json_atomic(
    target: &Path,
    value: &Value,
    temp_prefix: &str,
    tool_label: &str,
) -> Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| Error::validation(format!("{tool_label} config parent is missing")))?;
    if !parent.exists() {
        std::fs::create_dir_all(parent)
            .map_err(|error| Error::io_path("creating tool config directory", parent, error))?;
    }
    let replacement_dir = PrivateDirectory::new_in(parent, temp_prefix).map_err(|error| {
        Error::io_path("creating private tool replacement directory", parent, error)
    })?;
    let mut file = tempfile::NamedTempFile::new_in(replacement_dir.path()).map_err(|error| {
        Error::io_path(
            "creating tool config replacement",
            replacement_dir.path(),
            error,
        )
    })?;
    make_private(file.path(), false).map_err(|error| {
        Error::io_path("protecting tool config replacement", file.path(), error)
    })?;
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| {
        Error::Other(format!(
            "Could not serialize {tool_label} account config: {error}"
        ))
    })?;
    file.write_all(&bytes)
        .map_err(|error| Error::io_path("writing tool account config", file.path(), error))?;
    file.as_file()
        .sync_all()
        .map_err(|error| Error::io_path("syncing tool account config", file.path(), error))?;
    file.persist(target)
        .map_err(|error| Error::io_path("replacing tool account config", target, error.error))?;
    Ok(())
}

/// Parameters defining how a tool's config file is privately staged and merged
/// during an account-mutating CLI login.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StageSpec {
    pub config_file: &'static str,
    pub history_file: &'static str,
    pub temp_prefix: &'static str,
    pub tool_label: &'static str,
    /// When `true` and the target config file does not exist yet, seed the
    /// staging copy with `{}` (expected by BaiduPCS-Go); when `false`, leave
    /// the staging copy absent so the CLI initializes default fields itself.
    pub seed_empty_object: bool,
}

/// Isolated private staging directory holding a copy of a tool's JSON config
/// with its command-history file blocked by a directory entry. On [`Self::commit`],
/// the staged login result is merged into the original JSON and written
/// atomically only if the target file has not changed concurrently.
pub(crate) struct ConfigStage {
    spec: StageSpec,
    directory: PrivateDirectory,
    target: PathBuf,
    original: Vec<u8>,
    existed: bool,
}

impl ConfigStage {
    pub(crate) fn prepare(directory: &Path, spec: StageSpec) -> Result<Self> {
        let label = spec.tool_label;
        let target = directory.join(spec.config_file);
        let target = if target.exists() {
            std::fs::canonicalize(&target)
                .map_err(|error| Error::io_path("resolving tool config", &target, error))?
        } else {
            target
        };
        let (original, existed) = match std::fs::read(&target) {
            Ok(bytes) => (bytes, true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (
                if spec.seed_empty_object {
                    b"{}".to_vec()
                } else {
                    Vec::new()
                },
                false,
            ),
            Err(error) => return Err(Error::io_path("reading tool config", &target, error)),
        };
        if existed || spec.seed_empty_object {
            let value: Value = serde_json::from_slice(&original)
                .map_err(|_| Error::validation(format!("{label} config is not valid JSON")))?;
            if !value.is_object() {
                return Err(Error::validation(format!(
                    "{label} config must be a JSON object"
                )));
            }
        }
        let stage_dir =
            PrivateDirectory::new_in(&std::env::temp_dir(), spec.temp_prefix).map_err(|error| {
                Error::Other(format!(
                    "Could not create private {label} staging directory: {error}"
                ))
            })?;
        if existed || spec.seed_empty_object {
            let config = stage_dir.path().join(spec.config_file);
            std::fs::write(&config, &original)
                .map_err(|error| Error::io_path("staging tool config", &config, error))?;
            make_private(&config, false)
                .map_err(|error| Error::io_path("protecting staged tool config", &config, error))?;
        }
        // OpenFile(O_RDWR|O_CREATE) rejects a directory on both supported platforms,
        // preventing the CLI's liner/readline layer from writing command history.
        let history = stage_dir.path().join(spec.history_file);
        std::fs::create_dir(&history)
            .map_err(|error| Error::io_path("blocking tool command history", &history, error))?;
        Ok(Self {
            spec,
            directory: stage_dir,
            target,
            original,
            existed,
        })
    }

    pub(crate) fn stage_dir(&self) -> &Path {
        self.directory.path()
    }

    pub(crate) fn keep_dir(self) -> PathBuf {
        self.directory.keep()
    }

    pub(crate) fn commit(
        self,
        merge: impl FnOnce(Option<&mut Value>, Value) -> Result<Value>,
    ) -> Result<()> {
        let label = self.spec.tool_label;
        let staged_path = self.directory.path().join(self.spec.config_file);
        let bytes = std::fs::read(&staged_path)
            .map_err(|error| Error::io_path("reading tool login result", &staged_path, error))?;
        let staged: Value = serde_json::from_slice(&bytes)
            .map_err(|_| Error::validation(format!("Unsupported {label} login result config")))?;

        let merged = if self.existed || self.spec.seed_empty_object {
            let mut original: Value = serde_json::from_slice(&self.original).map_err(|_| {
                Error::validation(format!("{label} original config is not valid JSON"))
            })?;
            merge(Some(&mut original), staged)?
        } else {
            merge(None, staged)?
        };

        let current = match std::fs::read(&self.target) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound && !self.existed => {
                if self.spec.seed_empty_object {
                    b"{}".to_vec()
                } else {
                    Vec::new()
                }
            }
            Err(error) => {
                return Err(Error::io_path(
                    "checking tool config before commit",
                    &self.target,
                    error,
                ));
            }
        };
        if current != self.original {
            return Err(Error::validation(format!(
                "{label} config changed during login; retry after other CLI operations finish"
            )));
        }

        write_private_json_atomic(&self.target, &merged, self.spec.temp_prefix, label)
    }
}

/// Owner-only temporary directory removed automatically on drop unless
/// explicitly retained with [`Self::keep`].
pub(crate) struct PrivateDirectory {
    path: PathBuf,
    retained: bool,
}

impl PrivateDirectory {
    pub(crate) fn new_in(parent: &Path, prefix: &str) -> io::Result<Self> {
        let path = parent.join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        create_private_directory(&path)?;
        Ok(Self {
            path,
            retained: false,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn keep(mut self) -> PathBuf {
        self.retained = true;
        self.path.clone()
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        if !self.retained
            && let Err(error) = std::fs::remove_dir_all(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(
                path = %self.path.display(),
                %error,
                "Could not remove private tool staging directory"
            );
        }
    }
}

#[cfg(unix)]
pub(crate) fn make_private(path: &Path, directory: bool) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        path,
        std::fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 }),
    )
}

#[cfg(windows)]
pub(crate) fn make_private(path: &Path, directory: bool) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::{
        DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SetFileSecurityW,
    };
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    with_private_descriptor(directory, |descriptor| {
        // SAFETY: The path is NUL-terminated; the descriptor outlives this call.
        if unsafe {
            SetFileSecurityW(
                path.as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor,
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    })
}

#[cfg(windows)]
fn with_private_descriptor<T>(
    directory: bool,
    apply: impl FnOnce(windows_sys::Win32::Security::PSECURITY_DESCRIPTOR) -> io::Result<T>,
) -> io::Result<T> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    let sddl = if directory {
        "D:P(A;OICI;FA;;;OW)"
    } else {
        "D:P(A;;FA;;;OW)"
    };
    let sddl: Vec<u16> = OsString::from(sddl).encode_wide().chain(Some(0)).collect();
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: The string is NUL-terminated and Windows initializes descriptor.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let result = apply(descriptor);
    // SAFETY: The descriptor was allocated by the conversion API and is released once.
    unsafe {
        LocalFree(descriptor);
    }
    result
}

#[cfg(unix)]
fn create_private_directory(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(windows)]
fn create_private_directory(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    with_private_descriptor(true, |descriptor| {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(std::mem::size_of::<SECURITY_ATTRIBUTES>())
                .map_err(io::Error::other)?,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        // SAFETY: All pointers remain valid for the call. The protected owner-only
        // DACL applies at creation, so no permissive inherited-ACL window exists.
        if unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    })
}
