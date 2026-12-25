//! What the FFmpeg for playback can do.

use std::time::Duration;

use tracing::debug;

use super::command::{self, Pipeline};
use crate::processors::hwaccel::probe::{HevcToH264Support, list_hevc_to_h264_support};

/// Reads HEVC in FLV as the enhanced FLV specification writes it, which is how
/// recordings of `bigo://` streams and [`super::flv_input`] do.
const ENHANCED_HEVC_FLV_VERSION: (u32, u32) = (6, 1);
/// Also reads HEVC under codec ID 12, the older form most CDNs send and
/// recordings of them keep.
pub(super) const LEGACY_HEVC_FLV_VERSION: (u32, u32) = (8, 0);

/// Two black 640x360 frames. Hardware decoders and encoders reject much
/// smaller sizes.
const SAMPLE: &[u8] = include_bytes!("probe.h265");
const TRIAL_TIMEOUT: Duration = Duration::from_secs(5);

/// What an FFmpeg lacks for converting HEVC to H.264.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnavailableReason {
    #[error("FFmpeg was not found")]
    FfmpegMissing,
    #[error("Reading this FLV video needs FFmpeg {}.{} or newer", .required.0, .required.1)]
    FfmpegTooOld { required: (u32, u32) },
    #[error("FFmpeg was built without an HEVC decoder")]
    HevcDecoderMissing,
    #[error("FFmpeg has no working H.264 encoder")]
    H264EncoderMissing,
}

#[derive(Debug, Clone)]
pub(super) struct Capability {
    pub version: Option<String>,
    /// How to convert, or why it is impossible.
    pub pipeline: Result<Pipeline, UnavailableReason>,
}

impl Capability {
    pub async fn check(ffmpeg_path: &str) -> Self {
        let Some(support) = list_hevc_to_h264_support(ffmpeg_path).await else {
            return Self {
                version: None,
                pipeline: Err(UnavailableReason::FfmpegMissing),
            };
        };
        let pipeline = if support.hevc_decoder {
            first_working_pipeline(ffmpeg_path, &support)
                .await
                .ok_or(UnavailableReason::H264EncoderMissing)
        } else {
            Err(UnavailableReason::HevcDecoderMissing)
        };
        Self {
            version: support.version,
            pipeline,
        }
    }

    /// The pipeline when HEVC in enhanced FLV can be read too.
    pub fn for_flv(&self) -> Result<&Pipeline, UnavailableReason> {
        let pipeline = self.pipeline.as_ref().map_err(|reason| *reason)?;
        if self.is_older_than(ENHANCED_HEVC_FLV_VERSION) {
            return Err(UnavailableReason::FfmpegTooOld {
                required: ENHANCED_HEVC_FLV_VERSION,
            });
        }
        Ok(pipeline)
    }

    fn is_older_than(&self, required: (u32, u32)) -> bool {
        self.version
            .as_deref()
            .and_then(release_version)
            .is_some_and(|version| version < required)
    }
}

/// The release a version string names. Builds of the development branch, such
/// as `N-122015-g6a14a93af5`, name none and count as current.
fn release_version(version: &str) -> Option<(u32, u32)> {
    let version = version.strip_prefix('n').unwrap_or(version);
    let mut parts = version.split(|c: char| !c.is_ascii_digit());
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().and_then(|minor| minor.parse().ok());
    Some((major, minor.unwrap_or(0)))
}

/// Convert the sample with each candidate until one succeeds. Whether an
/// encoder, its device and its decode acceleration work together depends on
/// the driver, so only a trial tells.
async fn first_working_pipeline(
    ffmpeg_path: &str,
    support: &HevcToH264Support,
) -> Option<Pipeline> {
    let mut candidates = Vec::new();
    for candidate in &support.hardware {
        for device in &candidate.devices {
            for hwaccel in [Some(candidate.hwaccel), None] {
                candidates.push(Pipeline::new(candidate.encoder, hwaccel, device.clone()));
            }
        }
    }
    if support.libx264 {
        candidates.push(Pipeline::new("libx264", None, None));
    }
    for pipeline in candidates {
        if converts_sample(ffmpeg_path, &pipeline).await {
            return Some(pipeline);
        }
    }
    None
}

async fn converts_sample(ffmpeg_path: &str, pipeline: &Pipeline) -> bool {
    let command = command::trial(ffmpeg_path, pipeline);
    match crate::tool_support::run_capture(command, Some(SAMPLE), TRIAL_TIMEOUT, "ffmpeg").await {
        // FFmpeg can succeed without having decoded a frame.
        Ok(output) => output.status.success() && !output.stdout.is_empty(),
        Err(error) => {
            debug!(%error, encoder = pipeline.encoder(), "HEVC conversion trial failed");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hevc_in_flv_needs_a_release_that_reads_it() {
        let too_old = Err(UnavailableReason::FfmpegTooOld { required: (6, 1) });
        for (version, expected) in [
            (Some("4.4.2-0ubuntu0.22.04.1"), too_old),
            (Some("5.1.6-0+deb12u1"), too_old),
            (Some("6.0"), too_old),
            (Some("6.1.1-3ubuntu5"), Ok(())),
            (Some("n7.1.1-56-gc2184b65d2-20251207"), Ok(())),
            (Some("9.1"), Ok(())),
            (Some("N-122015-g6a14a93af5-20251207"), Ok(())),
            (Some("2026-11-30-git-e30369bc1c-full_build"), Ok(())),
            (None, Ok(())),
        ] {
            let capability = Capability {
                version: version.map(str::to_owned),
                pipeline: Ok(Pipeline::new("libx264", None, None)),
            };
            assert_eq!(capability.for_flv().map(drop), expected, "{version:?}");
        }
    }
}
