//! CloudDrive2 processor: uploads files to any drive CloudDrive2 mounts.
//!
//! Uses CloudDrive2's remote upload protocol through the `clouddrive2`
//! crate: CloudDrive2 asks for the bytes and hashes it needs over one
//! long-lived channel per device, so a file the target drive already holds is
//! finished without sending its data ("instant upload"). Batch semantics
//! (retries, carry-forward, fingerprint-verified source removal) come from
//! [`super::netdisk_driver`]; every file is its own chunk.
//!
//! A file counts as uploaded, and its source may be deleted, only when
//! CloudDrive2 reports `Finish` for its own upload on the channel, or when
//! CloudDrive2's task list shows `Finish` for the task known to be this
//! upload and a forced listing of the destination folder shows the file with
//! the local size. When CloudDrive2 stops listing an upload it had listed and
//! the folder holds a file of that name and size, the file is skipped and its
//! source kept. Anything less certain fails the file for a later attempt, so
//! a source is never deleted on a guess. Existing remote files are never
//! replaced: a same-name file of the same size is skipped, anything else at
//! that name fails the file.

mod upload;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ::clouddrive2::{Client, RemoteEntry, Timeouts, UploadChannel};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::info;

use super::netdisk_driver::{ChunkReport, ChunkRequest, NetdiskUploadBackend, run_netdisk_upload};
use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
    TimeAnchor, UploadAccount,
};
use super::upload_fs::determine_remote_destination;
use crate::clouddrive2::{ConnectionStore, client_for, connection_store, probe_client};
use srec_core::CoreError;
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileFlow, Needs, ProcessorContract, Produces, ProgressKind, StepDestination,
};

use upload::{FileOutcome, upload_file};

const LABEL: &str = "CloudDrive2";
const NOT_CONNECTED: &str = "CloudDrive2 is not connected";

/// Configuration for the CloudDrive2 processor.
///
/// Deserialized from the JSON string in `ProcessorInput::config`. Every field
/// defaults when omitted so saved configs continue to load across additions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudDrive2Config {
    /// Remote folder (e.g. `/115/Recordings/{streamer}/%Y-%m`). It starts
    /// with the name of a drive mounted in CloudDrive2, which must exist;
    /// the folders below it are created as needed. Supports placeholder
    /// expansion and strftime-style time tokens.
    pub destination_root: Option<String>,

    /// Timestamp source for time placeholder expansion.
    pub time_anchor: TimeAnchor,

    /// Maximum upload attempts per job run (clamped to `1..=10`).
    pub max_retries: u32,

    /// Delete each local file after its upload is confirmed.
    pub remove_source_after_upload: bool,
}

impl Default for CloudDrive2Config {
    fn default() -> Self {
        Self {
            destination_root: None,
            time_anchor: TimeAnchor::default(),
            max_retries: 3,
            remove_source_after_upload: false,
        }
    }
}

/// Waits, time limits and read sizes of a CloudDrive2 upload. Production
/// values are the [`Default`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct UploadSettings {
    /// Limits of single CloudDrive2 calls.
    pub timeouts: Timeouts,
    /// Wait after starting an upload before looking for it in CloudDrive2's
    /// task list.
    pub listing_delay: Duration,
    /// Check an upload's state through the task list after this long without
    /// any activity.
    pub reconcile_after: Duration,
    /// Wait before looking at the destination folder a second time for the
    /// file of an upload CloudDrive2 no longer lists.
    pub recheck_delay: Duration,
    /// Fail a file after this long without activity, except while
    /// CloudDrive2 reports it queued or paused.
    pub stall_timeout: Duration,
    /// Reopen the channel when, for this long, no message has arrived and
    /// the upload has shown no other activity while CloudDrive2 should be
    /// asking for data. Not counted while a read or hash is being answered.
    pub channel_idle: Duration,
    /// First wait before reopening a lost channel; it doubles up to
    /// `reopen_backoff_max`.
    pub reopen_backoff: Duration,
    pub reopen_backoff_max: Duration,
    /// A channel that delivered a message, or stayed open this long, resets
    /// the reopen wait to `reopen_backoff` when it is lost. One that the
    /// server ends at once keeps the wait growing.
    pub channel_healthy_after: Duration,
    /// First wait before repeating a data or hash message after a transient
    /// failure; it doubles with each of the few repeats.
    pub retry_delay: Duration,
    /// Bound on cancelling an unfinished upload in CloudDrive2.
    pub cleanup_timeout: Duration,
    /// Interval of hash progress messages and job progress reports.
    pub progress_interval: Duration,
    /// Most bytes in one read answer. A longer read request is answered in
    /// sequential messages of this size, as CloudDrive2's remote upload
    /// guide recommends; a shorter one in a single message.
    pub read_piece: u64,
}

impl Default for UploadSettings {
    fn default() -> Self {
        Self {
            timeouts: Timeouts::default(),
            listing_delay: Duration::from_secs(2),
            reconcile_after: Duration::from_secs(90),
            recheck_delay: Duration::from_secs(10),
            stall_timeout: Duration::from_secs(30 * 60),
            channel_idle: Duration::from_secs(2 * 60),
            reopen_backoff: Duration::from_secs(1),
            reopen_backoff_max: Duration::from_secs(30),
            channel_healthy_after: Duration::from_secs(5),
            retry_delay: Duration::from_secs(1),
            cleanup_timeout: Duration::from_secs(10),
            progress_interval: Duration::from_secs(1),
            read_piece: 1024 * 1024,
        }
    }
}

/// Processor for uploading files through CloudDrive2.
pub struct CloudDrive2Processor {
    /// Replaces the process-wide store ([`connection_store`]) in tests.
    store: Option<Arc<dyn ConnectionStore>>,
    settings: UploadSettings,
}

impl CloudDrive2Processor {
    /// A processor that reads the connection from the process-wide store.
    pub fn new() -> Self {
        Self {
            store: None,
            settings: UploadSettings::default(),
        }
    }

    #[cfg(test)]
    fn with_store(store: Arc<dyn ConnectionStore>, settings: UploadSettings) -> Self {
        Self {
            store: Some(store),
            settings,
        }
    }
}

impl Default for CloudDrive2Processor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Processor for CloudDrive2Processor {
    fn contract(&self) -> ProcessorContract {
        ProcessorContract {
            accepts: &[],
            needs: Needs::Single,
            produces: Produces::Passthrough,
            passes_on_skipped: false,
            tools: &[],
            checked: true,
        }
    }

    fn file_flow(&self, config: &serde_json::Value) -> FileFlow {
        let config: CloudDrive2Config = super::utils::step_config(config);
        FileFlow::transfer(&self.contract(), config.remove_source_after_upload)
    }

    fn destination(&self, config: &serde_json::Value) -> Option<StepDestination> {
        let config: CloudDrive2Config = super::utils::step_config(config);
        Some(StepDestination {
            distinct_names: true,
            // Under every policy, a file of the same name and size stays.
            skips_present: true,
            ..StepDestination::remote(config.destination_root.as_deref())
        })
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        if let Some(error) = super::utils::step_config_error::<CloudDrive2Config>(config) {
            return Some(ConfigProblem::Invalid(error));
        }
        let config: CloudDrive2Config = super::utils::step_config(config);
        super::utils::is_blank(config.destination_root.as_deref())
            .then_some(ConfigProblem::Missing("destination_root"))
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Upload
    }

    fn runs_one_at_a_time(&self) -> bool {
        // One upload channel per device: a second job would replace the
        // first job's channel, and its uploads' orphan-task cleanup assumes
        // no other upload of this installation is running.
        true
    }

    fn job_types(&self) -> Vec<&'static str> {
        vec!["clouddrive2"]
    }

    fn name(&self) -> &'static str {
        "CloudDrive2Processor"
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
            return Err(CoreError::Validation(
                "No input files provided for CloudDrive2Processor".to_string(),
            ));
        }
        let config: CloudDrive2Config =
            super::utils::parse_config_strict(input.config.as_deref(), "clouddrive2")?;
        if let Some(root) = config.destination_root.as_deref().map(str::trim)
            && !root.is_empty()
            && !root.starts_with('/')
        {
            return Err(CoreError::Validation(format!(
                "CloudDrive2 destination_root must start with / and a drive name, such as /115/Recordings; got {root}"
            )));
        }
        let remote_dir = determine_remote_destination(
            input,
            config.destination_root.as_deref(),
            config.time_anchor,
        );
        if remote_dir == "/" {
            return Err(CoreError::Validation(
                "CloudDrive2 destination_root is required: a folder in a drive mounted in CloudDrive2, such as /115/Recordings"
                    .to_string(),
            ));
        }

        let job = CloudDrive2Job {
            store: self.store.clone().or_else(connection_store),
            settings: self.settings,
            config,
            remote_dir,
        };
        run_netdisk_upload(input, ctx, job, start).await
    }
}

struct CloudDrive2Job {
    store: Option<Arc<dyn ConnectionStore>>,
    settings: UploadSettings,
    config: CloudDrive2Config,
    /// The destination folder, as the driver resolves it from the same input.
    remote_dir: String,
}

/// One attempt's connection to CloudDrive2.
pub(super) struct Session {
    client: Client,
    /// Normalized server URL.
    server: String,
    device_id: String,
    /// `None` while lost, until it is reopened.
    channel: Option<UploadChannel>,
    /// The destination folder's entries by name when the attempt started.
    snapshot: HashMap<String, RemoteEntry>,
    /// CloudDrive2 refused to show the task list; uploads go on without the
    /// checks that need it.
    task_list_denied: bool,
    /// CloudDrive2 refused to cancel tasks.
    task_cancel_denied: bool,
}

/// A failed CloudDrive2 call, by what it means for the job.
#[derive(Debug)]
pub(super) enum Failure {
    /// This file failed; another attempt may succeed.
    Retryable(String),
    /// No upload can succeed with this connection.
    Fatal(String),
}

pub(super) const TOKEN_REJECTED: &str =
    "CloudDrive2 rejected the API token; connect CloudDrive2 again with a valid API token";

/// The meaning of `error` from a call the upload cannot do without, made
/// while trying to `action`.
pub(super) fn call_failure(error: &::clouddrive2::Error, action: &str) -> Failure {
    if error.is_unauthenticated() {
        Failure::Fatal(TOKEN_REJECTED.to_owned())
    } else if error.is_permission_denied() {
        Failure::Fatal(format!(
            "The CloudDrive2 API token is not allowed to {action} ({}); allow it in CloudDrive2's API token settings",
            error.method().unwrap_or("unknown call")
        ))
    } else {
        Failure::Retryable(format!("Could not {action} in CloudDrive2: {error}"))
    }
}

/// The meaning of a failure to open the upload channel.
pub(super) fn channel_failure(error: &::clouddrive2::Error) -> Failure {
    if error.is_unimplemented() {
        Failure::Fatal(
            "This CloudDrive2 version does not support remote upload; update CloudDrive2"
                .to_owned(),
        )
    } else {
        call_failure(error, "open the upload channel")
    }
}

fn attempt_error(failure: Failure) -> CoreError {
    match failure {
        Failure::Retryable(message) => CoreError::Other(message),
        Failure::Fatal(message) => CoreError::NonRetryablePipeline(message),
    }
}

fn join_path(parent: &str, name: &str) -> String {
    if parent == "/" {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

impl CloudDrive2Job {
    /// Creates the folders of `remote_dir` below its drive, which must exist.
    async fn prepare_destination(&self, client: &Client, ctx: &ProcessorContext) -> Result<()> {
        let mut components = self.remote_dir.split('/').filter(|part| !part.is_empty());
        let Some(drive) = components.next() else {
            return Ok(());
        };
        let root = client
            .list_folder("/", false)
            .await
            .map_err(|error| attempt_error(call_failure(&error, "list its drives")))?;
        match root.iter().find(|entry| entry.name == drive) {
            Some(entry) if entry.is_directory && entry.read_only => {
                return Err(CoreError::NonRetryablePipeline(format!(
                    "The CloudDrive2 drive {drive} is read-only"
                )));
            }
            Some(entry) if entry.is_directory => {}
            _ => {
                return Err(CoreError::NonRetryablePipeline(format!(
                    "CloudDrive2 has no drive named {drive}; the destination must start with a drive mounted in CloudDrive2"
                )));
            }
        }

        let mut parent = format!("/{drive}");
        // Below a folder this attempt created, nothing exists yet.
        let mut parent_is_new = false;
        for name in components {
            let path = join_path(&parent, name);
            if !parent_is_new && self.folder_exists(client, &parent, name, false).await? {
                parent = path;
                continue;
            }
            match client.create_folder(&parent, name).await {
                Ok(()) => {
                    ctx.info(format!("Created CloudDrive2 folder {path}"));
                    parent_is_new = true;
                }
                // CloudDrive2 also refuses a folder that already exists, as
                // when another client created it since the listing.
                Err(error @ ::clouddrive2::Error::Rejected { .. }) => {
                    if !self.folder_exists(client, &parent, name, true).await? {
                        return Err(CoreError::Other(format!(
                            "Could not create the CloudDrive2 folder {path}: {error}"
                        )));
                    }
                    parent_is_new = false;
                }
                Err(error) => {
                    return Err(attempt_error(call_failure(&error, "create folders")));
                }
            }
            parent = path;
        }
        Ok(())
    }

    /// Whether `parent` holds a folder `name`. A file of that name is an
    /// error the step cannot get past.
    async fn folder_exists(
        &self,
        client: &Client,
        parent: &str,
        name: &str,
        force_refresh: bool,
    ) -> Result<bool> {
        let entries = client
            .list_folder(parent, force_refresh)
            .await
            .map_err(|error| attempt_error(call_failure(&error, "list folders")))?;
        match entries.iter().find(|entry| entry.name == name) {
            Some(entry) if entry.is_directory => Ok(true),
            Some(_) => Err(CoreError::NonRetryablePipeline(format!(
                "{} is a file in CloudDrive2, not a folder",
                join_path(parent, name)
            ))),
            None => Ok(false),
        }
    }
}

#[async_trait]
impl NetdiskUploadBackend for CloudDrive2Job {
    type AttemptLease = ();
    type AttemptSession = Session;

    fn progress_kind(&self) -> ProgressKind {
        ProgressKind::CloudDrive2
    }

    fn label(&self) -> &'static str {
        LABEL
    }

    fn policy_label(&self) -> &'static str {
        "skip"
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
    ) -> Result<((), Session)> {
        let store = self
            .store
            .clone()
            .ok_or_else(|| CoreError::Configuration(NOT_CONNECTED.to_owned()))?;
        let connection = store
            .load()
            .await?
            .ok_or_else(|| CoreError::Configuration(NOT_CONNECTED.to_owned()))?;
        if connection.device_id.is_empty() {
            return Err(CoreError::Configuration(
                "The saved CloudDrive2 connection has no device id; connect CloudDrive2 again"
                    .to_owned(),
            ));
        }
        let client = client_for(&connection)?.with_timeouts(self.settings.timeouts);
        let server = client.server().as_str().to_owned();

        // `GetSystemInfo` and `GetApiTokenInfo` need no token, so a rejected
        // token shows on the first listing below.
        let status = probe_client(&client).await;
        let problem = status.error.as_deref().unwrap_or("unknown problem");
        if !status.reachable || !status.server_ready {
            return Err(CoreError::Other(format!("{problem} ({server})")));
        }
        if !status.cd2_logged_in {
            return Err(CoreError::NonRetryablePipeline(format!(
                "{problem}; sign in to CloudDrive2 at {server}"
            )));
        }
        if !status.missing_permissions.is_empty() {
            ctx.warn(format!(
                "The CloudDrive2 API token may lack permissions the upload needs: {}",
                status.missing_permissions.join(", ")
            ));
        }

        self.prepare_destination(&client, ctx).await?;
        let snapshot = client
            .list_folder(&self.remote_dir, true)
            .await
            .map_err(|error| attempt_error(call_failure(&error, "list the destination folder")))?
            .into_iter()
            .map(|entry| (entry.name.clone(), entry))
            .collect();
        let channel = client
            .open_channel(&connection.device_id)
            .await
            .map_err(|error| attempt_error(channel_failure(&error)))?;

        info!(server = %server, remote_dir = %self.remote_dir, "CloudDrive2 upload attempt ready");
        ctx.info(format!(
            "Uploading to CloudDrive2 folder {} on {server}",
            self.remote_dir
        ));
        Ok((
            (),
            Session {
                client,
                server,
                device_id: connection.device_id,
                channel: Some(channel),
                snapshot,
                task_list_denied: false,
                task_cancel_denied: false,
            },
        ))
    }

    fn session_account(&self, session: &Session) -> Option<UploadAccount> {
        // The same path on another server is another place. The token's root
        // folder is left out of the key: it is unknown whenever CloudDrive2
        // does not describe the token, so it could differ between attempts
        // and drop files already confirmed.
        Some(UploadAccount::Key(session.server.clone()))
    }

    fn plan_chunks(&self, pending: &[String], _ctx: &ProcessorContext) -> Vec<Vec<String>> {
        // One file per chunk: each outcome is recorded as soon as it is known,
        // and the job's cancellation is checked between files.
        pending.iter().map(|path| vec![path.clone()]).collect()
    }

    async fn upload_chunk(
        &mut self,
        request: ChunkRequest<'_, Session, ()>,
    ) -> Result<ChunkReport> {
        let ChunkRequest {
            session,
            files,
            remote_dir,
            counts,
            ctx,
            ..
        } = request;
        let mut report = ChunkReport {
            unresolved_reason: "CloudDrive2 reported no outcome".to_owned(),
            ..ChunkReport::default()
        };
        for path in files {
            let outcome = upload_file(session, &self.settings, ctx, counts, path, remote_dir).await;
            match outcome {
                FileOutcome::Completed(remote) => {
                    report.completed.insert(path.clone(), Some(remote));
                }
                FileOutcome::Skipped(reason) => {
                    report.skipped.insert(path.clone(), reason);
                }
                FileOutcome::Failed(error) => {
                    report.failed.insert(path.clone(), error);
                }
                FileOutcome::Permanent(error) => {
                    report.permanent.insert(path.clone(), error);
                }
                FileOutcome::Fatal(error) => {
                    report.fatal_error = Some(error);
                    break;
                }
                FileOutcome::Cancelled => {
                    return Err(CoreError::Other(format!("{LABEL} upload cancelled")));
                }
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests;
