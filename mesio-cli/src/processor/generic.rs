use crate::cut::CutSession;
use crate::error::{AppError, is_broken_pipe_error};
use crate::utils::spans;
use futures::{Stream, StreamExt};
use pipeline_common::{
    CancellationToken, ChannelSpec, FormatStrategy, PipelineConfig, PipelineError,
    PipelineProvider, ProtocolWriter, RunCompletionError, StreamerContext, WriterCallbacks,
    WriterConfig, WriterStats, WriterTask, passthrough_channel, settle_run, spawn_pipeline,
};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use tracing::{Level, Span, span, warn};

#[allow(clippy::too_many_arguments)]
pub async fn process_stream<P, W>(
    pipeline_common_config: &PipelineConfig,
    pipeline_config: P::Config,
    stream: Pin<Box<dyn Stream<Item = Result<P::Item, PipelineError>> + Send>>,
    channel_spec: ChannelSpec<P::Item>,
    writer_message: &str,
    writer_initializer: impl FnOnce(&Span) -> W,
    cut: Option<&CutSession>,
    token: CancellationToken,
) -> Result<WriterStats, AppError>
where
    P: PipelineProvider,
    P::Config: Send + 'static,
    P::Item: Send + 'static,
    W: ProtocolWriter<Item = P::Item> + WriterCallbacks,
{
    let writer_span = span!(Level::INFO, "writer_processing");
    spans::init_writing_span(&writer_span, writer_message);

    process_stream_with_span::<P, W>(
        pipeline_common_config,
        pipeline_config,
        stream,
        channel_spec,
        writer_span,
        writer_initializer,
        cut,
        token,
    )
    .await
}

/// Runs `stream` through the pipeline `P` into the writer. With `cut`, the
/// recording can be cut while it runs. `token` stops the pipeline.
#[allow(clippy::too_many_arguments)]
pub async fn process_stream_with_span<P, W>(
    pipeline_common_config: &PipelineConfig,
    pipeline_config: P::Config,
    stream: Pin<Box<dyn Stream<Item = Result<P::Item, PipelineError>> + Send>>,
    channel_spec: ChannelSpec<P::Item>,
    writer_span: Span,
    writer_initializer: impl FnOnce(&Span) -> W,
    cut: Option<&CutSession>,
    token: CancellationToken,
) -> Result<WriterStats, AppError>
where
    P: PipelineProvider,
    P::Config: Send + 'static,
    P::Item: Send + 'static,
    W: ProtocolWriter<Item = P::Item> + WriterCallbacks,
{
    let mut context = StreamerContext::new(token.clone());
    if let Some(cut) = cut {
        context = context.with_manual_split(cut.control());
    }
    let context = Arc::new(context);
    let pipeline_provider = P::with_config(context, pipeline_common_config, pipeline_config);

    // Create span for pipeline processing under the writer span
    let processing_span = span!(parent: &writer_span, Level::INFO, "pipeline_processing");
    spans::init_processing_span(&processing_span, "Processing pipeline");

    let pipeline = pipeline_provider.build_pipeline();

    let pipeline_common::SpawnedPipeline {
        input_tx,
        output_rx,
        task: processing_task,
    } = spawn_pipeline(pipeline, channel_spec);

    // Initialize the writer using the provided span
    let mut writer = writer_initializer(&writer_span);
    if let Some(cut) = cut {
        cut.attach(&mut writer);
    }
    let writer_task = {
        let span = writer_span.clone();
        tokio::task::spawn_blocking(move || {
            let _enter = span.enter(); // Enter the span in the blocking task
            writer.run(output_rx)
        })
    };

    let mut stream = stream;
    while let Some(item_result) = stream.next().await {
        if input_tx.send(item_result).await.is_err() {
            // Upstream channel closed
            break;
        }
    }
    if let Some(cut) = cut {
        cut.end_forwarding();
    }

    drop(input_tx); // Close the channel to signal completion to the processing task

    let writer_result = match writer_task.await {
        Ok(Ok(stats)) => Ok(stats),
        Ok(Err(err)) => Err(AppError::Writer(err.to_string())),
        Err(join_err) => Err(AppError::Writer(join_err.to_string())),
    };

    match settle_run(writer_result, Some(processing_task)).await {
        Ok(stats) => Ok(stats),
        Err(RunCompletionError::Writer {
            error,
            pipeline_error,
        }) => {
            if let Some(pipeline_error) = pipeline_error {
                warn!(%pipeline_error, "Pipeline cleanup also failed after writer error");
            }
            Err(error)
        }
        Err(RunCompletionError::Pipeline(err)) => Err(AppError::Pipeline(err)),
    }
}

/// Statistics from pipe stream processing
#[derive(Debug, Clone)]
pub struct PipeStreamStats {
    pub items_written: usize,
    pub segment_count: u32,
    pub bytes_written: u64,
}

/// Spawn a blocking writer task that reads from a channel and writes to stdout.
/// Generic over the data type `D` and strategy `S`.
/// When a broken pipe is detected, the cancellation token is triggered to stop upstream processing.
fn spawn_pipe_writer_task<D, S>(
    rx: pipeline_common::PipelineReceiver<D>,
    strategy: S,
    extension: &str,
    token: CancellationToken,
) -> tokio::task::JoinHandle<Result<PipeStreamStats, (String, bool)>>
where
    D: Send + 'static,
    S: FormatStrategy<D>,
    S::Writer: Send,
{
    let config = WriterConfig::new(
        PathBuf::from("."),
        "stdout".to_string(),
        extension.to_string(),
    );
    let mut writer_task_instance = WriterTask::new(config, strategy);
    let current_span = Span::current();

    tokio::task::spawn_blocking(move || {
        let _enter = current_span.enter();
        let mut rx = rx;
        let mut broken_pipe_detected = false;

        while let Some(item_result) = rx.blocking_recv() {
            match item_result {
                Ok(item) => {
                    if let Err(e) = writer_task_instance.process_item(item) {
                        let err_str = e.to_string();
                        if is_broken_pipe_error(&err_str) {
                            warn!("Pipe closed by consumer (broken pipe), cancelling upstream");
                            token.cancel();
                            broken_pipe_detected = true;
                            break;
                        }
                        return Err((format!("Writer error: {}", err_str), false));
                    }
                }
                Err(e) => {
                    return Err((format!("Pipeline error: {}", e), false));
                }
            }
        }

        if let Err(e) = writer_task_instance.close() {
            let err_str = e.to_string();
            if is_broken_pipe_error(&err_str) {
                warn!("Broken pipe during close: consumer already disconnected");
                token.cancel();
                broken_pipe_detected = true;
            } else {
                return Err((format!("Close error: {}", err_str), false));
            }
        }

        // Return error if broken pipe was detected at any point
        if broken_pipe_detected {
            return Err(("Broken pipe".to_string(), true));
        }

        let state = writer_task_instance.get_state();
        Ok(PipeStreamStats {
            items_written: state.items_written_total,
            segment_count: state.file_sequence_number,
            bytes_written: state.bytes_written_total,
        })
    })
}

/// Convert writer task result to AppError
fn handle_pipe_writer_result(
    result: Result<Result<PipeStreamStats, (String, bool)>, tokio::task::JoinError>,
) -> Result<PipeStreamStats, AppError> {
    match result {
        Ok(Ok(stats)) => Ok(stats),
        Ok(Err((msg, is_broken_pipe))) => {
            if is_broken_pipe {
                // Broken pipe is expected behavior when consumer closes
                Err(AppError::BrokenPipe)
            } else {
                Err(AppError::Writer(msg))
            }
        }
        Err(e) => Err(AppError::Writer(e.to_string())),
    }
}

/// Process a stream to pipe output (stdout) using the provided strategy.
/// This is a generic helper that handles channel creation, writer task spawning,
/// stream forwarding, and broken pipe handling.
/// When a broken pipe is detected, upstream reading is stopped via cancellation.
pub async fn process_pipe_stream<D, S>(
    stream: Pin<Box<dyn Stream<Item = Result<D, PipelineError>> + Send>>,
    channel_spec: ChannelSpec<D>,
    strategy: S,
    extension: &str,
    token: CancellationToken,
) -> Result<PipeStreamStats, AppError>
where
    D: Send + 'static,
    S: FormatStrategy<D>,
    S::Writer: Send,
{
    let (tx, rx) = passthrough_channel(channel_spec);
    let writer_task = spawn_pipe_writer_task(rx, strategy, extension, token.clone());

    let mut stream = stream;
    loop {
        let item_result = tokio::select! {
            biased;
            _ = token.cancelled() => break,
            next = stream.next() => match next {
                Some(item) => item,
                None => break,
            },
        };
        if tx.send(item_result).await.is_err() {
            break;
        }
    }
    drop(tx);

    handle_pipe_writer_result(writer_task.await)
}

/// Process a stream through a pipeline and then to pipe output (stdout).
/// Chains the pipeline processing with pipe output using the provided strategy.
/// When a broken pipe is detected, the entire pipeline and upstream reading are stopped.
pub async fn process_pipe_stream_with_processing<P, S>(
    stream: Pin<Box<dyn Stream<Item = Result<P::Item, PipelineError>> + Send>>,
    pipeline_config: &PipelineConfig,
    pipeline_type_config: P::Config,
    channel_spec: ChannelSpec<P::Item>,
    strategy: S,
    extension: &str,
    token: CancellationToken,
) -> Result<PipeStreamStats, AppError>
where
    P: PipelineProvider,
    P::Config: Send + 'static,
    P::Item: Send + 'static,
    S: FormatStrategy<P::Item>,
    S::Writer: Send,
{
    // The operators and the writer share a token that only a broken pipe
    // cancels. A stop request (`token`) just ends the input, so the operators
    // still flush the media they hold instead of dropping it.
    let pipe_token = CancellationToken::new();
    let context = Arc::new(StreamerContext::new(pipe_token.clone()));
    let pipeline_provider = P::with_config(context, pipeline_config, pipeline_type_config);
    let pipeline = pipeline_provider.build_pipeline();

    let pipeline_common::SpawnedPipeline {
        input_tx,
        output_rx,
        task: processing_task,
    } = spawn_pipeline(pipeline, channel_spec);

    let writer_task = spawn_pipe_writer_task(output_rx, strategy, extension, pipe_token.clone());

    let mut stream = stream;
    loop {
        let item_result = tokio::select! {
            biased;
            _ = token.cancelled() => break,
            _ = pipe_token.cancelled() => break,
            next = stream.next() => match next {
                Some(item) => item,
                None => break,
            },
        };
        if input_tx.send(item_result).await.is_err() {
            break;
        }
    }
    drop(input_tx);

    let writer_result = handle_pipe_writer_result(writer_task.await);

    match settle_run(writer_result, Some(processing_task)).await {
        Ok(stats) => Ok(stats),
        Err(RunCompletionError::Writer {
            error,
            pipeline_error,
        }) => {
            if let Some(pipeline_error) = pipeline_error
                && !(matches!(error, AppError::BrokenPipe)
                    && matches!(pipeline_error, PipelineError::ChannelClosed(_)))
            {
                warn!(%pipeline_error, "Pipeline cleanup also failed after pipe writer error");
            }
            Err(error)
        }
        Err(RunCompletionError::Pipeline(err)) => Err(AppError::Pipeline(err)),
    }
}
