//! Converts HEVC video to H.264 for browsers that cannot play HEVC.
//!
//! A recording is converted in fixed-length HLS segments, each by its own
//! FFmpeg process when a player requests it, so seeking costs one segment. A
//! live FLV stream is converted by one process that reads it from its standard
//! input, so FFmpeg never opens a network connection.
//!
//! Every process belongs to the [`ConvertedStream`] that carries its output:
//! dropping the stream, as happens when a viewer disconnects, ends the process.

mod capability;
mod command;
mod flv_input;
mod mpegts;
mod process;
mod recording;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use flv::error::FlvError;
use futures::Stream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use tracing::info;

pub use self::capability::UnavailableReason;
use self::capability::{Capability, LEGACY_HEVC_FLV_VERSION};
use self::command::{Pipeline, Sound};
pub use self::process::ConvertedStream;
pub use self::recording::HevcRecording;
use self::recording::RecordingCache;

/// How long a segment request waits for a free conversion slot. Players allow
/// a segment more time than this, and a seek frees the slot it abandons.
const SEGMENT_SLOT_WAIT: Duration = Duration::from_secs(20);
/// How long a live preview waits. The upstream connection is already open and
/// buffers meanwhile, so this stays short.
const LIVE_SLOT_WAIT: Duration = Duration::from_secs(3);
/// How long FFmpeg may take to produce its first output.
const FIRST_OUTPUT_TIMEOUT: Duration = Duration::from_secs(30);

/// Why HEVC video could not be converted.
#[derive(Debug, thiserror::Error)]
pub enum ConversionError {
    #[error("{0}")]
    Unavailable(UnavailableReason),
    #[error("Too many videos are being converted for playback")]
    Busy,
    #[error("The recording contains no HEVC video")]
    NotHevc,
    #[error("The recording has no segment {0}")]
    SegmentOutOfRange(u32),
    #[error("The length of the recording is unknown")]
    UnknownDuration,
    #[error("The live stream is not usable FLV: {0}")]
    LiveInput(#[source] FlvError),
    #[error("Could not run FFmpeg: {0}")]
    Process(#[from] process_utils::ContainmentError),
    #[error("Could not run FFmpeg: {0}")]
    Probe(#[from] srec_core::CoreError),
    #[error("Could not read FFmpeg's output: {0}")]
    Output(#[source] std::io::Error),
    #[error("FFmpeg failed before it produced any video")]
    NoOutput,
    #[error("The video contains nothing to convert")]
    Empty,
    #[error("FFmpeg did not start in time")]
    TimedOut,
    #[error("The server is shutting down")]
    ShuttingDown,
}

/// What the FFmpeg used for playback can convert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConverterStatus {
    pub ffmpeg_version: Option<String>,
    /// The H.264 encoder that conversions use.
    pub encoder: Option<&'static str>,
    /// Why nothing can be converted.
    pub unavailable: Option<UnavailableReason>,
    /// Why FLV, live or recorded, cannot be converted.
    pub flv_unavailable: Option<UnavailableReason>,
}

/// Converts recordings and live streams, limiting how many run at once.
///
/// Clones share the FFmpeg check, the limit and the shutdown token.
#[derive(Clone)]
pub struct HevcConverter {
    inner: Arc<Inner>,
}

struct Inner {
    ffmpeg_path: String,
    /// Held across the check, so concurrent requests share one.
    capability: tokio::sync::Mutex<Option<Capability>>,
    slots: Arc<Semaphore>,
    recordings: RecordingCache,
    shutdown: CancellationToken,
}

impl HevcConverter {
    /// A converter that runs `PLAYBACK_FFMPEG_PATH`, then `FFMPEG_PATH`, then
    /// `ffmpeg`. Cancelling `shutdown` ends every conversion.
    pub fn from_env(shutdown: CancellationToken) -> Self {
        let fallback = srec_core::utils::tools::resolve(None, "FFMPEG_PATH", "ffmpeg");
        Self::new(
            crate::tool_support::resolve_binary_path(None, "PLAYBACK_FFMPEG_PATH", &fallback),
            max_conversions(),
            shutdown,
        )
    }

    fn new(ffmpeg_path: String, max_conversions: usize, shutdown: CancellationToken) -> Self {
        Self {
            inner: Arc::new(Inner {
                ffmpeg_path,
                capability: tokio::sync::Mutex::new(None),
                slots: Arc::new(Semaphore::new(max_conversions)),
                recordings: RecordingCache::default(),
                shutdown,
            }),
        }
    }

    pub async fn status(&self) -> ConverterStatus {
        let capability = self.capability().await;
        let flv_unavailable = capability.for_flv().err();
        if flv_unavailable.is_some() {
            self.forget_check().await;
        }
        ConverterStatus {
            encoder: capability.pipeline.as_ref().ok().map(Pipeline::encoder),
            unavailable: capability.pipeline.as_ref().err().copied(),
            flv_unavailable,
            ffmpeg_version: capability.version,
        }
    }

    /// Read what converting `path` needs to know, or fail with
    /// [`ConversionError::NotHevc`] when it holds no HEVC video.
    pub async fn recording(&self, path: &Path) -> Result<Arc<HevcRecording>, ConversionError> {
        let capability = self.capability().await;
        let recording = match &capability.pipeline {
            Ok(_) => {
                self.inner
                    .recordings
                    .get_or_read(&self.inner.ffmpeg_path, path, &capability)
                    .await
            }
            Err(reason) => Err(ConversionError::Unavailable(*reason)),
        };
        self.recheck_after_failure(recording).await
    }

    /// Convert one segment of `recording` to MPEG-TS.
    pub async fn segment(
        &self,
        recording: &HevcRecording,
        index: u32,
    ) -> Result<ConvertedStream, ConversionError> {
        let segment = recording
            .segment(index)
            .ok_or(ConversionError::SegmentOutOfRange(index))?;
        let capability = self.capability().await;
        let pipeline = capability.pipeline.map_err(ConversionError::Unavailable)?;
        let run = async |command| {
            process::start(
                command,
                None,
                self.slot(SEGMENT_SLOT_WAIT).await?,
                &self.inner.shutdown,
                FIRST_OUTPUT_TIMEOUT,
            )
            .await
        };
        let ffmpeg = &self.inner.ffmpeg_path;
        // Players give up after a few segments without anything in them, and
        // stop for good at one with sound but no video.
        let blank = |sound| {
            run(command::blank_segment(
                ffmpeg, &pipeline, recording, segment, sound,
            ))
        };
        let started = match run(command::segment(ffmpeg, &pipeline, recording, segment)).await {
            Ok(stream) => match mpegts::with_video(stream).await {
                Ok(Some(stream)) => Ok(stream),
                // Only the sound went on, for example of an app in the
                // background of a phone.
                Ok(None) => blank(Sound::Recorded).await,
                Err(error) => Err(ConversionError::Output(error)),
            },
            // Nothing was recorded, for example after a lost connection.
            Err(ConversionError::Empty) => blank(Sound::Silence).await,
            Err(error) => Err(error),
        };
        self.recheck_after_failure(started).await
    }

    /// Convert a live FLV stream to H.264 FLV. FFmpeg ends when `upstream`
    /// does.
    pub async fn live<S, E>(&self, upstream: S) -> Result<ConvertedStream, ConversionError>
    where
        S: Stream<Item = Result<Bytes, E>> + Send + 'static,
        E: Into<Box<dyn std::error::Error + Send + Sync>> + 'static,
    {
        let capability = self.capability().await;
        let pipeline = match capability.for_flv() {
            Ok(pipeline) => pipeline,
            Err(reason) => {
                self.forget_check().await;
                return Err(ConversionError::Unavailable(reason));
            }
        };
        let slot = self.slot(LIVE_SLOT_WAIT).await?;
        let command = command::live(&self.inner.ffmpeg_path, pipeline);
        let input: process::Input =
            Box::new(move |stdin| Box::pin(flv_input::feed(upstream, stdin)));
        let started = process::start(
            command,
            Some(input),
            slot,
            &self.inner.shutdown,
            FIRST_OUTPUT_TIMEOUT,
        )
        .await;
        self.recheck_after_failure(started).await
    }

    /// The cached check of FFmpeg, made on first use.
    async fn capability(&self) -> Capability {
        let mut cached = self.inner.capability.lock().await;
        if let Some(capability) = cached.as_ref() {
            return capability.clone();
        }
        let capability = self.check().await;
        *cached = Some(capability.clone());
        capability
    }

    async fn check(&self) -> Capability {
        let capability = Capability::check(&self.inner.ffmpeg_path).await;
        info!(
            version = capability.version.as_deref(),
            encoder = capability.pipeline.as_ref().ok().map(Pipeline::encoder),
            unavailable = capability
                .pipeline
                .as_ref()
                .err()
                .map(tracing::field::display),
            "Checked FFmpeg for HEVC playback"
        );
        capability
    }

    /// Forget the check of FFmpeg when `result` depends on it. Installing or
    /// upgrading FFmpeg then needs no restart, and neither does replacing a
    /// driver, after which an encoder that worked no longer does.
    async fn recheck_after_failure<T>(
        &self,
        result: Result<T, ConversionError>,
    ) -> Result<T, ConversionError> {
        if matches!(
            result,
            Err(ConversionError::Unavailable(_)
                | ConversionError::NoOutput
                | ConversionError::Process(_))
        ) {
            self.forget_check().await;
        }
        result
    }

    async fn forget_check(&self) {
        *self.inner.capability.lock().await = None;
    }

    async fn slot(&self, wait: Duration) -> Result<OwnedSemaphorePermit, ConversionError> {
        let slot = Arc::clone(&self.inner.slots).acquire_owned();
        tokio::select! {
            biased;
            () = self.inner.shutdown.cancelled() => Err(ConversionError::ShuttingDown),
            slot = tokio::time::timeout(wait, slot) => match slot {
                Ok(Ok(slot)) => Ok(slot),
                Ok(Err(_)) => Err(ConversionError::ShuttingDown),
                Err(_) => Err(ConversionError::Busy),
            },
        }
    }
}

/// Recording and pipeline jobs share the machine, and one software conversion
/// of 1080p60 video takes about 1.6 cores. A live preview keeps its slot while
/// it plays, so a second one always leaves room for a recording.
fn max_conversions() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    (cores / 2).clamp(2, 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn converter(ffmpeg: &Path) -> HevcConverter {
        let ffmpeg = ffmpeg.to_string_lossy().into_owned();
        HevcConverter::new(ffmpeg, 1, CancellationToken::new())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_ffmpeg_installed_later_is_found_without_a_restart() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let ffmpeg = dir.path().join("ffmpeg");
        let converter = converter(&ffmpeg);
        assert!(matches!(
            converter.recording(Path::new("/rec/a.mp4")).await,
            Err(ConversionError::Unavailable(
                UnavailableReason::FfmpegMissing
            ))
        ));

        let install = |version: &str| {
            let script = format!(
                "#!/bin/sh\ncase \"$*\" in\n\
                 *-version) echo 'ffmpeg version {version} Copyright (c)' ;;\n\
                 *-encoders) echo ' ------'; echo ' V....D libx264 H.264' ;;\n\
                 *-decoders) echo ' ------'; echo ' VFS..D hevc HEVC' ;;\n\
                 *) cat > /dev/null; echo video ;;\nesac\n"
            );
            std::fs::write(&ffmpeg, script).unwrap();
            std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        install("5.1");
        let old = converter.status().await;
        assert_eq!((old.encoder, old.unavailable), (Some("libx264"), None));
        assert_eq!(
            old.flv_unavailable,
            Some(UnavailableReason::FfmpegTooOld { required: (6, 1) })
        );
        install("6.1");
        assert_eq!(converter.status().await.flv_unavailable, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_live_stream_is_refused_while_every_slot_is_taken() {
        let converter = converter(Path::new("ffmpeg"));
        *converter.inner.capability.lock().await = Some(Capability {
            version: None,
            pipeline: Ok(Pipeline::new("libx264", None, None)),
        });
        let _playing = converter.slot(LIVE_SLOT_WAIT).await.unwrap();
        let upstream = futures::stream::pending::<Result<Bytes, std::io::Error>>();
        assert!(matches!(
            converter.live(upstream).await,
            Err(ConversionError::Busy)
        ));
    }
}
