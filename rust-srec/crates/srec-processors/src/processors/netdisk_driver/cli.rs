//! Chunk hooks for netdisk backends that shell out to an `upload` CLI
//! (BaiduPCS-Go and Aliyunpan): command-line argument chunking, live progress
//! from the CLI's output, and per-file outcomes resolved from its marker
//! lines.

use std::sync::Arc;

use async_trait::async_trait;
use tokio::process::Command;

use super::{ChunkReport, ChunkRequest, NetdiskUploadBackend};
use crate::processors::traits::ProcessorContext;
use crate::processors::upload_fs::chunk_by_argument_budget;
use crate::processors::upload_runner::{NetdiskCliDialect, UploadTracker};
use crate::processors::utils::CommandOutput;
use srec_core::CoreResult as Result;

/// The CLI side of a backend whose chunks are `upload` invocations.
#[async_trait]
pub(in crate::processors) trait NetdiskCliBackend:
    NetdiskUploadBackend + Sync
{
    fn dialect(&self) -> NetdiskCliDialect;
    /// Bytes of local paths one invocation may carry.
    fn upload_args_budget(&self) -> usize;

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

    /// Inspect a lossless hard-auth error captured from a chunk's live stream
    /// to abort remaining chunks and attempts as `NonRetryablePipeline`.
    fn detect_fatal_chunk_error(&self, _fatal_auth_error: Option<&str>) -> Option<String> {
        None
    }
}

/// [`NetdiskUploadBackend::plan_chunks`] for a CLI backend: runs of paths
/// that fit one command line.
pub(in crate::processors) fn plan_cli_chunks<B: NetdiskCliBackend>(
    backend: &B,
    pending: &[String],
    ctx: &ProcessorContext,
) -> Vec<Vec<String>> {
    let chunks = chunk_by_argument_budget(pending, backend.upload_args_budget());
    if chunks.len() > 1 {
        ctx.info(format!(
            "Uploading {} file(s) in {} {} invocations to stay within the command-line length limit",
            pending.len(),
            chunks.len(),
            backend.label()
        ));
    }
    chunks
}

/// [`NetdiskUploadBackend::upload_chunk`] for a CLI backend: one `upload`
/// invocation whose marker lines give each file's outcome.
///
/// A command that cannot be built ends the job with its error; one that cannot
/// run fails every file of the chunk for this attempt.
pub(in crate::processors) async fn run_cli_chunk<B: NetdiskCliBackend>(
    backend: &B,
    request: ChunkRequest<'_, B::AttemptSession, B::AttemptLease>,
) -> Result<ChunkReport> {
    let ChunkRequest {
        session,
        lease,
        files,
        remote_dir,
        counts,
        file_sizes,
        ctx,
    } = request;
    let label = backend.label();
    let command = backend
        .build_upload_command(session, files, remote_dir, ctx)
        .await?;
    let tracker = Arc::new(UploadTracker::new(
        backend.dialect(),
        ctx.progress.clone(),
        counts,
        files,
        file_sizes,
    ));
    let output = match tracker
        .report_while(backend.run_command(command, ctx, tracker.clone(), lease))
        .await
    {
        Ok(output) => output,
        Err(error) => {
            let message = format!("Failed to execute {label}: {error}");
            return Ok(ChunkReport {
                failed: files
                    .iter()
                    .map(|path| (path.clone(), message.clone()))
                    .collect(),
                ..ChunkReport::default()
            });
        }
    };

    let exit_code = output.status.code().unwrap_or(-1);
    let fatal_error = backend.detect_fatal_chunk_error(tracker.fatal_auth_error().as_deref());
    let outcomes = tracker.take_outcomes();
    let mut report = ChunkReport {
        completed: outcomes.completed,
        skipped: outcomes.skipped,
        failed: outcomes.failed,
        permanent: outcomes.permanent,
        logs: output.logs,
        fatal_error,
        unresolved_reason: format!(
            "no per-file outcome reported by {label} (exit code {exit_code})"
        ),
    };
    if report.fatal_error.is_some() {
        return Ok(report);
    }

    // Path-echo mismatch escape hatch: when the invocation ended cleanly with
    // no failure markers and enough unmatched success markers to cover every
    // unresolved input, attribute them.
    let unresolved: Vec<&String> = files
        .iter()
        .filter(|path| {
            !report.permanent.contains_key(*path)
                && !report.failed.contains_key(*path)
                && !report.skipped.contains_key(*path)
                && !report.completed.contains_key(*path)
        })
        .collect();
    let attributable = !unresolved.is_empty()
        && outcomes.finished
        && output.status.success()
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
            report.completed.insert(path.clone(), None);
        }
    }
    Ok(report)
}
