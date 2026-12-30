//! Delete processor for file cleanup operations.
//!
//! This processor handles file deletion with retry logic for locked files.
//!

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use tokio::fs;
use tokio::time::sleep;
use tracing::{debug, error, info, warn};

use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
};
use super::utils::parse_config_or_default;
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileFlow, JobLogEntry, Needs, ProcessorContract, Produces, SkipReason, SkippedInput,
};
use srec_core::utils::fs::path_dedup_key;

/// Default maximum retry attempts for locked files.
fn default_max_retries() -> u32 {
    3
}

/// Default base delay between retries in milliseconds.
fn default_retry_delay_ms() -> u64 {
    100
}

/// Configuration for delete operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteConfig {
    /// Maximum retry attempts for locked files.
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,

    /// Base delay between retries in milliseconds.
    /// Uses exponential backoff: delay * 2^attempt
    #[serde(default = "default_retry_delay_ms")]
    pub retry_delay_ms: u64,

    /// Also delete files the paired-segment pipeline made. Defaults to false,
    /// so a session-complete step that clears away the recordings keeps the
    /// videos made from them.
    #[serde(default)]
    pub include_paired_outputs: bool,
}

impl Default for DeleteConfig {
    fn default() -> Self {
        Self {
            max_retries: default_max_retries(),
            retry_delay_ms: default_retry_delay_ms(),
            include_paired_outputs: false,
        }
    }
}

/// Processor for deleting files with retry logic.
///
/// Handles file deletion with:
/// - Retry with exponential backoff for locked files
/// - Warning log for non-existent files
/// - Error reporting after all retries fail
pub struct DeleteProcessor;

impl DeleteProcessor {
    /// Create a new delete processor.
    pub fn new() -> Self {
        Self
    }

    /// Check if an error indicates the file is locked/in use.
    fn is_file_locked_error(error: &std::io::Error) -> bool {
        // Windows: ERROR_SHARING_VIOLATION = 32, ERROR_LOCK_VIOLATION = 33
        // Unix: EBUSY = 16, ETXTBSY = 26
        matches!(
            error.raw_os_error(),
            Some(32) | Some(33) | Some(16) | Some(26)
        ) || error.to_string().to_lowercase().contains("being used")
            || error.to_string().to_lowercase().contains("locked")
            || error.to_string().to_lowercase().contains("busy")
    }

    /// The inputs the paired-segment pipeline made, which stay unless the
    /// config includes them.
    fn kept_inputs(input: &ProcessorInput, config: &DeleteConfig) -> HashSet<String> {
        if config.include_paired_outputs {
            return HashSet::new();
        }
        let paired: HashSet<String> = input
            .manifest
            .iter()
            .flat_map(|manifest| manifest.paired_inputs())
            .map(path_dedup_key)
            .collect();
        input
            .inputs
            .iter()
            .filter(|path| paired.contains(&path_dedup_key(path)))
            .cloned()
            .collect()
    }

    /// Attempt to delete a file with retry logic for locked files.
    async fn delete_with_retry(
        &self,
        path: &Path,
        config: &DeleteConfig,
        logs: &mut Vec<srec_core::domain::processor::JobLogEntry>,
    ) -> srec_core::CoreResult<()> {
        let mut last_error: Option<std::io::Error> = None;

        for attempt in 0..=config.max_retries {
            match fs::remove_file(path).await {
                Ok(()) => {
                    if attempt > 0 {
                        let msg = format!(
                            "File deleted successfully after {} retries: {:?}",
                            attempt, path
                        );
                        debug!("{}", msg);
                        logs.push(JobLogEntry::debug(msg));
                    }
                    return Ok(());
                }
                Err(e) => {
                    // Check if file is locked and we should retry
                    if Self::is_file_locked_error(&e) && attempt < config.max_retries {
                        let delay = super::utils::retry_delay(config.retry_delay_ms, attempt);
                        let msg = format!(
                            "File is locked, retrying in {}ms (attempt {}/{}): {:?}",
                            delay.as_millis(),
                            attempt + 1,
                            config.max_retries,
                            path
                        );
                        warn!("{}", msg);
                        logs.push(JobLogEntry::warn(msg));

                        sleep(delay).await;
                        last_error = Some(e);
                    } else {
                        // Not a locked file error or max retries reached
                        last_error = Some(e);
                        break;
                    }
                }
            }
        }

        // All retries exhausted or non-retryable error
        let error = last_error.unwrap_or_else(|| std::io::Error::other("Unknown delete error"));
        Err(srec_core::CoreError::io_path("deleting file", path, error))
    }
}

impl Default for DeleteProcessor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Processor for DeleteProcessor {
    fn contract(&self) -> ProcessorContract {
        ProcessorContract {
            accepts: &[],
            needs: Needs::Single,
            produces: Produces::Nothing,
            passes_on_skipped: false,
            tools: &[],
            checked: true,
        }
    }

    fn file_flow(&self, config: &serde_json::Value) -> FileFlow {
        let config: DeleteConfig = super::utils::step_config(config);
        FileFlow {
            keeps_paired: !config.include_paired_outputs,
            ..FileFlow::of(&self.contract())
        }
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        super::utils::step_config_error::<DeleteConfig>(config).map(ConfigProblem::Ignored)
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Io
    }

    fn job_types(&self) -> Vec<&'static str> {
        vec!["delete", "cleanup"]
    }

    fn name(&self) -> &'static str {
        "DeleteProcessor"
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        let start = std::time::Instant::now();
        let mut logs = Vec::new();

        let config: DeleteConfig =
            parse_config_or_default(input.config.as_deref(), ctx, "delete", Some(&mut logs));

        if input.inputs.is_empty() {
            return Err(srec_core::CoreError::PipelineError(
                "No file path specified for delete".to_string(),
            ));
        }

        let kept = Self::kept_inputs(input, &config);
        if !kept.is_empty() {
            let msg = format!(
                "Keeping {} files made by the paired-segment pipeline",
                kept.len()
            );
            info!("{}", msg);
            logs.push(JobLogEntry::info(msg));
        }
        let mut skipped: Vec<SkippedInput> = Vec::with_capacity(kept.len());
        let mut targets: Vec<&String> = Vec::with_capacity(input.inputs.len());
        for path in &input.inputs {
            if ctx.keeps_source(path).await {
                skipped.push(SkippedInput::new(
                    path.as_str(),
                    SkipReason::KeptFailedSegment,
                    false,
                ));
            } else if kept.contains(path) {
                skipped.push(SkippedInput::new(
                    path.as_str(),
                    SkipReason::KeptPairedOutput,
                    false,
                ));
            } else {
                targets.push(path);
            }
        }

        // Single-input jobs report per-file metadata and deletion logs.
        let kept_count = skipped.len();
        if let ([file_path], 0) = (targets.as_slice(), kept_count) {
            let file_path: &str = file_path;
            let path = Path::new(file_path);

            let start_msg = format!("Deleting file: {}", file_path);
            info!("{}", start_msg);
            logs.push(JobLogEntry::info(start_msg));

            let exists = fs::try_exists(path)
                .await
                .map_err(|error| srec_core::CoreError::io_path("try_exists", path, error))?;
            if !exists {
                let msg = format!(
                    "File does not exist, marking job as completed: {}",
                    file_path
                );
                warn!("{}", msg);
                logs.push(JobLogEntry::warn(msg));

                let duration = start.elapsed().as_secs_f64();
                return Ok(ProcessorOutput {
                    duration_secs: duration,
                    metadata: Some(
                        serde_json::json!({
                            "status": "skipped",
                            "reason": "file_not_found",
                            "path": file_path,
                        })
                        .to_string(),
                    ),
                    succeeded_inputs: vec![file_path.to_string()],
                    skipped_inputs: vec![SkippedInput::new(
                        file_path,
                        SkipReason::FileNotFound,
                        false,
                    )],
                    logs,
                    ..Default::default()
                });
            }

            // Get file size before deletion for metrics
            let file_size = fs::metadata(path).await.map(|m| m.len()).ok();

            // Attempt deletion with retry logic
            return match self.delete_with_retry(path, &config, &mut logs).await {
                Ok(()) => {
                    let duration = start.elapsed().as_secs_f64();
                    let msg = format!(
                        "File deleted successfully in {:.2}s: {}",
                        duration, file_path
                    );
                    info!("{}", msg);
                    logs.push(JobLogEntry::info(msg));

                    Ok(ProcessorOutput {
                        duration_secs: duration,
                        metadata: Some(
                            serde_json::json!({
                                "status": "deleted",
                                "path": file_path,
                                "size_bytes": file_size,
                            })
                            .to_string(),
                        ),
                        input_size_bytes: file_size,
                        output_size_bytes: Some(0),
                        succeeded_inputs: vec![file_path.to_string()],
                        logs,
                        ..Default::default()
                    })
                }
                Err(error) => {
                    let err_detail = format!(
                        "Failed to delete file after {} retries: {} - {}",
                        config.max_retries, file_path, error
                    );
                    error!("{}", err_detail); // Log error for backend
                    logs.push(JobLogEntry::error(err_detail.clone()));

                    Err(srec_core::CoreError::PipelineError(err_detail))
                }
            };
        }

        // Batch behavior: delete all inputs, fail if any deletion fails.
        //
        // Note: avoid per-file success log entries to prevent unbounded log growth for very large
        // batches (session-complete can include many files).
        let start_msg = format!("Deleting {} files", targets.len());
        info!("{}", start_msg);
        logs.push(JobLogEntry::info(start_msg));

        let mut succeeded = 0usize;
        let mut missing = 0usize;
        let mut failed: Vec<(String, String)> = Vec::new();
        let mut total_input_size: u64 = 0;

        for file_path in &targets {
            let path = Path::new(file_path);

            // A stat failure fails only this input, matching the
            // delete_with_retry handling below; remaining inputs still run.
            let exists = match fs::try_exists(path).await {
                Ok(exists) => exists,
                Err(error) => {
                    let error = srec_core::CoreError::io_path("try_exists", path, error);
                    let msg = format!("Failed to check file: {}: {}", file_path, error);
                    warn!("{}", msg);
                    logs.push(JobLogEntry::error(msg));
                    failed.push((file_path.to_string(), error.to_string()));
                    continue;
                }
            };
            if !exists {
                missing += 1;
                skipped.push(SkippedInput::new(
                    file_path.as_str(),
                    SkipReason::FileNotFound,
                    false,
                ));
                let msg = format!("File does not exist, skipping: {}", file_path);
                warn!("{}", msg);
                logs.push(JobLogEntry::warn(msg));
                continue;
            }

            if let Ok(meta) = fs::metadata(path).await {
                total_input_size = total_input_size.saturating_add(meta.len());
            }

            match self.delete_with_retry(path, &config, &mut logs).await {
                Ok(()) => {
                    succeeded = succeeded.saturating_add(1);
                }
                Err(error) => {
                    failed.push((file_path.to_string(), error.to_string()));
                }
            }
        }

        let duration = start.elapsed().as_secs_f64();
        let summary = serde_json::json!({
            "status": if failed.is_empty() { "deleted" } else { "failed" },
            "total": input.inputs.len(),
            "deleted": succeeded,
            "kept": kept_count,
            "skipped_missing": missing,
            "failed": failed.len(),
        });

        if failed.is_empty() {
            Ok(ProcessorOutput {
                duration_secs: duration,
                metadata: Some(summary.to_string()),
                input_size_bytes: Some(total_input_size),
                output_size_bytes: Some(0),
                succeeded_inputs: input.inputs.clone(),
                skipped_inputs: skipped,
                logs,
                ..Default::default()
            })
        } else {
            let mut msg = format!(
                "Failed to delete {} of {} files (deleted {}, skipped_missing {})",
                failed.len(),
                targets.len(),
                succeeded,
                missing
            );
            // Include a small number of examples for debuggability without exploding the error string.
            const MAX_EXAMPLES: usize = 5;
            let examples: Vec<String> = failed
                .iter()
                .take(MAX_EXAMPLES)
                .map(|(path, err)| format!("{}: {}", path, err))
                .collect();
            if !examples.is_empty() {
                msg.push_str(&format!(". Examples: {}", examples.join("; ")));
            }

            error!("{}", msg);
            logs.push(JobLogEntry::error(msg.clone()));
            Err(srec_core::CoreError::PipelineError(msg))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_delete_nonexistent_file() {
        let temp_dir = TempDir::new().unwrap();
        let file_path = temp_dir.path().join("nonexistent.txt");

        let processor = DeleteProcessor::new();
        let ctx = ProcessorContext::noop("test");
        let input = ProcessorInput {
            inputs: vec![file_path.to_string_lossy().to_string()],
            outputs: vec![],
            config: None,
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        // Should complete successfully with warning
        let output = processor.process(&input, &ctx).await.unwrap();

        assert!(output.outputs.is_empty());

        // Check metadata indicates skipped
        let metadata: serde_json::Value =
            serde_json::from_str(output.metadata.as_ref().unwrap()).unwrap();
        assert_eq!(metadata["status"], "skipped");
        assert_eq!(metadata["reason"], "file_not_found");
    }

    #[tokio::test]
    async fn files_the_paired_pipeline_made_are_kept_unless_included() {
        use srec_core::domain::processor::{ManifestScope, ManifestSegment, PipelineInputManifest};

        let dir = TempDir::new().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let manifest = PipelineInputManifest::new(
            "session",
            "streamer",
            ManifestScope::Session,
            vec![ManifestSegment {
                segment_index: 0,
                video: vec![path("part.mp4")],
                danmu: Vec::new(),
                paired: vec![path("part_burnin.mp4")],
            }],
        );
        for (config, burned_is_kept) in [
            (None, true),
            (Some(r#"{"include_paired_outputs": true}"#), false),
        ] {
            for name in ["part.mp4", "part_burnin.mp4"] {
                fs::write(path(name), name).await.unwrap();
            }
            let input = ProcessorInput {
                inputs: vec![path("part.mp4"), path("part_burnin.mp4")],
                config: config.map(str::to_owned),
                manifest: Some(std::sync::Arc::new(manifest.clone())),
                ..Default::default()
            };
            let output = DeleteProcessor::new()
                .process(&input, &ProcessorContext::noop("test"))
                .await
                .unwrap();

            assert!(!dir.path().join("part.mp4").exists());
            assert_eq!(dir.path().join("part_burnin.mp4").exists(), burned_is_kept);
            assert_eq!(
                output
                    .skipped_inputs
                    .iter()
                    .map(|skipped| (skipped.path.clone(), skipped.reason))
                    .collect::<Vec<_>>(),
                if burned_is_kept {
                    vec![(path("part_burnin.mp4"), SkipReason::KeptPairedOutput)]
                } else {
                    Vec::new()
                }
            );
        }
    }

    #[tokio::test]
    async fn test_delete_multiple_inputs() {
        let temp_dir = TempDir::new().unwrap();
        let file_a = temp_dir.path().join("a.txt");
        let file_b = temp_dir.path().join("b.txt");
        let missing = temp_dir.path().join("missing.txt");

        fs::write(&file_a, "a").await.unwrap();
        fs::write(&file_b, "b").await.unwrap();

        let processor = DeleteProcessor::new();
        let ctx = ProcessorContext::noop("test");
        let input = ProcessorInput {
            inputs: vec![
                file_a.to_string_lossy().to_string(),
                file_b.to_string_lossy().to_string(),
                missing.to_string_lossy().to_string(),
            ],
            outputs: vec![],
            config: None,
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let output = processor.process(&input, &ctx).await.unwrap();

        assert!(!file_a.exists());
        assert!(!file_b.exists());
        assert!(output.outputs.is_empty());
        assert_eq!(output.output_size_bytes, Some(0));

        let metadata: serde_json::Value =
            serde_json::from_str(output.metadata.as_ref().unwrap()).unwrap();
        assert_eq!(metadata["status"], "deleted");
        assert_eq!(metadata["deleted"], 2);
        assert_eq!(metadata["skipped_missing"], 1);
        assert_eq!(metadata["failed"], 0);
    }

    /// Files still held open (by ffmpeg on Windows, or a busy mount) are
    /// retried instead of failing the step; other errors are not.
    #[test]
    fn test_is_file_locked_error() {
        for locked in [
            std::io::Error::other(
                "The process cannot access the file because it is being used by another process",
            ),
            std::io::Error::other("Device or resource busy"),
            std::io::Error::from_raw_os_error(32),
            std::io::Error::from_raw_os_error(16),
        ] {
            assert!(DeleteProcessor::is_file_locked_error(&locked), "{locked}");
        }
        let not_found = std::io::Error::new(std::io::ErrorKind::NotFound, "File not found");
        assert!(!DeleteProcessor::is_file_locked_error(&not_found));
    }
}
