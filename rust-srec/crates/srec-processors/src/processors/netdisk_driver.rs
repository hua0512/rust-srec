//! Shared batch-upload driver for netdisk CLI processors (`BaiduPcsProcessor`
//! and `AliyunPanProcessor`).
//!
//! Both tools share identical batch semantics: retry resume over already-removed
//! sources, destination placeholder expansion, remote filename collision checks,
//! workflow-step retry deferral, per-attempt account verification, carry-forward
//! and in-run revalidation bound to `(account, local_file_fingerprint)`,
//! command-line argument chunking, marker-based outcome reconciliation,
//! partial-failure reporting, and fingerprint-verified source cleanup.
//!
//! Provider-specific concerns (locking model, automatic re-login vs drive
//! resolution, CLI flags, fatal mid-chunk auth detection, and extra metadata
//! fields) live behind [`NetdiskUploadBackend`].

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use tokio::process::Command;
use tracing::{error, info};

use super::traits::{
    ConfirmedUpload, LocalFileFingerprint, ProcessorContext, ProcessorInput, ProcessorOutput,
    TimeAnchor, UploadAccount,
};
use super::upload_fs::{
    build_skipped_inputs, build_upload_results, chunk_by_argument_budget, computed_remote_path,
    determine_remote_destination, ensure_unique_remote_filenames, local_file_fingerprint,
    normalize_remote_path, verify_and_remove_source,
};
use super::upload_runner::{NetdiskCliDialect, UploadCounts, UploadTracker};
use super::utils::CommandOutput;
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{JobLogEntry, ProgressKind};

/// Upper bound on configured retry attempts, guarding against runaway configs
/// re-spawning large uploads dozens of times.
pub(super) const MAX_ATTEMPTS_CAP: u32 = 10;

/// Provider-specific hooks for [`run_netdisk_upload`].
#[async_trait]
pub(super) trait NetdiskUploadBackend: Send {
    type AttemptLease: Send + Sync;
    type AttemptSession: Send;

    fn dialect(&self) -> NetdiskCliDialect;
    fn progress_kind(&self) -> ProgressKind;
    /// Display name used in logs and errors (`"BaiduPCS-Go"` / `"Aliyunpan"`).
    fn label(&self) -> &'static str;
    fn policy_label(&self) -> &'static str;
    fn destination_root(&self) -> Option<&str>;
    fn time_anchor(&self) -> TimeAnchor;
    fn max_retries(&self) -> u32;
    fn remove_source_after_upload(&self) -> bool;
    fn upload_args_budget(&self) -> usize;

    /// Acquire the provider's CLI lock/lease and probe the active session for
    /// this attempt (including any pre-attempt re-login or drive resolution).
    async fn begin_attempt(
        &mut self,
        attempt: u32,
        ctx: &ProcessorContext,
    ) -> Result<(Self::AttemptLease, Self::AttemptSession)>;

    /// Account identity binding confirmed/skipped files across retries.
    /// Returning `None` fails closed (nothing is carried forward or retained).
    fn session_account(&self, session: &Self::AttemptSession) -> Option<UploadAccount>;

    /// Assemble the `upload` CLI invocation for one argument-budget chunk.
    async fn build_upload_command(
        &self,
        session: &Self::AttemptSession,
        chunk: &[String],
        remote_dir: &str,
        ctx: &ProcessorContext,
    ) -> Result<Command>;

    /// Execute `command` under `lease` with live progress fed into `tracker`.
    async fn run_command(
        &self,
        command: Command,
        ctx: &ProcessorContext,
        tracker: Arc<UploadTracker>,
        lease: &Self::AttemptLease,
    ) -> Result<CommandOutput>;

    /// Whether a previously confirmed `prior_remote` path still satisfies this
    /// attempt's destination (`remote_dir` / `expected_remote`).
    ///
    /// Exact normalized path match by default; backends with server-side
    /// auto-rename override this to accept any direct child of `remote_dir`.
    fn prior_remote_matches(
        &self,
        prior_remote: &str,
        _remote_dir: &str,
        expected_remote: &str,
    ) -> bool {
        normalize_remote_path(prior_remote) == expected_remote
    }

    /// Inspect a lossless hard-auth error captured from a chunk's live stream
    /// to abort remaining chunks and attempts as `NonRetryablePipeline`.
    fn detect_fatal_chunk_error(&self, _fatal_auth_error: Option<&str>) -> Option<String> {
        None
    }

    /// Additional provider-specific metadata key-value pairs merged into
    /// `ProcessorOutput::metadata`.
    fn extra_metadata(&self) -> Vec<(&'static str, serde_json::Value)> {
        Vec::new()
    }
}

/// A confirmed upload or benign skip bound to the account and local file
/// fingerprint observed during the run.
struct VerifiedEntry {
    /// Remote path (for `completed`) or skip reason detail (for `skipped`).
    value: String,
    /// Destination account identity; `None` only when an unauthenticated/failed
    /// probe prevented binding or for inputs already absent on retry resume.
    account: Option<UploadAccount>,
    /// Local file version verified before and after transfer; `None` only for
    /// inputs already absent on retry resume.
    fingerprint: Option<LocalFileFingerprint>,
}

impl AsRef<str> for VerifiedEntry {
    fn as_ref(&self) -> &str {
        &self.value
    }
}

enum VerifiedOutcome {
    Completed(String),
    Skipped(String),
}

impl VerifiedOutcome {
    fn label(&self) -> &'static str {
        match self {
            Self::Completed(_) => "completed",
            Self::Skipped(_) => "skipped",
        }
    }
}

struct NetdiskBatchState {
    kind: ProgressKind,
    label: &'static str,
    remote_dir: String,
    job_inputs: Vec<String>,
    file_sizes: HashMap<String, u64>,
    total_input_size: u64,
    resumed: Vec<String>,
    pending: Vec<String>,
    completed: HashMap<String, VerifiedEntry>,
    skipped: HashMap<String, VerifiedEntry>,
    permanent: HashMap<String, String>,
    last_errors: HashMap<String, String>,
    logs: Vec<JobLogEntry>,
    attempts_used: u32,
    prior_carry_applied: bool,
}

impl NetdiskBatchState {
    async fn init(
        input: &ProcessorInput,
        ctx: &ProcessorContext,
        backend: &impl NetdiskUploadBackend,
    ) -> Result<Self> {
        let (pending, resumed) = if backend.remove_source_after_upload() && ctx.is_retry {
            super::inputs::partition_absent_inputs(&input.inputs).await
        } else {
            super::utils::ensure_inputs_exist(&input.inputs).await?;
            (input.inputs.clone(), Vec::new())
        };

        let remote_dir =
            determine_remote_destination(input, backend.destination_root(), backend.time_anchor());
        // `upload` places every input directly under `remote_dir`, so duplicate
        // basenames (e.g. fan-in from two branches) would collide remotely.
        ensure_unique_remote_filenames(&pending, &remote_dir)?;

        let file_sizes = super::inputs::input_size_map(&pending).await;
        let total_input_size = file_sizes.values().copied().sum::<u64>();
        let job_inputs = pending.clone();

        let completed = resumed
            .iter()
            .map(|path| {
                (
                    path.clone(),
                    VerifiedEntry {
                        value: computed_remote_path(&remote_dir, path),
                        account: None,
                        fingerprint: None,
                    },
                )
            })
            .collect();

        let label = backend.label();
        if !resumed.is_empty() {
            info!(
                tool = label,
                resumed = resumed.len(),
                pending = pending.len(),
                "Netdisk upload resuming; absent sources treated as previously uploaded"
            );
            ctx.info(format!(
                "Resuming {label} upload with {} pending input(s); {} input(s) were already uploaded and removed",
                pending.len(),
                resumed.len()
            ));
        }

        Ok(Self {
            kind: backend.progress_kind(),
            label,
            remote_dir,
            job_inputs,
            file_sizes,
            total_input_size,
            resumed,
            pending,
            completed,
            skipped: HashMap::new(),
            permanent: HashMap::new(),
            last_errors: HashMap::new(),
            logs: Vec::new(),
            attempts_used: 0,
            prior_carry_applied: false,
        })
    }

    fn counts(&self) -> UploadCounts {
        UploadCounts::of_job(
            self.kind,
            &self.job_inputs,
            &self.file_sizes,
            &self.completed,
            &self.skipped,
            &self.permanent,
        )
    }

    fn has_partial_progress(&self) -> bool {
        !self.completed.is_empty() || !self.skipped.is_empty()
    }

    /// Carry forward files confirmed by an earlier job attempt only when
    /// destination account, remote destination policy, and local file
    /// fingerprint all match.
    async fn carry_forward_prior<B: NetdiskUploadBackend>(
        &mut self,
        ctx: &ProcessorContext,
        backend: &B,
        account: Option<&UploadAccount>,
    ) {
        if !ctx.is_retry || self.prior_carry_applied {
            return;
        }
        self.prior_carry_applied = true;
        let (Some(account), false) = (account, ctx.prior_completed_uploads.is_empty()) else {
            return;
        };

        let mut carried = Vec::new();
        for path in &self.pending {
            let expected_remote = computed_remote_path(&self.remote_dir, path);
            let Some(prior) = ctx.prior_completed_uploads.get(path) else {
                continue;
            };
            if !prior.matches_account(account)
                || !backend.prior_remote_matches(
                    &prior.remote_path,
                    &self.remote_dir,
                    &expected_remote,
                )
            {
                continue;
            }
            if local_file_fingerprint(Path::new(path)).await == Some(prior.fingerprint) {
                carried.push((
                    path.clone(),
                    normalize_remote_path(&prior.remote_path),
                    prior.fingerprint,
                ));
            }
        }
        if carried.is_empty() {
            return;
        }

        let carried_set: HashSet<&str> = carried.iter().map(|(p, _, _)| p.as_str()).collect();
        self.pending.retain(|p| !carried_set.contains(p.as_str()));
        let previously_completed = carried.len();
        for (path, remote, fingerprint) in carried {
            self.completed.insert(
                path,
                VerifiedEntry {
                    value: remote,
                    account: Some(account.clone()),
                    fingerprint: Some(fingerprint),
                },
            );
        }
        info!(
            tool = self.label,
            previously_completed,
            pending = self.pending.len(),
            "Netdisk retry carrying forward previously confirmed uploads"
        );
        ctx.info(format!(
            "Carrying forward {previously_completed} file(s) already uploaded in an earlier attempt; {} remain pending",
            self.pending.len()
        ));
        ctx.progress.report(self.counts().snapshot());
    }

    /// Revalidate retained `completed` and `skipped` entries after in-run
    /// backoff so a concurrent account/drive switch or local file modification
    /// forces a fresh upload instead of trusting stale state.
    async fn revalidate_retained(
        &mut self,
        all_inputs: &[String],
        current_account: Option<&UploadAccount>,
    ) {
        let mut invalidated = HashSet::new();
        retain_valid_entries(
            &mut self.completed,
            &self.resumed,
            current_account,
            &mut invalidated,
        )
        .await;
        retain_valid_entries(&mut self.skipped, &[], current_account, &mut invalidated).await;

        if !invalidated.is_empty() {
            let mut requeued: Vec<String> = all_inputs
                .iter()
                .filter(|path| invalidated.contains(*path))
                .cloned()
                .collect();
            requeued.extend(std::mem::take(&mut self.pending));
            self.pending = requeued;
        }
    }

    /// Verify that `path` was not modified during the upload invocation before
    /// recording it as completed or skipped; returns `None` when recorded, or
    /// `Some(path)` to re-queue it on mismatch.
    async fn verify_and_record(
        &mut self,
        path: String,
        outcome: VerifiedOutcome,
        expected_fp: Option<LocalFileFingerprint>,
        account: Option<&UploadAccount>,
        ctx: &ProcessorContext,
    ) -> Option<String> {
        if let Some(fp) = expected_fp
            && local_file_fingerprint(Path::new(&path)).await == Some(fp)
        {
            match outcome {
                VerifiedOutcome::Completed(value) => {
                    self.completed.insert(
                        path,
                        VerifiedEntry {
                            value,
                            account: account.cloned(),
                            fingerprint: Some(fp),
                        },
                    );
                }
                VerifiedOutcome::Skipped(value) => {
                    self.skipped.insert(
                        path,
                        VerifiedEntry {
                            value,
                            account: account.cloned(),
                            fingerprint: Some(fp),
                        },
                    );
                }
            }
            None
        } else {
            ctx.warn(format!(
                "Local file {path} changed during upload; re-queuing instead of treating it as {}",
                outcome.label()
            ));
            self.last_errors
                .insert(path.clone(), "local file changed during upload".to_string());
            Some(path)
        }
    }

    fn build_metadata(
        &self,
        batch_size: usize,
        backend: &impl NetdiskUploadBackend,
        removed_sources: usize,
        failed: Option<usize>,
    ) -> String {
        let mut map = serde_json::Map::new();
        map.insert("batch_size".into(), batch_size.into());
        map.insert("remote_dir".into(), self.remote_dir.clone().into());
        map.insert("policy".into(), backend.policy_label().into());
        for (key, value) in backend.extra_metadata() {
            map.insert(key.into(), value);
        }
        map.insert("attempts".into(), self.attempts_used.into());
        map.insert("resumed_inputs".into(), self.resumed.len().into());
        map.insert("removed_sources".into(), removed_sources.into());
        map.insert("skipped".into(), self.skipped.len().into());
        if let Some(failed) = failed {
            map.insert("failed".into(), failed.into());
        }
        serde_json::Value::Object(map).to_string()
    }

    fn into_failure_result(
        self,
        input: &ProcessorInput,
        backend: &impl NetdiskUploadBackend,
        duration_secs: f64,
    ) -> Result<ProcessorOutput> {
        let all_permanent = !self.permanent.is_empty()
            && self
                .pending
                .iter()
                .all(|path| self.permanent.contains_key(path));
        let detail = self
            .pending
            .iter()
            .map(|path| {
                format!(
                    "{path}: {}",
                    self.last_errors
                        .get(path)
                        .map(String::as_str)
                        .unwrap_or("unknown error")
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        error!(
            tool = self.label,
            failed = self.pending.len(),
            completed = self.completed.len(),
            attempts = self.attempts_used,
            "Netdisk upload failed"
        );
        if !self.has_partial_progress() {
            let message = format!(
                "{} upload failed for {} file(s) after {} attempt(s): {detail}",
                self.label,
                self.pending.len(),
                self.attempts_used,
            );
            return Err(if all_permanent {
                srec_core::CoreError::NonRetryablePipeline(message)
            } else {
                srec_core::CoreError::Other(message)
            });
        }

        let uploads = build_upload_results(
            input,
            &self.completed,
            &self.skipped,
            &self.last_errors,
            &self.file_sizes,
            &self.remote_dir,
        );
        let confirmed_uploads: HashMap<String, ConfirmedUpload> = self
            .completed
            .iter()
            .filter_map(|(path, entry)| {
                let account = entry.account.as_ref()?;
                let fingerprint = entry.fingerprint?;
                Some((
                    path.clone(),
                    ConfirmedUpload::from_account(entry.value.clone(), account, fingerprint),
                ))
            })
            .collect();
        let metadata =
            self.build_metadata(input.inputs.len(), backend, 0, Some(self.pending.len()));

        Ok(ProcessorOutput {
            outputs: input
                .inputs
                .iter()
                .filter(|path| !self.resumed.contains(*path))
                .cloned()
                .collect(),
            duration_secs,
            metadata: Some(metadata),
            items_produced: vec![],
            input_size_bytes: Some(self.total_input_size),
            output_size_bytes: None,
            failed_inputs: self
                .pending
                .iter()
                .map(|path| {
                    (
                        path.clone(),
                        self.last_errors
                            .get(path)
                            .cloned()
                            .unwrap_or_else(|| "unknown error".to_string()),
                    )
                })
                .collect(),
            succeeded_inputs: input
                .inputs
                .iter()
                .filter(|path| self.completed.contains_key(*path))
                .cloned()
                .collect(),
            skipped_inputs: build_skipped_inputs(input, &self.skipped, |_| false),
            uploads,
            confirmed_uploads,
            logs: self.logs,
            non_retryable: all_permanent,
        })
    }

    async fn cleanup_and_finish(
        self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
        backend: &impl NetdiskUploadBackend,
        start: Instant,
    ) -> ProcessorOutput {
        let mut removed: HashSet<String> = self.resumed.iter().cloned().collect();
        if backend.remove_source_after_upload() {
            for path in &input.inputs {
                let Some(entry) = self.completed.get(path) else {
                    continue;
                };
                if removed.contains(path) {
                    continue;
                }
                let Some(expected_fp) = entry.fingerprint else {
                    ctx.warn(format!(
                        "Skipping source removal for {path}: local file version could not be verified"
                    ));
                    continue;
                };
                if verify_and_remove_source(path, expected_fp, ctx).await {
                    removed.insert(path.clone());
                }
            }
        }

        let uploads = build_upload_results(
            input,
            &self.completed,
            &self.skipped,
            &self.last_errors,
            &self.file_sizes,
            &self.remote_dir,
        );
        let duration_secs = start.elapsed().as_secs_f64();
        let metadata = self.build_metadata(input.inputs.len(), backend, removed.len(), None);
        info!(
            tool = self.label,
            files = input.inputs.len(),
            skipped = self.skipped.len(),
            attempts = self.attempts_used,
            "Netdisk upload completed in {duration_secs:.2}s"
        );

        ProcessorOutput {
            outputs: input
                .inputs
                .iter()
                .filter(|path| !removed.contains(*path))
                .cloned()
                .collect(),
            duration_secs,
            metadata: Some(metadata),
            items_produced: vec![],
            input_size_bytes: Some(self.total_input_size),
            output_size_bytes: None,
            failed_inputs: vec![],
            succeeded_inputs: input.inputs.clone(),
            skipped_inputs: build_skipped_inputs(input, &self.skipped, |path| {
                !removed.contains(path)
            }),
            uploads,
            confirmed_uploads: HashMap::new(),
            logs: self.logs,
            non_retryable: false,
        }
    }
}

async fn retain_valid_entries(
    entries: &mut HashMap<String, VerifiedEntry>,
    exempt: &[String],
    current_account: Option<&UploadAccount>,
    invalidated: &mut HashSet<String>,
) {
    let paths: Vec<String> = entries
        .keys()
        .filter(|path| !exempt.contains(*path))
        .cloned()
        .collect();
    for path in paths {
        let Some(entry) = entries.get(&path) else {
            continue;
        };
        let same_account = matches!(
            (entry.account.as_ref(), current_account),
            (Some(prev), Some(curr)) if prev == curr
        );
        let same_file = match entry.fingerprint {
            Some(expected_fp) => {
                local_file_fingerprint(Path::new(&path)).await == Some(expected_fp)
            }
            None => false,
        };
        if !same_account || !same_file {
            entries.remove(&path);
            invalidated.insert(path);
        }
    }
}

/// Run a complete netdisk batch upload job driven by `backend`.
pub(super) async fn run_netdisk_upload(
    input: &ProcessorInput,
    ctx: &ProcessorContext,
    mut backend: impl NetdiskUploadBackend,
    start: Instant,
) -> Result<ProcessorOutput> {
    let mut state = NetdiskBatchState::init(input, ctx, &backend).await?;
    let label = backend.label();
    let dialect = backend.dialect();
    let configured_attempts = backend.max_retries().clamp(1, MAX_ATTEMPTS_CAP);
    let attempts_max = if ctx.has_step_retry {
        if configured_attempts > 1 {
            info!(
                job_id = %ctx.job_id,
                tool = label,
                configured_attempts,
                "Workflow step retry policy is active; deferring netdisk retries to the DAG scheduler"
            );
        }
        1
    } else {
        configured_attempts
    };

    info!(
        tool = label,
        files = state.pending.len(),
        remote_dir = %state.remote_dir,
        policy = backend.policy_label(),
        "Netdisk upload starting"
    );

    'attempts: for attempt in 0..attempts_max {
        if state.pending.is_empty() {
            break;
        }
        if ctx.cancellation_token.is_cancelled() {
            return Err(srec_core::CoreError::Other(format!(
                "{label} upload cancelled"
            )));
        }
        if attempt > 0 {
            info!(
                tool = label,
                attempt = attempt + 1,
                "Retrying netdisk upload"
            );
            super::utils::wait_to_retry(
                ctx,
                backend.progress_kind(),
                attempt,
                attempts_max,
                &format!(
                    "{label} upload attempt {attempt} of {attempts_max} left {} file(s) not uploaded",
                    state.pending.len()
                ),
            )
            .await;
        }
        state.attempts_used = attempt + 1;
        ctx.progress.report(state.counts().snapshot());

        let (lease, session) = match backend.begin_attempt(attempt, ctx).await {
            Ok(pair) => pair,
            Err(err @ srec_core::CoreError::NonRetryablePipeline(_))
                if state.has_partial_progress() =>
            {
                let msg = err.to_string();
                for path in std::mem::take(&mut state.pending) {
                    state.permanent.insert(path, msg.clone());
                }
                break 'attempts;
            }
            Err(
                err @ (srec_core::CoreError::NonRetryablePipeline(_)
                | srec_core::CoreError::Validation(_)
                | srec_core::CoreError::Configuration(_)),
            ) => return Err(err),
            Err(err) if ctx.cancellation_token.is_cancelled() => return Err(err),
            Err(err) => {
                let msg = err.to_string();
                for path in &state.pending {
                    state.last_errors.insert(path.clone(), msg.clone());
                }
                continue 'attempts;
            }
        };
        let account = backend.session_account(&session);

        state
            .carry_forward_prior(ctx, &backend, account.as_ref())
            .await;
        if state.pending.is_empty() {
            break;
        }
        if attempt > 0 {
            state
                .revalidate_retained(&input.inputs, account.as_ref())
                .await;
        }

        let chunks = chunk_by_argument_budget(&state.pending, backend.upload_args_budget());
        if chunks.len() > 1 {
            ctx.info(format!(
                "Uploading {} file(s) in {} {label} invocations to stay within the command-line length limit",
                state.pending.len(),
                chunks.len()
            ));
        }

        let mut still_pending = Vec::new();
        let mut chunks_iter = chunks.into_iter();
        while let Some(chunk) = chunks_iter.next() {
            if ctx.cancellation_token.is_cancelled() {
                return Err(srec_core::CoreError::Other(format!(
                    "{label} upload cancelled"
                )));
            }
            let mut chunk_fingerprints = HashMap::with_capacity(chunk.len());
            for path in &chunk {
                if let Some(fp) = local_file_fingerprint(Path::new(path)).await {
                    chunk_fingerprints.insert(path.clone(), fp);
                }
            }

            let cmd = backend
                .build_upload_command(&session, &chunk, &state.remote_dir, ctx)
                .await?;
            let tracker = Arc::new(UploadTracker::new(
                dialect,
                ctx.progress.clone(),
                state.counts(),
                &chunk,
                &state.file_sizes,
            ));
            let command_output = match tracker
                .report_while(backend.run_command(cmd, ctx, tracker.clone(), &lease))
                .await
            {
                Ok(output) => output,
                Err(error) => {
                    let message = format!("Failed to execute {label}: {error}");
                    for path in chunk {
                        state.last_errors.insert(path.clone(), message.clone());
                        still_pending.push(path);
                    }
                    continue;
                }
            };

            let exit_ok = command_output.status.success();
            let exit_code = command_output.status.code().unwrap_or(-1);
            let fatal_chunk_error =
                backend.detect_fatal_chunk_error(tracker.fatal_auth_error().as_deref());
            let outcomes = tracker.take_outcomes();
            state.logs.extend(command_output.logs);

            let mut unresolved = Vec::new();
            for path in chunk {
                if let Some(error) = outcomes.permanent.get(&path) {
                    state.permanent.insert(path, error.clone());
                } else if let Some(error) = outcomes.failed.get(&path) {
                    state.last_errors.insert(path.clone(), error.clone());
                    still_pending.push(path);
                } else if let Some(reason) = outcomes.skipped.get(&path) {
                    let expected_fp = chunk_fingerprints.get(&path).copied();
                    if let Some(requeue) = state
                        .verify_and_record(
                            path,
                            VerifiedOutcome::Skipped(reason.clone()),
                            expected_fp,
                            account.as_ref(),
                            ctx,
                        )
                        .await
                    {
                        still_pending.push(requeue);
                    }
                } else if let Some(remote) = outcomes.completed.get(&path) {
                    let remote = remote
                        .as_deref()
                        .map(normalize_remote_path)
                        .unwrap_or_else(|| computed_remote_path(&state.remote_dir, &path));
                    let expected_fp = chunk_fingerprints.get(&path).copied();
                    if let Some(requeue) = state
                        .verify_and_record(
                            path,
                            VerifiedOutcome::Completed(remote),
                            expected_fp,
                            account.as_ref(),
                            ctx,
                        )
                        .await
                    {
                        still_pending.push(requeue);
                    }
                } else {
                    unresolved.push(path);
                }
            }

            if let Some(fatal_msg) = fatal_chunk_error {
                for path in unresolved
                    .into_iter()
                    .chain(still_pending.drain(..))
                    .chain(chunks_iter.flatten())
                {
                    state.permanent.insert(path, fatal_msg.clone());
                }
                state.pending.clear();
                break 'attempts;
            }

            if !unresolved.is_empty() {
                // Path-echo mismatch escape hatch: when the invocation ended
                // cleanly with no failure markers and enough unmatched success
                // markers to cover every unresolved input, attribute them.
                let attributable = outcomes.finished
                    && exit_ok
                    && !outcomes.saw_failure_table
                    && outcomes.orphan_failures == 0
                    && outcomes.orphan_successes == unresolved.len();
                if attributable {
                    ctx.warn(format!(
                        "{label} reported {} unmatched success marker(s); treating {} remaining input(s) as uploaded",
                        outcomes.orphan_successes,
                        unresolved.len()
                    ));
                    for path in unresolved {
                        let remote = computed_remote_path(&state.remote_dir, &path);
                        let expected_fp = chunk_fingerprints.get(&path).copied();
                        if let Some(requeue) = state
                            .verify_and_record(
                                path,
                                VerifiedOutcome::Completed(remote),
                                expected_fp,
                                account.as_ref(),
                                ctx,
                            )
                            .await
                        {
                            still_pending.push(requeue);
                        }
                    }
                } else {
                    let message =
                        format!("no per-file outcome reported by {label} (exit code {exit_code})");
                    for path in unresolved {
                        state.last_errors.insert(path.clone(), message.clone());
                        still_pending.push(path);
                    }
                }
            }
        }

        state.pending = still_pending;
    }

    if !state.permanent.is_empty() {
        state.last_errors.extend(
            state
                .permanent
                .iter()
                .map(|(path, error)| (path.clone(), error.clone())),
        );
        state.pending = input
            .inputs
            .iter()
            .filter(|path| state.pending.contains(*path) || state.permanent.contains_key(*path))
            .cloned()
            .collect();
    }

    if !state.pending.is_empty() {
        return state.into_failure_result(input, &backend, start.elapsed().as_secs_f64());
    }

    Ok(state.cleanup_and_finish(input, ctx, &backend, start).await)
}
