//! What a recording contains, and how it is divided into segments.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;

use super::capability::{Capability, UnavailableReason};
use super::{ConversionError, LEGACY_HEVC_FLV_VERSION, command};

const SEGMENT_LENGTH: Duration = Duration::from_secs(6);
/// A remainder shorter than this joins the segment before it. Containers round
/// their duration and audio outlasts video, so it may contain no frame.
const MIN_LAST_SEGMENT: Duration = Duration::from_secs(1);
/// How much earlier than a segment decoding starts. A seek can land on a
/// keyframe that is shown a few frames after the wanted position.
const SEEK_LEAD: Duration = Duration::from_secs(1);
/// MPEG-TS has no index, so a seek can land anywhere between two keyframes.
/// This covers the usual keyframe intervals of live streams.
const TS_SEEK_LEAD: Duration = Duration::from_secs(10);
const DESCRIBE_TIMEOUT: Duration = Duration::from_secs(15);
const CACHED_RECORDINGS: usize = 64;

/// A recording with HEVC video, ready to be converted in segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HevcRecording {
    path: PathBuf,
    duration: Duration,
    seek_lead: Duration,
    copies_audio: bool,
    silence: Option<Silence>,
}

/// Silence with the format of a recording's audio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Silence {
    /// An FFmpeg source filter.
    pub source: String,
    pub encoder: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Segment {
    pub start: Duration,
    pub length: Duration,
}

impl HevcRecording {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn seek_lead(&self) -> Duration {
        self.seek_lead
    }

    pub(super) fn copies_audio(&self) -> bool {
        self.copies_audio
    }

    /// `None` for a recording without audio.
    pub(super) fn silence(&self) -> Option<&Silence> {
        self.silence.as_ref()
    }

    fn segment_count(&self) -> u32 {
        let whole = self.duration.as_nanos() / SEGMENT_LENGTH.as_nanos();
        let remainder = self.duration.as_nanos() % SEGMENT_LENGTH.as_nanos();
        let extra = u128::from(remainder >= MIN_LAST_SEGMENT.as_nanos());
        u32::try_from(whole + extra).unwrap_or(u32::MAX).max(1)
    }

    pub(super) fn segment(&self, index: u32) -> Option<Segment> {
        let count = self.segment_count();
        if index >= count {
            return None;
        }
        let start = SEGMENT_LENGTH * index;
        let length = if index + 1 == count {
            self.duration.saturating_sub(start)
        } else {
            SEGMENT_LENGTH
        };
        Some(Segment { start, length })
    }

    /// An HLS playlist of every segment, addressed by `uri`.
    pub fn playlist(&self, uri: impl Fn(u32) -> String) -> String {
        let target = (SEGMENT_LENGTH + MIN_LAST_SEGMENT).as_secs();
        let mut playlist = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{target}\n\
             #EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n"
        );
        for index in 0..self.segment_count() {
            if let Some(segment) = self.segment(index) {
                let length = segment.length.as_secs_f64();
                // Writing to a `String` cannot fail.
                let _ = writeln!(playlist, "#EXTINF:{length:.3},\n{}", uri(index));
            }
        }
        playlist.push_str("#EXT-X-ENDLIST\n");
        playlist
    }
}

/// Recordings FFmpeg has described, so that a segment request does not repeat
/// it. A changed file is described again.
#[derive(Default)]
pub(super) struct RecordingCache(Mutex<HashMap<PathBuf, Cached>>);

struct Cached {
    length: u64,
    modified: Option<SystemTime>,
    recording: Arc<HevcRecording>,
}

impl RecordingCache {
    pub async fn get_or_read(
        &self,
        ffmpeg_path: &str,
        path: &Path,
        capability: &Capability,
    ) -> Result<Arc<HevcRecording>, ConversionError> {
        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|error| srec_core::CoreError::io_path("metadata", path, error))?;
        let length = metadata.len();
        let modified = metadata.modified().ok();
        if let Some(cached) = self.0.lock().get(path)
            && cached.length == length
            && cached.modified == modified
        {
            return Ok(Arc::clone(&cached.recording));
        }

        let command = command::describe(ffmpeg_path, path);
        let output =
            crate::tool_support::run_capture(command, None, DESCRIBE_TIMEOUT, "ffmpeg").await?;
        let contents = Contents::parse(&output.stderr);
        let recording = Arc::new(contents.into_recording(path, capability)?);

        let mut recordings = self.0.lock();
        if recordings.len() >= CACHED_RECORDINGS {
            recordings.clear();
        }
        recordings.insert(
            path.to_path_buf(),
            Cached {
                length,
                modified,
                recording: Arc::clone(&recording),
            },
        );
        Ok(recording)
    }
}

/// What `ffmpeg -i` prints about a file.
#[derive(Debug, Default, PartialEq, Eq)]
struct Contents {
    /// Demuxer names, such as `mov,mp4,m4a,3gp,3g2,mj2`.
    container: String,
    duration: Option<Duration>,
    /// Codec and what follows it, such as `hevc (Main), yuv420p(tv)`.
    video: Option<String>,
    audio: Option<String>,
}

impl Contents {
    fn parse(stderr: &str) -> Self {
        let mut contents = Self::default();
        for line in stderr.lines().map(str::trim_start) {
            if let Some(input) = line.strip_prefix("Input #0, ") {
                contents.container = input.split(", from ").next().unwrap_or(input).to_owned();
            } else if let Some(duration) = line.strip_prefix("Duration: ") {
                contents.duration = duration.split(',').next().and_then(parse_duration);
            } else if line.starts_with("Stream #0:") {
                // Only the first stream of each kind is converted.
                let slot_and_description = [
                    (&mut contents.video, ": Video: "),
                    (&mut contents.audio, ": Audio: "),
                ];
                for (slot, marker) in slot_and_description {
                    if let Some((_, description)) = line.split_once(marker) {
                        slot.get_or_insert_with(|| description.to_owned());
                    }
                }
            }
        }
        contents
    }

    fn into_recording(
        self,
        path: &Path,
        capability: &Capability,
    ) -> Result<HevcRecording, ConversionError> {
        let video = self.video.as_deref().unwrap_or_default();
        if self.container == "flv" {
            capability.for_flv().map_err(ConversionError::Unavailable)?;
            // How versions that do not know codec ID 12 print it.
            if video.starts_with("none ([12]") {
                return Err(ConversionError::Unavailable(
                    UnavailableReason::FfmpegTooOld {
                        required: LEGACY_HEVC_FLV_VERSION,
                    },
                ));
            }
        }
        if codec(video) != "hevc" {
            return Err(ConversionError::NotHevc);
        }
        Ok(HevcRecording {
            path: path.to_path_buf(),
            duration: self
                .duration
                .filter(|duration| !duration.is_zero())
                .ok_or(ConversionError::UnknownDuration)?,
            seek_lead: if self.container == "mpegts" {
                TS_SEEK_LEAD
            } else {
                SEEK_LEAD
            },
            copies_audio: self
                .audio
                .as_deref()
                .is_none_or(|audio| matches!(codec(audio), "aac" | "mp3")),
            silence: self.audio.as_deref().map(Silence::like),
        })
    }
}

impl Silence {
    /// For audio FFmpeg describes like `aac (LC), 48000 Hz, stereo, fltp`.
    fn like(audio: &str) -> Self {
        let rate = audio
            .split(", ")
            .find_map(|field| field.strip_suffix(" Hz")?.parse::<u32>().ok())
            .unwrap_or(48_000);
        let layout = if audio.contains(", mono") {
            "mono"
        } else {
            "stereo"
        };
        Self {
            source: format!("anullsrc=r={rate}:cl={layout}"),
            encoder: if codec(audio) == "mp3" {
                "libmp3lame"
            } else {
                "aac"
            },
        }
    }
}

/// The codec name a stream description starts with.
fn codec(description: &str) -> &str {
    description.split([' ', ',']).next().unwrap_or_default()
}

/// Parse `HH:MM:SS.cc`; `N/A` is unknown.
fn parse_duration(text: &str) -> Option<Duration> {
    let mut parts = text.trim().splitn(3, ':');
    let hours: u64 = parts.next()?.parse().ok()?;
    let minutes: u64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    let seconds = Duration::try_from_secs_f64(seconds).ok()?;
    Some(Duration::from_secs(hours * 3600 + minutes * 60) + seconds)
}

#[cfg(test)]
impl HevcRecording {
    pub(super) fn for_test(container: &str, audio: &str) -> Self {
        let contents = Contents {
            container: container.to_owned(),
            duration: Some(Duration::from_secs(60)),
            video: Some("hevc (Main)".to_owned()),
            audio: Some(audio.to_owned()),
        };
        contents
            .into_recording(Path::new("/rec/a.bin"), &tests::capability("9.1"))
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::super::command::Pipeline;
    use super::*;

    const FLV: &str = "\
Input #0, flv, from 'file:/rec/Video: h264, Duration: 1.flv':
  Metadata:
    encoder         : Lavf62.13.102
  Duration: 01:02:20.08, start: 0.046000, bitrate: 1161 kb/s
  Stream #0:0: Video: hevc (Main), yuv420p(tv), 1280x720, 30 fps, 30 tbr, 1k tbn
  Stream #0:1: Audio: aac (LC), 48000 Hz, stereo, fltp, 128 kb/s
At least one output file must be specified
";

    pub(super) fn capability(version: &str) -> Capability {
        Capability {
            version: Some(version.to_owned()),
            pipeline: Ok(Pipeline::new("libx264", None, None)),
        }
    }

    fn read(stderr: &str, version: &str) -> Result<HevcRecording, ConversionError> {
        Contents::parse(stderr).into_recording(Path::new("/rec/a.flv"), &capability(version))
    }

    fn lasting(duration: Duration) -> HevcRecording {
        HevcRecording {
            duration,
            ..HevcRecording::for_test("flv", "aac")
        }
    }

    #[test]
    fn a_description_gives_codec_and_duration_or_says_what_is_missing() {
        let recording = read(FLV, "9.1").unwrap();
        assert_eq!(recording.duration, Duration::from_millis(3_740_080));
        assert!(recording.copies_audio);

        let unknown = FLV.replace("01:02:20.08", "N/A");
        assert!(matches!(
            read(&unknown, "9.1"),
            Err(ConversionError::UnknownDuration)
        ));

        let h264 = FLV.replace("hevc (Main)", "h264 (High)");
        assert!(matches!(read(&h264, "9.1"), Err(ConversionError::NotHevc)));
        let audio_only = "Input #0, mp3, from 'a':\n  Stream #0:0: Audio: mp3, 48000 Hz\n";
        assert!(matches!(
            read(audio_only, "9.1"),
            Err(ConversionError::NotHevc)
        ));

        let legacy = FLV.replace("hevc (Main)", "none ([12][0][0][0] / 0x000C)");
        for (stderr, version, expected) in
            [(legacy.as_str(), "7.1.1", (8, 0)), (FLV, "5.1", (6, 1))]
        {
            assert!(
                matches!(
                    read(stderr, version),
                    Err(ConversionError::Unavailable(UnavailableReason::FfmpegTooOld { required }))
                        if required == expected
                ),
                "{version}"
            );
        }
    }

    #[test]
    fn segments_cover_the_recording_without_a_tiny_last_one() {
        for (millis, expected) in [
            (500, vec![500]),
            (6_000, vec![6_000]),
            (12_900, vec![6_000, 6_900]),
            (13_000, vec![6_000, 6_000, 1_000]),
        ] {
            let recording = lasting(Duration::from_millis(millis));
            let segments: Vec<_> = (0..).map_while(|index| recording.segment(index)).collect();
            let mut position = Duration::ZERO;
            for segment in &segments {
                assert_eq!(segment.start, position);
                position += segment.length;
            }
            let lengths: Vec<_> = segments.iter().map(|s| s.length.as_millis()).collect();
            assert_eq!(lengths, expected);
        }

        assert_eq!(
            lasting(Duration::from_millis(12_900)).playlist(|index| format!("s/{index}")),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:7\n#EXT-X-MEDIA-SEQUENCE:0\n\
             #EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF:6.000,\ns/0\n#EXTINF:6.900,\ns/1\n#EXT-X-ENDLIST\n"
        );
    }
}
