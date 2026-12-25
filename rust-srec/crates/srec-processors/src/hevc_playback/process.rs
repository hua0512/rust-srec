//! Runs one FFmpeg conversion and carries its output.

use std::io;
use std::process::Stdio;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use flv::error::FlvError;
use futures::StreamExt;
use futures::future::BoxFuture;
use futures::stream::{self, BoxStream};
use process_utils::ContainedChild;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;
use tracing::warn;

use super::ConversionError;

const OUTPUT_CHUNK: usize = 64 * 1024;
/// How much of FFmpeg's error output is kept for the log.
const ERROR_TAIL: usize = 4 * 1024;

/// The output of a conversion, read from FFmpeg only as fast as it is polled.
///
/// Dropping it ends FFmpeg and frees its conversion slot.
pub type ConvertedStream = BoxStream<'static, io::Result<Bytes>>;

/// Writes the input to FFmpeg's standard input.
pub(super) type Input =
    Box<dyn FnOnce(ChildStdin) -> BoxFuture<'static, Result<(), FlvError>> + Send>;

struct Conversion {
    child: ContainedChild,
    stdout: ChildStdout,
    /// The end of what FFmpeg wrote to standard error, once it exited.
    errors: AbortOnDropHandle<String>,
    input: Option<AbortOnDropHandle<Result<(), FlvError>>>,
    shutdown: CancellationToken,
    _slot: OwnedSemaphorePermit,
}

/// Run `command` and wait for its first output, so that a conversion which
/// cannot start is an error rather than an empty stream.
pub(super) async fn start(
    mut command: Command,
    input: Option<Input>,
    slot: OwnedSemaphorePermit,
    shutdown: &CancellationToken,
    timeout: Duration,
) -> Result<ConvertedStream, ConversionError> {
    command.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    process_utils::use_system_thp(&mut command);
    let mut child = ContainedChild::spawn(&mut command)?;
    let missing_pipe = || ConversionError::Output(io::ErrorKind::BrokenPipe.into());
    let stdout = child.take_stdout().ok_or_else(missing_pipe)?;
    let stderr = child.take_stderr().ok_or_else(missing_pipe)?;
    let input = match input {
        Some(input) => {
            let stdin = child.take_stdin().ok_or_else(missing_pipe)?;
            Some(AbortOnDropHandle::new(tokio::spawn(input(stdin))))
        }
        None => None,
    };
    let mut conversion = Conversion {
        child,
        stdout,
        errors: AbortOnDropHandle::new(tokio::spawn(read_tail(stderr))),
        input,
        shutdown: shutdown.clone(),
        _slot: slot,
    };

    let first = match tokio::time::timeout(timeout, conversion.read()).await {
        Ok(Ok(first)) => first,
        Ok(Err(error)) => return Err(ConversionError::Output(error)),
        Err(_) => return Err(ConversionError::TimedOut),
    };
    let Some(first) = first else {
        return Err(conversion.start_failure().await);
    };
    let rest = stream::try_unfold(conversion, |mut conversion| async move {
        Ok(conversion.next().await?.map(|chunk| (chunk, conversion)))
    });
    Ok(stream::once(async { Ok(first) }).chain(rest).boxed())
}

impl Conversion {
    /// The next output, or `None` at its end and once the server shuts down.
    async fn read(&mut self) -> io::Result<Option<Bytes>> {
        let mut chunk = BytesMut::with_capacity(OUTPUT_CHUNK);
        tokio::select! {
            biased;
            () = self.shutdown.cancelled() => Ok(None),
            read = self.stdout.read_buf(&mut chunk) => {
                Ok((read? > 0).then(|| chunk.freeze()))
            }
        }
    }

    /// [`Self::read`], failing when FFmpeg ended with an error, so that the
    /// viewer's player does not take a truncated response for a complete one.
    async fn next(&mut self) -> io::Result<Option<Bytes>> {
        let chunk = self.read().await?;
        if chunk.is_some() || self.shutdown.is_cancelled() {
            return Ok(chunk);
        }
        let status = self.child.wait().await.map_err(io::Error::other)?;
        if status.success() {
            return Ok(None);
        }
        let errors = self.error_tail().await;
        warn!(%status, errors, "FFmpeg failed while converting for playback");
        Err(io::Error::other("the conversion failed"))
    }

    /// Why FFmpeg ended without any output.
    async fn start_failure(mut self) -> ConversionError {
        if self.shutdown.is_cancelled() {
            return ConversionError::ShuttingDown;
        }
        let status = match self.child.wait().await {
            Ok(status) => status,
            Err(error) => return error.into(),
        };
        // FFmpeg has exited, so its input can only fail by itself.
        if let Some(input) = self.input.take_if(|input| input.is_finished())
            && let Ok(Err(error)) = input.await
        {
            return ConversionError::LiveInput(error);
        }
        if status.success() {
            return ConversionError::Empty;
        }
        let errors = self.error_tail().await;
        warn!(%status, errors, "FFmpeg could not convert for playback");
        ConversionError::NoOutput
    }

    async fn error_tail(&mut self) -> String {
        (&mut self.errors).await.unwrap_or_default()
    }
}

/// Read `source` to its end and return the last lines of it.
async fn read_tail(mut source: impl AsyncRead + Unpin) -> String {
    let mut tail = BytesMut::with_capacity(2 * ERROR_TAIL);
    loop {
        match source.read_buf(&mut tail).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if tail.len() > ERROR_TAIL {
                    let excess = tail.len() - ERROR_TAIL;
                    let _ = tail.split_to(excess);
                }
            }
        }
    }
    String::from_utf8_lossy(&tail).trim().to_owned()
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::Arc;

    use futures::TryStreamExt;
    use tokio::sync::Semaphore;

    use super::*;

    const LIMIT: Duration = Duration::from_secs(10);

    /// Run `script` in place of FFmpeg, with the only slot of `slots`.
    async fn run(
        script: &str,
        input: Option<Input>,
        slots: &Arc<Semaphore>,
        shutdown: &CancellationToken,
    ) -> Result<ConvertedStream, ConversionError> {
        let mut command = Command::new("sh");
        command
            .args(["-c", script])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let slot = Arc::clone(slots).try_acquire_owned().unwrap();
        start(command, input, slot, shutdown, LIMIT).await
    }

    #[tokio::test]
    async fn an_endless_conversion_stops_when_dropped_and_on_shutdown() {
        let slots = Arc::new(Semaphore::new(1));
        let shutdown = CancellationToken::new();
        let script = "echo $$; exec sleep 1000";

        let mut stream = run(script, None, &slots, &shutdown).await.unwrap();
        let pid = stream.next().await.unwrap().unwrap();
        let pid = std::str::from_utf8(&pid).unwrap().trim();
        assert_eq!(slots.available_permits(), 0);
        drop(stream);
        assert_eq!(slots.available_permits(), 1);
        tokio::time::timeout(LIMIT, async {
            // Signal 0 only asks whether the process exists.
            while Command::new("kill")
                .args(["-0", pid])
                .stderr(Stdio::null())
                .status()
                .await
                .unwrap()
                .success()
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the process outlived its stream");

        let stream = run(script, None, &slots, &shutdown).await.unwrap();
        shutdown.cancel();
        let output = tokio::time::timeout(LIMIT, stream.try_collect::<Vec<_>>());
        assert_eq!(output.await.unwrap().unwrap().len(), 1);
        assert_eq!(slots.available_permits(), 1);
    }

    #[tokio::test]
    async fn failures_before_and_after_the_first_output_are_reported() {
        let slots = Arc::new(Semaphore::new(1));
        let shutdown = CancellationToken::new();

        let silent = run("echo broken >&2; exit 1", None, &slots, &shutdown).await;
        assert!(matches!(silent, Err(ConversionError::NoOutput)));

        let empty = run("echo broken >&2", None, &slots, &shutdown).await;
        assert!(matches!(empty, Err(ConversionError::Empty)));

        let input: Input = Box::new(|stdin| {
            Box::pin(async move {
                drop(stdin);
                Err(FlvError::InvalidHeader)
            })
        });
        let bad_input = run("cat; exit 1", Some(input), &slots, &shutdown).await;
        assert!(matches!(bad_input, Err(ConversionError::LiveInput(_))));

        let stream = run("echo x; exit 1", None, &slots, &shutdown)
            .await
            .unwrap();
        assert!(stream.try_collect::<Vec<_>>().await.is_err());
        assert_eq!(slots.available_permits(), 1);
    }
}
