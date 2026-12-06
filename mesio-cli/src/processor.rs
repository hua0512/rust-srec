#[cfg(test)]
mod fixtures;
mod flv;
mod generic;
mod hls;

use crate::cut::{CutTarget, Unavailable};
use crate::output::pipe_hls_strategy::SegmentedProtocol;
use crate::output::provider::PipeStream;
use crate::utils::spans;
use crate::{config::ProgramConfig, error::AppError};
use mesio_engine::{
    DownloadError, DownloadHandle, DownloadRequest, DownloadTerminal, DownloaderSession,
    MesioConfig, MesioDownloader,
};
use pipeline_common::CancellationToken;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::task::JoinHandle;
use tracing::{Instrument, Level, Span, error, info, span, warn};

const SESSION_SETTLEMENT_TIMEOUT: Duration = Duration::from_secs(5);

/// What a URL recording needs besides its download session.
#[derive(Clone, Copy)]
pub(crate) struct Recording<'a> {
    pub(crate) url: &'a str,
    pub(crate) output_dir: &'a Path,
    pub(crate) config: &'a ProgramConfig,
    pub(crate) name_template: &'a str,
    pub(crate) token: &'a CancellationToken,
    pub(crate) cut_target: &'a CutTarget,
}

/// Ends a download session on every exit path: cancels it and reports the
/// events it dropped.
pub(crate) struct SessionCleanup {
    handle: DownloadHandle,
    progress: Option<JoinHandle<()>>,
    span: Span,
    finished: bool,
}

impl SessionCleanup {
    /// `progress` renders the session's events into `span`.
    pub(crate) fn new(
        handle: DownloadHandle,
        progress: Option<JoinHandle<()>>,
        span: Span,
    ) -> Self {
        Self {
            handle,
            progress,
            span,
            finished: false,
        }
    }

    /// Waits for the download session and progress task to finish, returning
    /// any background session failure that occurred without an explicit user
    /// cancellation. Drop the session's item stream first: it can hold the
    /// event sender that the progress task waits on.
    pub(crate) async fn finish(mut self, token: &CancellationToken) -> Result<(), AppError> {
        self.finished = true;
        let joined = self.join_session(token.is_cancelled()).await;
        if let Some(task) = self.progress.take()
            && let Err(error) = task.await
        {
            warn!(%error, "download progress task failed");
        }
        spans::summarize_dropped_events(&self.handle, &self.span);
        // Re-check cancellation after settlement so a stop arriving while the
        // session winds down suppresses shutdown-induced pipeline errors.
        settle_session_terminal(token.is_cancelled(), joined)
    }

    /// Cancels and settles the session on an error exit path where the caller
    /// already has a primary error to return.
    pub(crate) async fn abort(mut self) {
        self.finished = true;
        let _ = self.join_session(true).await;
        if let Some(task) = self.progress.take()
            && let Err(error) = task.await
        {
            warn!(%error, "download progress task failed");
        }
        spans::summarize_dropped_events(&self.handle, &self.span);
    }

    /// Settles the session; `None` when it did not finish within the
    /// settlement window.
    async fn join_session(
        &self,
        cancel_immediately: bool,
    ) -> Option<Result<DownloadTerminal, DownloadError>> {
        if cancel_immediately {
            self.handle.cancel();
        }
        match self.handle.settle_within(SESSION_SETTLEMENT_TIMEOUT).await {
            Ok(terminal) => Some(Ok(terminal)),
            Err(DownloadError::Timeout { .. }) => {
                warn!("download session did not finish within the settlement window");
                None
            }
            Err(err) => Some(Err(err)),
        }
    }
}

fn settle_session_terminal(
    user_cancelled: bool,
    joined: Option<Result<DownloadTerminal, DownloadError>>,
) -> Result<(), AppError> {
    if user_cancelled {
        return Ok(());
    }
    match joined {
        Some(Ok(DownloadTerminal::PipelineError(reason))) => {
            Err(AppError::Download(DownloadError::Internal {
                reason: reason.to_string(),
            }))
        }
        Some(Err(err)) => Err(AppError::Download(err)),
        None
        | Some(Ok(
            DownloadTerminal::AuthoritativeEnd
            | DownloadTerminal::EndOfInput
            | DownloadTerminal::Cancelled
            | DownloadTerminal::DownstreamClosed,
        )) => Ok(()),
    }
}

impl Drop for SessionCleanup {
    fn drop(&mut self) {
        // An early return: the progress task is left to end with the event
        // stream.
        if !self.finished {
            self.handle.cancel();
            spans::summarize_dropped_events(&self.handle, &self.span);
        }
    }
}

/// Determine the type of input and process accordingly
pub async fn process_inputs(
    inputs: &[String],
    output_dir: &Path,
    config: &ProgramConfig,
    name_template: &str,
    token: &CancellationToken,
    cut_target: &CutTarget,
) -> Result<(), AppError> {
    if inputs.is_empty() {
        return Err(AppError::InvalidInput(
            "No input files or URLs provided".to_string(),
        ));
    }

    let inputs_len = inputs.len();

    // Create a span for overall processing
    let processing_span = span!(Level::INFO, "processing_inputs", count = inputs_len);
    processing_span.in_scope(|| {
        info!(
            inputs_count = inputs_len,
            "Starting processing of {} input{}",
            inputs_len,
            if inputs_len == 1 { "" } else { "s" }
        );
    });

    // Pipe output is one continuous stream, with no file to cut.
    let pipe_mode = PipeStream::of(config.output_format).is_some();
    let _pipe_output = pipe_mode.then(|| cut_target.set_unavailable(Unavailable::PipeOutput));

    let downloader = MesioDownloader::new(MesioConfig {
        flv: config.flv_config.clone().unwrap_or_default(),
        hls: config.hls_config.clone().unwrap_or_default(),
        dash: config.dash_config.clone().unwrap_or_default(),
    });

    // Process each input
    for (index, input) in inputs.iter().enumerate() {
        if token.is_cancelled() {
            break;
        }
        let input_index = index + 1;

        // trim urls for better usability
        let input = input.trim();
        let is_http = input.starts_with("http://") || input.starts_with("https://");
        let display_input = if is_http {
            std::borrow::Cow::Owned(mesio_engine::redact::redact_url_for_log(input))
        } else {
            std::borrow::Cow::Borrowed(input)
        };

        // Create a span for this specific input
        let input_span =
            span!(Level::INFO, "process_input", index = input_index, input = %display_input);

        // Process based on input type
        if is_http {
            let request = DownloadRequest::from_url(input)?
                .with_protocol(config.protocol.clone())
                .with_cancel(token.clone());
            let session = downloader.start(request).await?;
            let recording = Recording {
                url: input,
                output_dir,
                config,
                name_template,
                token,
                cut_target,
            };

            match session {
                DownloaderSession::Flv(session) => {
                    flv::process_flv_stream(recording, session)
                        .instrument(input_span.clone())
                        .await?;
                }
                DownloaderSession::Hls(session) => {
                    hls::process_hls_stream(SegmentedProtocol::Hls, recording, session)
                        .instrument(input_span.clone())
                        .await?;
                }
                // DASH output is fMP4 `HlsData`, processed and written like
                // HLS.
                DownloaderSession::Dash(session) => {
                    hls::process_hls_stream(SegmentedProtocol::Dash, recording, session)
                        .instrument(input_span.clone())
                        .await?;
                }
            }
        } else {
            // It's a file path
            let _local_file =
                (!pipe_mode).then(|| cut_target.set_unavailable(Unavailable::LocalFile));
            let path = PathBuf::from(input);
            if path.exists() && path.is_file() {
                // For files, check the extension to determine the type
                if let Some(extension) = path.extension().and_then(|ext| ext.to_str()) {
                    match extension.to_lowercase().as_str() {
                        "flv" => {
                            flv::process_file(&path, output_dir, config, token)
                                .instrument(input_span.clone())
                                .await?;
                        }
                        // "m3u8" | "m3u" => {
                        //     hls::process_hls_file(&path, output_dir, config, &progress_manager).await?;
                        // },
                        _ => {
                            error!("Unsupported file extension for: {display_input}");
                            return Err(AppError::InvalidInput(format!(
                                "Unsupported file extension: {display_input}"
                            )));
                        }
                    }
                } else {
                    error!("File without extension: {display_input}");
                    return Err(AppError::InvalidInput(format!(
                        "File without extension: {display_input}"
                    )));
                }
            } else {
                error!(
                    "Input is neither a valid URL nor an existing file: {}",
                    display_input
                );
                return Err(AppError::InvalidInput(format!(
                    "Invalid input: {display_input}"
                )));
            }
        }
    }

    Ok(())
}
