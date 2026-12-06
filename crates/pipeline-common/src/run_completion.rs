use tokio::task::JoinHandle;

use crate::PipelineError;

/// Unified completion error for a writer + optional pipeline-task run.
#[derive(Debug)]
pub enum RunCompletionError<WriterErr> {
    /// The writer failed. `pipeline_error` carries any non-cancellation error
    /// observed while settling the processing task.
    Writer {
        error: WriterErr,
        pipeline_error: Option<PipelineError>,
    },
    /// The writer succeeded, but the processing task failed.
    Pipeline(PipelineError),
}

/// Wait for an optional processing task and resolve writer/pipeline outcome
/// deterministically.
///
/// Semantics:
/// - Always awaits `processing_task` (when present) even if `writer_result` is `Err`.
/// - Treats `PipelineError::Cancelled` and task cancellation as clean shutdown.
/// - If writer succeeded and the pipeline task failed, returns `Pipeline`.
/// - If writer failed, returns `Writer` together with any secondary `pipeline_error`.
/// - If both succeeded, returns writer output.
pub async fn settle_run<WriterOut, WriterErr>(
    writer_result: Result<WriterOut, WriterErr>,
    processing_task: Option<JoinHandle<Result<(), PipelineError>>>,
) -> Result<WriterOut, RunCompletionError<WriterErr>> {
    let pipeline_error = match processing_task {
        Some(task) => match task.await {
            Ok(Ok(())) | Ok(Err(PipelineError::Cancelled)) => None,
            Ok(Err(err)) => Some(err),
            Err(join_error) if join_error.is_cancelled() => None,
            Err(join_error) => Some(PipelineError::Strategy(Box::new(std::io::Error::other(
                format!("Pipeline task panicked: {join_error}"),
            )))),
        },
        None => None,
    };

    match (writer_result, pipeline_error) {
        (Ok(_), Some(err)) => Err(RunCompletionError::Pipeline(err)),
        (Ok(output), None) => Ok(output),
        (Err(error), pipeline_error) => Err(RunCompletionError::Writer {
            error,
            pipeline_error,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{RunCompletionError, settle_run};
    use crate::PipelineError;

    #[tokio::test]
    async fn settle_run_returns_pipeline_error_when_writer_succeeds() {
        let task = tokio::spawn(async {
            Err(PipelineError::Strategy(Box::new(std::io::Error::other(
                "pipeline failed",
            ))))
        });

        let result = settle_run::<usize, ()>(Ok(1), Some(task)).await;
        match result {
            Err(RunCompletionError::Pipeline(err)) => {
                assert_eq!(err.to_string(), "pipeline failed");
            }
            other => panic!("expected pipeline error, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn settle_run_prioritizes_writer_error_and_preserves_secondary_pipeline_error() {
        let task = tokio::spawn(async {
            Err(PipelineError::Strategy(Box::new(std::io::Error::other(
                "pipeline failed",
            ))))
        });

        let result = settle_run::<usize, &str>(Err("writer failed"), Some(task)).await;
        match result {
            Err(RunCompletionError::Writer {
                error,
                pipeline_error,
            }) => {
                assert_eq!(error, "writer failed");
                assert_eq!(
                    pipeline_error
                        .expect("secondary error preserved")
                        .to_string(),
                    "pipeline failed"
                );
            }
            other => panic!("expected writer error, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn settle_run_treats_cancelled_as_success() {
        let task = tokio::spawn(async { Err(PipelineError::Cancelled) });
        let result = settle_run::<usize, ()>(Ok(42), Some(task)).await;
        assert!(matches!(result, Ok(42)));
    }
}
