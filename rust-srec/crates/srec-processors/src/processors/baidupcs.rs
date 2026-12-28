//! BaiduPCS-Go processor for Baidu Netdisk uploads.
//!
//! Shells out to the BaiduPCS-Go CLI (`upload <local>... <remote-dir>`).
//! The CLI's exit code does not reflect upload outcomes — `RunUpload` returns
//! nothing and exits 0 even when every file fails — so per-file statuses are
//! resolved from the marker lines it prints through [`super::netdisk_driver`].
//! Login state lives in BaiduPCS-Go's own config directory (see
//! `crate::baidupcs`); this processor never handles credentials directly.

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tracing::info;

use super::netdisk_driver::{
    ChunkReport, ChunkRequest, NetdiskCliBackend, NetdiskUploadBackend, plan_cli_chunks,
    run_cli_chunk, run_netdisk_upload,
};
use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
    TimeAnchor, UploadAccount,
};
use super::upload_fs::UPLOAD_ARGS_BUDGET;
use super::upload_runner::{NetdiskCliDialect, UploadTracker, run_netdisk_with_logs};
use super::utils::CommandOutput;
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    BaiduPcsAuthenticator, FileFlow, Needs, ProcessorContract, Produces, ProgressKind,
    StepDestination, Tool,
};
use srec_core::domain::proxy::{
    OutputScrubber, ProxyRoute, ProxyRouteResolver, ProxyTarget, upload_target,
};

/// Same-name handling passed to `upload --policy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BaiduPcsPolicy {
    /// Skip files that already exist at the destination (CLI default).
    #[default]
    Skip,
    /// Overwrite existing files.
    Overwrite,
    /// Overwrite only files whose size changed.
    Rsync,
}

impl BaiduPcsPolicy {
    fn as_arg(self) -> &'static str {
        match self {
            BaiduPcsPolicy::Skip => "skip",
            BaiduPcsPolicy::Overwrite => "overwrite",
            BaiduPcsPolicy::Rsync => "rsync",
        }
    }
}

/// Configuration for the BaiduPCS-Go processor.
///
/// Deserialized from the JSON string in `ProcessorInput::config`. Every field
/// defaults when missing, so saved configs that pre-date newer fields continue
/// to load.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BaiduPcsConfig {
    /// BaiduPCS-Go binary path. Falls back to `BAIDUPCS_PATH`, then
    /// `BaiduPCS-Go` on `PATH` (`crate::baidupcs::resolve_binary_path`).
    pub binary_path: Option<String>,

    /// BaiduPCS-Go config directory holding the login session; exported to
    /// the child as `BAIDUPCS_GO_CONFIG_DIR`. If unset, the CLI uses its
    /// default location.
    pub config_dir: Option<String>,

    /// Remote destination directory (e.g. `/records/{streamer}/%Y-%m`).
    /// Supports placeholder expansion and strftime-style time tokens.
    pub destination_root: Option<String>,

    /// Timestamp source for time placeholder expansion.
    pub time_anchor: TimeAnchor,

    /// Same-name handling (`--policy`). Defaults to [`BaiduPcsPolicy::Skip`].
    pub policy: BaiduPcsPolicy,

    /// Disable rapid-upload (秒传) detection (`--norapid`).
    pub norapid: bool,

    /// Free-form extra CLI arguments inserted before the file list.
    pub args: Vec<String>,

    /// Maximum upload attempts per job run (clamped to 1..=10).
    pub max_retries: u32,

    /// Delete each local file after its upload is confirmed.
    pub remove_source_after_upload: bool,

    /// How BaiduPCS-Go connects, re-logins included; `inherit` follows the
    /// global route.
    pub proxy_route: ProxyRoute,
}

impl Default for BaiduPcsConfig {
    fn default() -> Self {
        Self {
            binary_path: None,
            config_dir: None,
            destination_root: None,
            time_anchor: TimeAnchor::default(),
            policy: BaiduPcsPolicy::default(),
            norapid: false,
            args: Vec::new(),
            max_retries: 3,
            remove_source_after_upload: false,
            proxy_route: ProxyRoute::Inherit,
        }
    }
}

/// Processor for uploading files to Baidu Netdisk via BaiduPCS-Go.
pub struct BaiduPcsProcessor {
    binary_path: String,
    command_runner: Arc<dyn BaiduPcsCommandRunner>,
    authenticator_override: Option<Arc<dyn BaiduPcsAuthenticator>>,
    upload_args_budget: usize,
    routes: Option<Arc<dyn ProxyRouteResolver>>,
}

#[async_trait]
trait BaiduPcsCommandRunner: Send + Sync {
    async fn run(
        &self,
        command: Command,
        context: &ProcessorContext,
        tracker: Option<Arc<UploadTracker>>,
        config_lease: &ConfigLease,
    ) -> Result<CommandOutput>;

    async fn active_account_uid(
        &self,
        binary_path: &str,
        config_dir: Option<&str>,
        context: &ProcessorContext,
        config_lease: &ConfigLease,
    ) -> Option<u64>;
}

/// The read side of [`crate::baidupcs::cli_lock`], shared with tasks owning
/// running BaiduPCS-Go processes.
type ConfigLease = Arc<tokio::sync::OwnedRwLockReadGuard<()>>;

async fn config_lease() -> ConfigLease {
    Arc::new(crate::baidupcs::cli_lock().clone().read_owned().await)
}

/// Held from spawning a BaiduPCS-Go process until it has exited. Its upload
/// database is single-writer, and a cancelled or timed-out job ends before its
/// killed process exits, so the next process waits here.
fn process_lock() -> &'static Arc<tokio::sync::Mutex<()>> {
    static LOCK: std::sync::OnceLock<Arc<tokio::sync::Mutex<()>>> = std::sync::OnceLock::new();
    LOCK.get_or_init(Arc::default)
}

struct ProcessBaiduPcsCommandRunner;

#[async_trait]
impl BaiduPcsCommandRunner for ProcessBaiduPcsCommandRunner {
    async fn run(
        &self,
        mut command: Command,
        context: &ProcessorContext,
        tracker: Option<Arc<UploadTracker>>,
        config_lease: &ConfigLease,
    ) -> Result<CommandOutput> {
        let process_lease = match process_lock().clone().try_lock_owned() {
            Ok(lease) => lease,
            Err(_) => {
                context.info("Waiting for the previous BaiduPCS-Go process to exit");
                process_lock().clone().lock_owned().await
            }
        };
        let config_lease = Arc::clone(config_lease);
        let token = tokio_util::sync::CancellationToken::new();
        let _stop_on_drop = token.clone().drop_guard();
        let log_sink = context.log_sink.clone();
        tokio::spawn(async move {
            let _leases = (process_lease, config_lease);
            run_netdisk_with_logs(
                NetdiskCliDialect::BaiduPcs,
                &mut command,
                tracker,
                Some(log_sink),
                &token,
            )
            .await
        })
        .await
        .map_err(|error| srec_core::CoreError::Other(format!("BaiduPCS-Go task failed: {error}")))?
    }

    async fn active_account_uid(
        &self,
        binary_path: &str,
        config_dir: Option<&str>,
        context: &ProcessorContext,
        config_lease: &ConfigLease,
    ) -> Option<u64> {
        let mut cmd = crate::baidupcs::base_command(binary_path, config_dir);
        cmd.arg("who");
        let output = self
            .run(cmd, &context.without_job_log(), None, config_lease)
            .await
            .ok()?;
        if !output.status.success() {
            return None;
        }
        crate::baidupcs::parse_who(&output.joined_logs())
            .map(|account| account.uid)
            .filter(|uid| *uid != 0)
    }
}

impl BaiduPcsProcessor {
    /// Create a new BaiduPCS-Go processor. The binary path comes from
    /// `BAIDUPCS_PATH`, falling back to `BaiduPCS-Go`.
    pub fn new() -> Self {
        Self {
            binary_path: crate::baidupcs::resolve_binary_path(None),
            command_runner: Arc::new(ProcessBaiduPcsCommandRunner),
            authenticator_override: None,
            upload_args_budget: UPLOAD_ARGS_BUDGET,
            routes: None,
        }
    }

    #[cfg(test)]
    fn with_command_runner(
        path: impl Into<String>,
        command_runner: Arc<dyn BaiduPcsCommandRunner>,
    ) -> Self {
        Self {
            binary_path: path.into(),
            command_runner,
            authenticator_override: None,
            upload_args_budget: UPLOAD_ARGS_BUDGET,
            routes: None,
        }
    }

    fn binary_for<'a>(&'a self, config: &'a BaiduPcsConfig) -> &'a str {
        config
            .binary_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .unwrap_or(&self.binary_path)
    }

    /// Resolves each step's proxy route through `routes`.
    pub fn with_routes(mut self, routes: Arc<dyn ProxyRouteResolver>) -> Self {
        self.routes = Some(routes);
        self
    }

    /// Override the authenticator used for automatic re-login.
    pub fn with_authenticator(mut self, authenticator: Arc<dyn BaiduPcsAuthenticator>) -> Self {
        self.authenticator_override = Some(authenticator);
        self
    }

    #[cfg(test)]
    fn with_upload_args_budget(mut self, budget: usize) -> Self {
        self.upload_args_budget = budget;
        self
    }

    fn authenticator(&self) -> Option<Arc<dyn BaiduPcsAuthenticator>> {
        self.authenticator_override
            .clone()
            .or_else(crate::baidupcs::authenticator)
    }

    /// True when a `who` probe positively reports no logged-in account (`uid == 0`).
    async fn session_logged_out(
        &self,
        binary_path: &str,
        config: &BaiduPcsConfig,
        ctx: &ProcessorContext,
    ) -> bool {
        let lease = config_lease().await;
        let mut cmd = crate::baidupcs::base_command(binary_path, config.config_dir.as_deref());
        cmd.arg("who");
        match self
            .command_runner
            .run(cmd, &ctx.without_job_log(), None, &lease)
            .await
        {
            Ok(output) => {
                matches!(
                    crate::baidupcs::parse_who(&output.joined_logs()),
                    Some(account) if account.uid == 0
                )
            }
            Err(_) => false,
        }
    }

    async fn attempt_relogin(
        &self,
        authenticator: &Arc<dyn BaiduPcsAuthenticator>,
        binary_path: &str,
        config: &BaiduPcsConfig,
        proxy: &ProxyTarget,
        ctx: &ProcessorContext,
    ) {
        match authenticator
            .relogin(binary_path, config.config_dir.as_deref(), proxy)
            .await
        {
            Ok(true) => {
                info!("BaiduPCS-Go re-login with stored credentials succeeded");
                ctx.info("Re-logged in to Baidu Netdisk with stored credentials");
            }
            Ok(false) => ctx.warn(
                "Automatic Baidu Netdisk re-login did not succeed; continuing with the existing session",
            ),
            Err(e) => ctx.warn(format!("Automatic Baidu Netdisk re-login failed: {e}")),
        }
    }
}

impl Default for BaiduPcsProcessor {
    fn default() -> Self {
        Self::new()
    }
}

struct BaiduPcsJob<'a> {
    processor: &'a BaiduPcsProcessor,
    config: BaiduPcsConfig,
    binary_path: String,
    proxy: ProxyTarget,
    authenticator: Option<Arc<dyn BaiduPcsAuthenticator>>,
    relogin_done: bool,
}

#[async_trait]
impl NetdiskUploadBackend for BaiduPcsJob<'_> {
    type AttemptLease = ConfigLease;
    type AttemptSession = Option<u64>;

    fn progress_kind(&self) -> ProgressKind {
        ProgressKind::BaiduPcs
    }

    fn label(&self) -> &'static str {
        "BaiduPCS-Go"
    }

    fn policy_label(&self) -> &'static str {
        self.config.policy.as_arg()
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
        attempt: u32,
        ctx: &ProcessorContext,
    ) -> Result<(ConfigLease, Option<u64>)> {
        // At most one stored-credential re-login per job run, before taking
        // `config_lease` (since `relogin` takes the write side of `cli_lock`).
        if let Some(authenticator) = &self.authenticator
            && !self.relogin_done
            && authenticator
                .has_credentials(self.config.config_dir.as_deref())
                .await
            && (attempt > 0
                || ctx.is_retry
                || self
                    .processor
                    .session_logged_out(&self.binary_path, &self.config, ctx)
                    .await)
        {
            self.relogin_done = true;
            self.processor
                .attempt_relogin(
                    authenticator,
                    &self.binary_path,
                    &self.config,
                    &self.proxy,
                    ctx,
                )
                .await;
        }

        let lease = config_lease().await;
        let active_uid = self
            .processor
            .command_runner
            .active_account_uid(
                &self.binary_path,
                self.config.config_dir.as_deref(),
                ctx,
                &lease,
            )
            .await;
        Ok((lease, active_uid))
    }

    fn session_account(&self, active_uid: &Option<u64>) -> Option<UploadAccount> {
        active_uid.map(UploadAccount::Uid)
    }

    fn plan_chunks(&self, pending: &[String], ctx: &ProcessorContext) -> Vec<Vec<String>> {
        plan_cli_chunks(self, pending, ctx)
    }

    async fn upload_chunk(
        &mut self,
        request: ChunkRequest<'_, Option<u64>, ConfigLease>,
    ) -> Result<ChunkReport> {
        run_cli_chunk(self, request).await
    }
}

#[async_trait]
impl NetdiskCliBackend for BaiduPcsJob<'_> {
    fn dialect(&self) -> NetdiskCliDialect {
        NetdiskCliDialect::BaiduPcs
    }

    fn upload_args_budget(&self) -> usize {
        self.processor.upload_args_budget
    }

    async fn build_upload_command(
        &self,
        _session: &Option<u64>,
        chunk: &[String],
        remote_dir: &str,
        _ctx: &ProcessorContext,
    ) -> Result<Command> {
        let mut cmd = crate::baidupcs::connected_command(
            &self.binary_path,
            self.config.config_dir.as_deref(),
            &self.proxy,
        )
        .await?;
        cmd.arg("upload");
        cmd.args(["--policy", self.config.policy.as_arg()]);
        if self.config.norapid {
            cmd.arg("--norapid");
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
        lease: &ConfigLease,
    ) -> Result<CommandOutput> {
        self.processor
            .command_runner
            .run(command, ctx, Some(tracker), lease)
            .await
    }
}

#[async_trait]
impl Processor for BaiduPcsProcessor {
    fn contract(&self) -> ProcessorContract {
        ProcessorContract {
            accepts: &[],
            needs: Needs::Single,
            produces: Produces::Passthrough,
            passes_on_skipped: false,
            tools: &[Tool::BaiduPcs],
            checked: true,
        }
    }

    fn file_flow(&self, config: &serde_json::Value) -> FileFlow {
        let config: BaiduPcsConfig = super::utils::step_config(config);
        FileFlow::transfer(&self.contract(), config.remove_source_after_upload)
    }

    fn destination(&self, config: &serde_json::Value) -> Option<StepDestination> {
        let config: BaiduPcsConfig = super::utils::step_config(config);
        Some(StepDestination {
            distinct_names: true,
            skips_present: config.policy != BaiduPcsPolicy::Overwrite,
            ..StepDestination::remote(config.destination_root.as_deref())
        })
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        super::utils::step_config_error::<BaiduPcsConfig>(config).map(ConfigProblem::Invalid)
    }

    fn tool_command(&self, tool: Tool, config: Option<&str>) -> Option<String> {
        let config: BaiduPcsConfig = config
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default();
        (tool == Tool::BaiduPcs).then(|| self.binary_for(&config).to_owned())
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Upload
    }

    fn runs_one_at_a_time(&self) -> bool {
        true
    }

    fn job_types(&self) -> Vec<&'static str> {
        vec!["baidupcs"]
    }

    fn name(&self) -> &'static str {
        "BaiduPcsProcessor"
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
                "No input files provided for BaiduPcsProcessor".to_string(),
            ));
        }

        let config: BaiduPcsConfig =
            super::utils::parse_config_strict(input.config.as_deref(), "baidupcs")?;
        let proxy = upload_target(self.routes.as_deref(), &config.proxy_route).await?;
        let scrubber = OutputScrubber::for_target(&proxy);
        let ctx = &ctx.scrubbing(&scrubber);
        let binary_path = self.binary_for(&config).to_owned();

        let job = BaiduPcsJob {
            processor: self,
            config,
            binary_path,
            proxy,
            authenticator: self.authenticator(),
            relogin_done: false,
        };
        let result = run_netdisk_upload(input, ctx, job, start).await;
        ProcessorOutput::scrubbed(result, &scrubber)
    }
}

#[cfg(test)]
mod tests;
