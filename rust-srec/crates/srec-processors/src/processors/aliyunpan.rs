//! `tickstep/aliyunpan` processor for Aliyun Drive uploads.
//!
//! Shells out to the `aliyunpan` CLI (`upload [flags...] <local>... <remote-dir>`).
//! Like BaiduPCS-Go, `aliyunpan upload` exits 0 even when individual files fail
//! (and panics with a non-zero exit when logged out), so per-file statuses are
//! resolved from the CLI's marker lines through [`super::netdisk_driver`], and
//! active account state is verified under [`crate::aliyunpan::cli_lock`] before
//! spawning uploads.

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use super::netdisk_driver::{
    ChunkReport, ChunkRequest, NetdiskCliBackend, NetdiskUploadBackend, plan_cli_chunks,
    run_cli_chunk, run_netdisk_upload,
};
use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
    TimeAnchor, UploadAccount,
};
use super::upload_fs::{UPLOAD_ARGS_BUDGET, normalize_remote_path};
use super::upload_runner::{
    NetdiskCliDialect, UploadTracker, detect_aliyunpan_auth_error, run_netdisk_with_logs,
};
use super::utils::CommandOutput;
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileFlow, Needs, ProcessorContract, Produces, ProgressKind, StepDestination, Tool,
};
use srec_core::domain::proxy::{
    OutputScrubber, ProxyRoute, ProxyRouteResolver, ProxyTarget, upload_target,
};

/// Upstream `tickstep/aliyunpan` accepts `-p` values in `1..=20`.
const MAX_PARALLEL: u32 = 20;

/// Same-name conflict policy for `aliyunpan upload`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AliyunPanPolicy {
    /// Skip files when a file with the same name already exists (`-skip`).
    #[default]
    Skip,
    /// Overwrite existing files with the same name (`-ow`).
    Overwrite,
    /// Upload alongside existing files using Aliyun Drive's auto-rename
    /// behavior (neither `-skip` nor `-ow`).
    AutoRename,
}

impl AliyunPanPolicy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::Overwrite => "overwrite",
            Self::AutoRename => "auto_rename",
        }
    }
}

/// Target Aliyun Drive space for `aliyunpan upload`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AliyunPanDrive {
    /// Use the active drive currently selected in the `aliyunpan` account.
    #[default]
    Default,
    /// Backup drive (`driveTag: "File"` in `aliyunpan_config.json`).
    Backup,
    /// Resource library (`driveTag: "Resource"` in `aliyunpan_config.json`).
    Resource,
}

impl AliyunPanDrive {
    fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Backup => "backup",
            Self::Resource => "resource",
        }
    }
}

/// Configuration for the Aliyunpan processor.
///
/// Deserialized from the JSON string in `ProcessorInput::config`. Every field
/// defaults when omitted so saved configs continue to load across additions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AliyunPanConfig {
    /// `aliyunpan` binary path. Falls back to `ALIYUNPAN_PATH`, then
    /// `aliyunpan` on `PATH` (`crate::aliyunpan::resolve_binary_path`).
    pub binary_path: Option<String>,

    /// `aliyunpan` config directory holding `aliyunpan_config.json`; exported
    /// to the child as `ALIYUNPAN_CONFIG_DIR`. When unset, the CLI uses its
    /// default location.
    pub config_dir: Option<String>,

    /// Target Aliyun Drive space (`default`, `backup`, or `resource`).
    pub drive: AliyunPanDrive,

    /// Optional explicit Aliyun Drive ID passed via `-driveId <id>`. Takes
    /// precedence over `drive` when set and non-empty.
    pub drive_id: Option<String>,

    /// Remote destination directory (e.g. `/records/{streamer}/%Y-%m`).
    /// Supports placeholder expansion and strftime-style time tokens.
    pub destination_root: Option<String>,

    /// Timestamp source for time placeholder expansion.
    pub time_anchor: TimeAnchor,

    /// Same-name conflict handling. Defaults to [`AliyunPanPolicy::Skip`].
    pub policy: AliyunPanPolicy,

    /// Disable rapid-upload (秒传) detection (`-norapid`).
    pub norapid: bool,

    /// Concurrent upload workers (`-p <1..=20>`).
    pub parallel: Option<u32>,

    /// Chunk size in KB (`-bs <KB>`). Upstream default is `10240` (10 MiB).
    pub block_size_kb: Option<u32>,

    /// Single-chunk upload timeout in seconds (`-timeout <sec>`).
    pub timeout_secs: Option<u32>,

    /// Free-form extra CLI arguments inserted before the local file paths.
    pub args: Vec<String>,

    /// Maximum upload attempts per job run (clamped to `1..=10`).
    pub max_retries: u32,

    /// Delete each local file after its upload is confirmed.
    pub remove_source_after_upload: bool,

    /// How `aliyunpan` connects; `inherit` (default) follows the global route.
    pub proxy_route: ProxyRoute,
}

impl Default for AliyunPanConfig {
    fn default() -> Self {
        Self {
            binary_path: None,
            config_dir: None,
            drive: AliyunPanDrive::default(),
            drive_id: None,
            destination_root: None,
            time_anchor: TimeAnchor::default(),
            policy: AliyunPanPolicy::default(),
            norapid: false,
            parallel: None,
            block_size_kb: None,
            timeout_secs: None,
            args: Vec::new(),
            max_retries: 3,
            remove_source_after_upload: false,
            proxy_route: ProxyRoute::Inherit,
        }
    }
}

/// Active account and resolved drive for one upload attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AliyunActiveSession {
    user_id: String,
    effective_drive_id: String,
    /// True when `-driveId <effective_drive_id>` should be passed explicitly.
    pass_drive_id_flag: bool,
}

impl AliyunActiveSession {
    fn account_key(&self) -> String {
        format!("{}:{}", self.user_id, self.effective_drive_id)
    }
}

/// Exclusive lease over [`crate::aliyunpan::cli_lock`], shared with the task
/// owning a running `aliyunpan` child process so cancellation holds the lock
/// until the process has been reaped.
type CliLease = Arc<tokio::sync::OwnedMutexGuard<()>>;

async fn acquire_cli_lease(
    lock: &Arc<tokio::sync::Mutex<()>>,
    context: &ProcessorContext,
) -> CliLease {
    let guard = match lock.clone().try_lock_owned() {
        Ok(guard) => guard,
        Err(_) => {
            context.info("Waiting for another Aliyunpan operation to finish");
            lock.clone().lock_owned().await
        }
    };
    Arc::new(guard)
}

#[async_trait]
trait AliyunPanCommandRunner: Send + Sync {
    async fn run(
        &self,
        command: Command,
        context: &ProcessorContext,
        tracker: Option<Arc<UploadTracker>>,
        cli_lease: &CliLease,
    ) -> Result<CommandOutput>;

    async fn probe_active_session(
        &self,
        binary_path: &str,
        config: &AliyunPanConfig,
        proxy: &ProxyTarget,
        context: &ProcessorContext,
        cli_lease: &CliLease,
    ) -> Result<AliyunActiveSession>;
}

struct ProcessAliyunPanCommandRunner;

#[async_trait]
impl AliyunPanCommandRunner for ProcessAliyunPanCommandRunner {
    async fn run(
        &self,
        mut command: Command,
        context: &ProcessorContext,
        tracker: Option<Arc<UploadTracker>>,
        cli_lease: &CliLease,
    ) -> Result<CommandOutput> {
        let cli_lease = Arc::clone(cli_lease);
        let token = tokio_util::sync::CancellationToken::new();
        let _stop_on_drop = token.clone().drop_guard();
        let log_sink = context.log_sink.clone();
        tokio::spawn(async move {
            let _lease = cli_lease;
            run_netdisk_with_logs(
                NetdiskCliDialect::AliyunPan,
                &mut command,
                tracker,
                Some(log_sink),
                &token,
            )
            .await
        })
        .await
        .map_err(|error| srec_core::CoreError::Other(format!("Aliyunpan task failed: {error}")))?
    }

    async fn probe_active_session(
        &self,
        binary_path: &str,
        config: &AliyunPanConfig,
        proxy: &ProxyTarget,
        context: &ProcessorContext,
        cli_lease: &CliLease,
    ) -> Result<AliyunActiveSession> {
        let initial_snapshot =
            crate::aliyunpan::read_config_snapshot_async(binary_path, config.config_dir.as_deref())
                .await;
        if !initial_snapshot.is_logged_in() {
            return Err(srec_core::CoreError::NonRetryablePipeline(
                "Aliyun Drive account is not signed in; sign in via the Aliyunpan configuration"
                    .to_string(),
            ));
        }

        let mut cmd =
            crate::aliyunpan::connected_command(binary_path, config.config_dir.as_deref(), proxy)
                .await?;
        cmd.arg("who");
        let output = self
            .run(cmd, &context.without_job_log(), None, cli_lease)
            .await?;
        if let Some(auth_error) = detect_aliyunpan_auth_error(&output.logs) {
            return Err(srec_core::CoreError::NonRetryablePipeline(format!(
                "Aliyun Drive session has expired ({auth_error}); sign in again in the Aliyunpan configuration"
            )));
        }
        let joined = output.joined_logs();
        let who = output
            .status
            .success()
            .then(|| crate::aliyunpan::parse_who(&joined))
            .flatten();
        let Some(who) = who else {
            // An account exists on disk and no hard refresh-token revocation
            // was observed; treat transient `who` failures (network/5xx blips,
            // access_token rollovers, or upstream's nil-pointer panic) as
            // retryable so retries can recover.
            let scrubber = OutputScrubber::for_target(proxy);
            let detail = scrubber.scrub(joined.trim());
            return Err(srec_core::CoreError::Other(if detail.is_empty() {
                format!(
                    "Aliyun Drive session check failed (exit code {})",
                    output.status.code().unwrap_or(-1)
                )
            } else {
                format!("Aliyun Drive session check failed: {detail}")
            }));
        };

        let snapshot =
            crate::aliyunpan::read_config_snapshot_async(binary_path, config.config_dir.as_deref())
                .await;
        let snapshot = if snapshot.is_logged_in() {
            snapshot
        } else {
            initial_snapshot
        };

        let user_id = snapshot.user_id.clone().unwrap_or_else(|| {
            if !who.user_id.is_empty() {
                who.user_id.clone()
            } else {
                who.nickname.clone()
            }
        });
        let (effective_drive_id, pass_drive_id_flag) = resolve_target_drive(config, &snapshot)?;

        Ok(AliyunActiveSession {
            user_id,
            effective_drive_id,
            pass_drive_id_flag,
        })
    }
}

fn resolve_target_drive(
    config: &AliyunPanConfig,
    snapshot: &crate::aliyunpan::AliyunConfigSnapshot,
) -> Result<(String, bool)> {
    if let Some(explicit) = config
        .drive_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        return Ok((explicit.to_owned(), true));
    }
    match config.drive {
        AliyunPanDrive::Default => {
            Ok((snapshot.active_drive_id.clone().unwrap_or_default(), false))
        }
        AliyunPanDrive::Backup => snapshot
            .drive_id_by_tag("File")
            .map(|id| (id.to_owned(), true))
            .ok_or_else(|| {
                srec_core::CoreError::NonRetryablePipeline(
                    "Aliyun Drive backup space is not available on the signed-in account"
                        .to_string(),
                )
            }),
        AliyunPanDrive::Resource => snapshot
            .drive_id_by_tag("Resource")
            .map(|id| (id.to_owned(), true))
            .ok_or_else(|| {
                srec_core::CoreError::NonRetryablePipeline(
                    "Aliyun Drive resource library is not available on the signed-in account"
                        .to_string(),
                )
            }),
    }
}

fn user_sets_retry(args: &[String]) -> bool {
    args.iter().any(|arg| {
        arg == "-retry"
            || arg == "--retry"
            || arg.starts_with("-retry=")
            || arg.starts_with("--retry=")
    })
}

fn validate_config(config: &AliyunPanConfig) -> Result<()> {
    if let Some(parallel) = config.parallel
        && !(1..=MAX_PARALLEL).contains(&parallel)
    {
        return Err(srec_core::CoreError::Validation(format!(
            "Aliyunpan parallel must be between 1 and {MAX_PARALLEL}, got {parallel}"
        )));
    }
    if config.block_size_kb == Some(0) {
        return Err(srec_core::CoreError::Validation(
            "Aliyunpan block_size_kb must be greater than 0".to_string(),
        ));
    }
    if config.timeout_secs == Some(0) {
        return Err(srec_core::CoreError::Validation(
            "Aliyunpan timeout_secs must be greater than 0".to_string(),
        ));
    }
    Ok(())
}

/// Processor for uploading files to Aliyun Drive via `tickstep/aliyunpan`.
pub struct AliyunPanProcessor {
    binary_path: String,
    command_runner: Arc<dyn AliyunPanCommandRunner>,
    upload_args_budget: usize,
    routes: Option<Arc<dyn ProxyRouteResolver>>,
    cli_lock: Arc<tokio::sync::Mutex<()>>,
}

impl AliyunPanProcessor {
    /// Create a new Aliyunpan processor. The binary path comes from
    /// `ALIYUNPAN_PATH`, falling back to `aliyunpan` on `PATH`.
    pub fn new() -> Self {
        Self {
            binary_path: crate::aliyunpan::resolve_binary_path(None),
            command_runner: Arc::new(ProcessAliyunPanCommandRunner),
            upload_args_budget: UPLOAD_ARGS_BUDGET,
            routes: None,
            cli_lock: crate::aliyunpan::cli_lock().clone(),
        }
    }

    #[cfg(test)]
    fn with_command_runner(
        path: impl Into<String>,
        command_runner: Arc<dyn AliyunPanCommandRunner>,
    ) -> Self {
        Self {
            binary_path: path.into(),
            command_runner,
            upload_args_budget: UPLOAD_ARGS_BUDGET,
            routes: None,
            cli_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Resolve each step's proxy route through `routes`.
    pub fn with_routes(mut self, routes: Arc<dyn ProxyRouteResolver>) -> Self {
        self.routes = Some(routes);
        self
    }

    #[cfg(test)]
    fn with_upload_args_budget(mut self, budget: usize) -> Self {
        self.upload_args_budget = budget;
        self
    }

    fn binary_for<'a>(&'a self, config: &'a AliyunPanConfig) -> &'a str {
        config
            .binary_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .unwrap_or(&self.binary_path)
    }
}

impl Default for AliyunPanProcessor {
    fn default() -> Self {
        Self::new()
    }
}

struct AliyunPanJob<'a> {
    processor: &'a AliyunPanProcessor,
    config: AliyunPanConfig,
    binary_path: String,
    proxy: ProxyTarget,
    resolved_drive_id: Option<String>,
}

#[async_trait]
impl NetdiskUploadBackend for AliyunPanJob<'_> {
    type AttemptLease = CliLease;
    type AttemptSession = AliyunActiveSession;

    fn progress_kind(&self) -> ProgressKind {
        ProgressKind::AliyunPan
    }

    fn label(&self) -> &'static str {
        "Aliyunpan"
    }

    fn policy_label(&self) -> &'static str {
        self.config.policy.as_str()
    }

    fn destination_root(&self) -> Option<&str> {
        self.config.destination_root.as_deref()
    }

    fn time_anchor(&self) -> TimeAnchor {
        self.config.time_anchor
    }

    fn max_retries(&self) -> u32 {
        self.config.max_retries
    }

    fn remove_source_after_upload(&self) -> bool {
        self.config.remove_source_after_upload
    }

    async fn begin_attempt(
        &mut self,
        _attempt: u32,
        ctx: &ProcessorContext,
    ) -> Result<(CliLease, AliyunActiveSession)> {
        let lease = acquire_cli_lease(&self.processor.cli_lock, ctx).await;
        let session = self
            .processor
            .command_runner
            .probe_active_session(&self.binary_path, &self.config, &self.proxy, ctx, &lease)
            .await?;
        if !session.effective_drive_id.is_empty() {
            self.resolved_drive_id = Some(session.effective_drive_id.clone());
        }
        Ok((lease, session))
    }

    fn session_account(&self, session: &AliyunActiveSession) -> Option<UploadAccount> {
        if session.user_id.is_empty() || session.effective_drive_id.is_empty() {
            return None;
        }
        Some(UploadAccount::Key(session.account_key()))
    }

    fn prior_remote_matches(
        &self,
        prior_remote: &str,
        remote_dir: &str,
        expected_remote: &str,
    ) -> bool {
        let normalized = normalize_remote_path(prior_remote);
        if normalized == expected_remote {
            return true;
        }
        self.config.policy == AliyunPanPolicy::AutoRename
            && is_direct_child_of_remote_dir(&normalized, remote_dir)
    }

    fn plan_chunks(&self, pending: &[String], ctx: &ProcessorContext) -> Vec<Vec<String>> {
        plan_cli_chunks(self, pending, ctx)
    }

    async fn upload_chunk(
        &mut self,
        request: ChunkRequest<'_, AliyunActiveSession, CliLease>,
    ) -> Result<ChunkReport> {
        run_cli_chunk(self, request).await
    }

    fn extra_metadata(&self) -> Vec<(&'static str, serde_json::Value)> {
        vec![
            ("drive", self.config.drive.as_str().into()),
            ("drive_id", self.resolved_drive_id.clone().into()),
        ]
    }
}

#[async_trait]
impl NetdiskCliBackend for AliyunPanJob<'_> {
    fn dialect(&self) -> NetdiskCliDialect {
        NetdiskCliDialect::AliyunPan
    }

    fn upload_args_budget(&self) -> usize {
        self.processor.upload_args_budget
    }

    async fn build_upload_command(
        &self,
        session: &AliyunActiveSession,
        chunk: &[String],
        remote_dir: &str,
        ctx: &ProcessorContext,
    ) -> Result<Command> {
        let mut cmd = crate::aliyunpan::connected_command(
            &self.binary_path,
            self.config.config_dir.as_deref(),
            &self.proxy,
        )
        .await?;
        cmd.arg("upload");
        match self.config.policy {
            AliyunPanPolicy::Skip => {
                cmd.arg("-skip");
            }
            AliyunPanPolicy::Overwrite => {
                cmd.arg("-ow");
            }
            AliyunPanPolicy::AutoRename => {}
        }
        if self.config.norapid {
            cmd.arg("-norapid");
        }
        if session.pass_drive_id_flag && !session.effective_drive_id.is_empty() {
            cmd.args(["-driveId", &session.effective_drive_id]);
        }
        if let Some(parallel) = self.config.parallel {
            cmd.args(["-p", &parallel.to_string()]);
        }
        if let Some(block_size_kb) = self.config.block_size_kb {
            cmd.args(["-bs", &block_size_kb.to_string()]);
        }
        if let Some(timeout_secs) = self.config.timeout_secs {
            cmd.args(["-timeout", &timeout_secs.to_string()]);
        }
        if ctx.has_step_retry && !user_sets_retry(&self.config.args) {
            cmd.args(["-retry", "0"]);
        }
        for arg in &self.config.args {
            cmd.arg(arg);
        }
        for path in chunk {
            cmd.arg(path);
        }
        cmd.arg(remote_dir);
        Ok(cmd)
    }

    async fn run_command(
        &self,
        command: Command,
        ctx: &ProcessorContext,
        tracker: Arc<UploadTracker>,
        lease: &CliLease,
    ) -> Result<CommandOutput> {
        self.processor
            .command_runner
            .run(command, ctx, Some(tracker), lease)
            .await
    }

    fn detect_fatal_chunk_error(&self, fatal_auth_error: Option<&str>) -> Option<String> {
        fatal_auth_error.map(|auth_error| {
            format!(
                "Aliyun Drive authentication failed ({auth_error}); sign in again in the Aliyunpan configuration"
            )
        })
    }
}

fn is_direct_child_of_remote_dir(normalized_remote: &str, remote_dir: &str) -> bool {
    let Some((parent, name)) = normalized_remote.rsplit_once('/') else {
        return false;
    };
    if name.is_empty() {
        return false;
    }
    let parent = if parent.is_empty() { "/" } else { parent };
    parent == normalize_remote_path(remote_dir)
}

#[async_trait]
impl Processor for AliyunPanProcessor {
    fn contract(&self) -> ProcessorContract {
        ProcessorContract {
            accepts: &[],
            needs: Needs::Single,
            produces: Produces::Passthrough,
            passes_on_skipped: false,
            tools: &[Tool::AliyunPan],
            checked: true,
        }
    }

    fn file_flow(&self, config: &serde_json::Value) -> FileFlow {
        let config: AliyunPanConfig = super::utils::step_config(config);
        FileFlow::transfer(&self.contract(), config.remove_source_after_upload)
    }

    fn destination(&self, config: &serde_json::Value) -> Option<StepDestination> {
        let config: AliyunPanConfig = super::utils::step_config(config);
        Some(StepDestination {
            distinct_names: true,
            skips_present: config.policy == AliyunPanPolicy::Skip,
            ..StepDestination::remote(config.destination_root.as_deref())
        })
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        super::utils::step_config_error::<AliyunPanConfig>(config).map(ConfigProblem::Invalid)
    }

    fn tool_command(&self, tool: Tool, config: Option<&str>) -> Option<String> {
        let config: AliyunPanConfig = config
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default();
        (tool == Tool::AliyunPan).then(|| self.binary_for(&config).to_owned())
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Upload
    }

    fn runs_one_at_a_time(&self) -> bool {
        // `aliyunpan` maintains an unlocked upload resume file and rewrites
        // `aliyunpan_config.json` on startup/token refresh.
        true
    }

    fn job_types(&self) -> Vec<&'static str> {
        vec!["aliyunpan"]
    }

    fn name(&self) -> &'static str {
        "AliyunPanProcessor"
    }

    fn carries_forward_completed_uploads(&self) -> bool {
        true
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        let start = Instant::now();
        if input.inputs.is_empty() {
            return Err(srec_core::CoreError::Validation(
                "No input files provided for AliyunPanProcessor".to_string(),
            ));
        }

        let config: AliyunPanConfig =
            super::utils::parse_config_strict(input.config.as_deref(), "aliyunpan")?;
        validate_config(&config)?;

        let proxy = upload_target(self.routes.as_deref(), &config.proxy_route).await?;
        let scrubber = OutputScrubber::for_target(&proxy);
        let ctx = &ctx.scrubbing(&scrubber);
        let binary_path = self.binary_for(&config).to_owned();

        let job = AliyunPanJob {
            processor: self,
            config,
            binary_path,
            proxy,
            resolved_drive_id: None,
        };
        let result = run_netdisk_upload(input, ctx, job, start).await;
        ProcessorOutput::scrubbed(result, &scrubber)
    }
}

#[cfg(test)]
mod tests;
