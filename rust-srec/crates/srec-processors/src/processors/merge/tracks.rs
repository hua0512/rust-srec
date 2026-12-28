//! Checks that recording parts can be joined by stream copy.
//!
//! FFmpeg's `concat` demuxer takes its tracks from the first part, matches the
//! tracks of the other parts to them by index, and describes the joined tracks
//! with the first part's codec setup. It also reads every timestamp in the time
//! base of the first part's track. A track that does not fit is dropped,
//! garbled or played at the wrong speed, and FFmpeg still exits successfully.
//!
//! Track order and time bases belong to the container, so a stream copy into
//! another file can change them. Codecs and their setup cannot be changed
//! without re-encoding.

use std::time::Duration;

use process_utils::tokio_command;
use serde::Deserialize;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::tool_support::{CaptureError, run_contained_capture_typed};

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// What `ffprobe` reports about one part.
#[derive(Debug, Deserialize)]
struct Part {
    #[serde(default, rename = "streams")]
    tracks: Vec<Track>,
    format: Container,
}

#[derive(Debug, Deserialize)]
struct Container {
    format_name: String,
    /// In seconds.
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Track {
    index: u32,
    codec_type: Option<String>,
    codec_name: Option<String>,
    profile: Option<String>,
    sample_rate: Option<String>,
    time_base: Option<String>,
    /// Hash of the codec setup kept outside the packets, if there is one.
    extradata_hash: Option<String>,
}

/// What [`check`] finds out about the parts of a recording.
#[derive(Debug)]
pub(super) struct Checked {
    pub fit: Fit,
    /// Length of each part in seconds. The `concat` demuxer starts the next part
    /// after this time. Empty for a [`Fit::Misfit`].
    pub durations: Vec<Option<f64>>,
}

impl Checked {
    fn misfit(index: usize, reason: String) -> Self {
        Self {
            fit: Fit::Misfit { index, reason },
            durations: Vec::new(),
        }
    }
}

/// How the parts of a recording can be joined by stream copy.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fit {
    /// As they are.
    Direct,
    /// Once these parts have the track order and time bases of the others.
    Rewrapped(Vec<Rewrap>),
    /// Not without re-encoding.
    Misfit { index: usize, reason: String },
}

/// The MP4 copy of a part that fits the other parts.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Rewrap {
    /// Position of the part.
    pub index: usize,
    /// Tracks of the part, in the order the copy needs them.
    pub tracks: Vec<u32>,
    /// Units per second of the video track. Audio tracks use their sample rate.
    pub video_timescale: Option<u32>,
}

impl Part {
    fn is_mpegts(&self) -> bool {
        self.format.format_name == "mpegts"
    }

    fn is_mp4(&self) -> bool {
        self.format.format_name.split(',').any(|name| name == "mp4")
    }

    /// The audio and video tracks.
    fn media(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|track| track.kind().is_some())
    }

    /// The track of this part that takes the place of `track` of `other`: the
    /// one of the same kind with the same rank among its kind.
    fn counterpart(&self, other: &Self, track: &Track) -> Option<&Track> {
        let same_kind = |candidate: &&Track| candidate.kind() == track.kind();
        let rank = other
            .media()
            .filter(same_kind)
            .take_while(|candidate| candidate.index != track.index)
            .count();
        self.media().filter(same_kind).nth(rank)
    }

    /// Whether the tracks of `part` have the positions and time bases of the
    /// tracks they continue.
    fn has_layout_of(&self, part: &Self) -> bool {
        part.media().all(|track| {
            self.counterpart(part, track)
                .is_some_and(|base| base.index == track.index && base.time_base == track.time_base)
        })
    }

    fn hevc_setup(&self) -> Option<&str> {
        self.media()
            .find(|track| track.codec_name.as_deref() == Some("hevc"))
            .and_then(|track| track.extradata_hash.as_deref())
    }
}

impl Track {
    fn kind(&self) -> Option<&str> {
        self.codec_type
            .as_deref()
            .filter(|kind| matches!(*kind, "audio" | "video"))
    }

    fn codec(&self) -> &str {
        self.codec_name.as_deref().unwrap_or("unknown")
    }

    /// Units per second, if the time base has whole ones.
    fn timescale(&self) -> Option<u32> {
        self.time_base.as_deref()?.strip_prefix("1/")?.parse().ok()
    }

    /// Whether audio of the same codec needs another decoder setup. `ffprobe`
    /// may report one setup with different values, depending on whether it
    /// reached the audio, so an equal setup settles it.
    fn audio_setup_differs(&self, other: &Self) -> bool {
        fn differ(a: &Option<String>, b: &Option<String>) -> bool {
            matches!((a, b), (Some(a), Some(b)) if a != b && a != "unknown" && b != "unknown")
        }
        let same_setup =
            self.extradata_hash.is_some() && self.extradata_hash == other.extradata_hash;
        !same_setup
            && (differ(&self.sample_rate, &other.sample_rate)
                || differ(&self.profile, &other.profile))
    }
}

/// Why the content of `part` cannot follow that of `first`, or `None` if it
/// can. A part may lack tracks that the first part has.
fn mismatch(first: &Part, part: &Part) -> Option<String> {
    if first.is_mpegts() != part.is_mpegts() {
        // MPEG-TS packets carry the codec setup that other containers keep
        // outside them.
        return Some("only one of them is an MPEG-TS file".to_owned());
    }
    part.media().find_map(|track| {
        let kind = track.kind()?;
        let Some(base) = first.counterpart(part, track) else {
            return Some(format!("the first part has no matching {kind} track"));
        };
        if base.codec() != track.codec() {
            return Some(format!(
                "the {kind} codec changes from {} to {}",
                base.codec(),
                track.codec()
            ));
        }
        (kind == "audio" && base.audio_setup_differs(track))
            .then(|| "the audio sample rate or profile changes".to_owned())
    })
}

/// What it takes to give parts of matching content the same track order and
/// time bases.
fn align(parts: &[Part]) -> Fit {
    let Some(first) = parts.first() else {
        return Fit::Direct;
    };
    let Some(odd) = parts.iter().position(|part| !first.has_layout_of(part)) else {
        return Fit::Direct;
    };
    // Only the MP4 muxer writes a requested time base, and the first part has
    // every kind of track that the others have.
    let tracks = first.media().count();
    let Some(model) = parts
        .iter()
        .filter(|part| part.is_mp4() && part.media().count() == tracks)
        .max_by_key(|model| {
            parts
                .iter()
                .filter(|part| model.has_layout_of(part))
                .count()
        })
    else {
        return Fit::Misfit {
            index: odd,
            reason: "their tracks are timed differently or in a different order".to_owned(),
        };
    };
    Fit::Rewrapped(
        parts
            .iter()
            .enumerate()
            .filter(|(_, part)| !model.has_layout_of(part))
            .map(|(index, part)| Rewrap {
                index,
                tracks: model
                    .media()
                    .filter_map(|track| part.counterpart(model, track))
                    .map(|track| track.index)
                    .collect(),
                video_timescale: model
                    .media()
                    .find(|track| track.kind() == Some("video"))
                    .and_then(Track::timescale),
            })
            .collect(),
    )
}

/// Checks whether FFmpeg can join `videos` by stream copy.
pub(super) async fn check(
    ffmpeg_path: &str,
    ffprobe_path: &str,
    videos: &[String],
    cancel: &CancellationToken,
) -> Result<Checked, CaptureError> {
    let mut parts: Vec<Part> = Vec::with_capacity(videos.len());
    for video in videos {
        let part = probe(ffprobe_path, video, cancel).await?;
        if let Some(first) = parts.first()
            && let Some(reason) = mismatch(first, &part)
        {
            return Ok(Checked::misfit(parts.len(), reason));
        }
        parts.push(part);
    }

    // The concat demuxer moves changed H.264 parameter sets into the packets,
    // but not HEVC ones. Those only reach the decoder if the part repeats them
    // in its packets, and then also replace the first part's.
    let mut setups = parts.iter().filter_map(Part::hevc_setup);
    let first_setup = setups.next();
    if setups.any(|setup| Some(setup) != first_setup) {
        for (index, video) in videos.iter().enumerate().skip(1) {
            if parts[index].hevc_setup().is_some()
                && !repeats_hevc_parameter_sets(ffmpeg_path, video, cancel).await?
            {
                let reason = "the HEVC video settings change".to_owned();
                return Ok(Checked::misfit(index, reason));
            }
        }
    }
    Ok(Checked {
        fit: align(&parts),
        durations: parts
            .iter()
            .map(|part| part.format.duration.as_deref()?.parse().ok())
            .collect(),
    })
}

async fn probe(
    ffprobe_path: &str,
    video: &str,
    cancel: &CancellationToken,
) -> Result<Part, CaptureError> {
    let mut command = tokio_command(ffprobe_path);
    command.args([
        "-v",
        "error",
        "-show_data_hash",
        "md5",
        "-show_entries",
        "stream=index,codec_type,codec_name,profile,sample_rate,time_base,extradata_hash:format=format_name,duration",
        "-of",
        "json",
        "-i",
        video,
    ]);
    let stdout = capture(command, "ffprobe", video, cancel).await?;
    serde_json::from_str(&stdout).map_err(|error| {
        CaptureError::Failed(srec_core::CoreError::PipelineError(format!(
            "ffprobe output for {video} is not readable: {error}"
        )))
    })
}

/// Whether the first HEVC keyframe carries its own sequence parameter set.
async fn repeats_hevc_parameter_sets(
    ffmpeg_path: &str,
    video: &str,
    cancel: &CancellationToken,
) -> Result<bool, CaptureError> {
    let mut command = tokio_command(ffmpeg_path);
    // Prints one line per packet that is left, after `#` header lines. Without
    // a parameter set no packet is left, and `-t` ends the search.
    command.args(["-v", "error", "-t", "2", "-i", video, "-map", "0:v:0"]);
    command.args(["-c", "copy", "-frames:v", "1"]);
    command.args(["-bsf:v", "filter_units=pass_types=33"]);
    command.args(["-f", "framecrc", "-"]);
    let stdout = capture(command, "ffmpeg", video, cancel).await?;
    Ok(stdout
        .lines()
        .any(|line| !line.is_empty() && !line.starts_with('#')))
}

async fn capture(
    command: Command,
    tool: &str,
    video: &str,
    cancel: &CancellationToken,
) -> Result<String, CaptureError> {
    let output = run_contained_capture_typed(
        command,
        None,
        PROBE_TIMEOUT,
        tool,
        Some(cancel),
        |error| warn!(%error, tool, "cleanup could not be confirmed"),
    )
    .await?;
    if !output.status.success() {
        return Err(CaptureError::Failed(srec_core::CoreError::PipelineError(
            format!(
                "{tool} could not read {video} ({}): {}",
                output.status,
                output.stderr.trim()
            ),
        )));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(format_name: &str, tracks: &[(&str, &str, &str, &str, &str)]) -> Part {
        let tracks: Vec<_> = tracks
            .iter()
            .enumerate()
            .map(|(index, (kind, codec, profile, rate, hash))| {
                serde_json::json!({
                    "index": index,
                    "codec_type": kind,
                    "codec_name": codec,
                    "profile": profile,
                    "sample_rate": (!rate.is_empty()).then_some(rate),
                    "extradata_hash": (!hash.is_empty()).then_some(hash),
                })
            })
            .collect();
        serde_json::from_value(serde_json::json!({
            "streams": tracks,
            "format": { "format_name": format_name },
        }))
        .unwrap()
    }

    #[test]
    fn only_content_that_the_first_part_describes_can_follow_it() {
        const H264: (&str, &str, &str, &str, &str) = ("video", "h264", "High", "", "v1");
        const HEVC: (&str, &str, &str, &str, &str) = ("video", "hevc", "Main", "", "v2");
        const LC: (&str, &str, &str, &str, &str) = ("audio", "aac", "LC", "44100", "stereo");
        const LC_MONO: (&str, &str, &str, &str, &str) = ("audio", "aac", "LC", "44100", "mono");
        const LC_48K: (&str, &str, &str, &str, &str) = ("audio", "aac", "LC", "48000", "48k");
        const HE: (&str, &str, &str, &str, &str) = ("audio", "aac", "HE-AACv2", "44100", "he");
        const HE_UNREAD: (&str, &str, &str, &str, &str) =
            ("audio", "aac", "unknown", "22050", "he");
        const MP3: (&str, &str, &str, &str, &str) = ("audio", "mp3", "unknown", "44100", "");
        const DATA: (&str, &str, &str, &str, &str) = ("data", "timed_id3", "unknown", "", "");

        for (first, next, fits) in [
            (&[H264, LC][..], &[H264, LC][..], true),
            (&[H264, LC], &[H264], true),
            (&[H264, LC], &[H264, LC, DATA], true),
            (&[H264, LC], &[H264, LC_MONO], true),
            (&[H264, HE_UNREAD], &[H264, HE], true),
            (&[H264], &[H264, LC], false),
            (&[LC], &[H264, LC], false),
            (&[H264, LC], &[LC, H264], true),
            (&[H264, LC], &[H264, LC, LC], false),
            (&[H264, LC], &[HEVC, LC], false),
            (&[H264, LC], &[H264, MP3], false),
            (&[H264, LC], &[H264, LC_48K], false),
            (&[H264, LC], &[H264, HE], false),
        ] {
            let reason = mismatch(&part("flv", first), &part("flv", next));
            assert_eq!(reason.is_none(), fits, "{first:?} + {next:?}: {reason:?}");
        }
        assert!(mismatch(&part("flv", &[H264]), &part("mpegts", &[H264])).is_some());
    }

    #[test]
    fn parts_with_another_track_layout_are_rewrapped_like_most_mp4_parts() {
        const MP4: &str = "mov,mp4,m4a,3gp,3g2,mj2";
        let part = |format_name: &str, tracks: &[(&str, &str)]| -> Part {
            let tracks: Vec<_> = tracks
                .iter()
                .enumerate()
                .map(|(index, (kind, time_base))| {
                    serde_json::json!({
                        "index": index, "codec_type": kind, "time_base": time_base,
                    })
                })
                .collect();
            serde_json::from_value(serde_json::json!({
                "streams": tracks,
                "format": { "format_name": format_name },
            }))
            .unwrap()
        };
        let flv = || part("flv", &[("video", "1/1000"), ("audio", "1/1000")]);
        let flv_audio_first = || part("flv", &[("audio", "1/1000"), ("video", "1/1000")]);
        let mp4 = |timescale| part(MP4, &[("video", timescale), ("audio", "1/44100")]);
        let rewrap = |index, tracks: &[u32], video_timescale| Rewrap {
            index,
            tracks: tracks.to_vec(),
            video_timescale,
        };

        assert_eq!(align(&[flv(), flv()]), Fit::Direct);
        assert_eq!(
            align(&[mp4("1/15360"), part(MP4, &[("video", "1/15360")])]),
            Fit::Direct
        );
        assert_eq!(
            align(&[flv(), mp4("1/15360"), flv_audio_first()]),
            Fit::Rewrapped(vec![
                rewrap(0, &[0, 1], Some(15360)),
                rewrap(2, &[1, 0], Some(15360)),
            ])
        );
        assert_eq!(
            align(&[mp4("1/30000"), mp4("1/15360"), mp4("1/15360")]),
            Fit::Rewrapped(vec![rewrap(0, &[0, 1], Some(15360))])
        );
        // An MP4 part without audio cannot show where the audio track belongs.
        for parts in [
            [flv(), part(MP4, &[("video", "1/15360")])],
            [flv(), flv_audio_first()],
        ] {
            assert!(matches!(align(&parts), Fit::Misfit { index: 1, .. }));
        }
    }

    #[tokio::test]
    #[ignore = "requires ffmpeg with libx265, and ffprobe"]
    async fn changed_hevc_settings_fit_only_if_the_packets_repeat_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut videos = Vec::new();
        for (name, size, repeat) in [
            ("small", "128x96", 0),
            ("large", "160x128", 0),
            ("large-repeated", "160x128", 1),
        ] {
            let path = dir.path().join(format!("{name}.mp4"));
            let source = format!("testsrc2=size={size}:rate=25:duration=0.4");
            let params = format!("log-level=error:repeat-headers={repeat}");
            let mut command = tokio_command("ffmpeg");
            command
                .args(["-v", "error", "-f", "lavfi", "-i", &source])
                .args(["-c:v", "libx265", "-x265-params", &params])
                .arg(&path);
            let cancel = CancellationToken::new();
            capture(command, "ffmpeg", name, &cancel).await.unwrap();
            videos.push(path.to_string_lossy().into_owned());
        }
        let [small, large, repeated] = videos.try_into().unwrap();

        for (parts, misfit) in [
            (vec![&small, &small], None),
            (vec![&small, &large], Some(1)),
            (vec![&small, &repeated], None),
            // The repeated settings of the second part replace the first ones.
            (vec![&small, &repeated, &small], Some(2)),
        ] {
            let parts: Vec<String> = parts.into_iter().cloned().collect();
            let fit = check("ffmpeg", "ffprobe", &parts, &CancellationToken::new())
                .await
                .unwrap();
            let found = match fit.fit {
                Fit::Misfit { index, .. } => Some(index),
                _ => None,
            };
            assert_eq!(found, misfit, "{parts:?}");
        }
    }
}
