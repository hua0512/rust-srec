//! FFmpeg command lines for the conversions.

use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

use super::mpegts::VIDEO_PID;
use super::recording::{HevcRecording, Segment};
use crate::processors::hwaccel::{
    EncoderFamily, append_preset_args, append_quality_args, plan_hw_pipeline,
};

/// Constant quality on the 0-51 scale the H.264 encoders share.
const QUALITY: u8 = 23;
/// VideoToolbox rates quality the other way round, and only on Apple silicon.
const VIDEOTOOLBOX_BITRATE: &str = "8M";
/// Media time FFmpeg reads before it settles on the streams of a live input.
/// The default of 5 s would delay the start of a live preview.
const LIVE_ANALYZE_MICROS: &str = "1000000";
/// Some hardware encoders refuse smaller pictures.
const BLANK_VIDEO: &str = "color=black:size=640x360:rate=10";

/// An H.264 encoder with the decode acceleration and device that go with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pipeline {
    encoder: &'static str,
    hwaccel: Option<&'static str>,
    device: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Latency {
    /// Whole segments, wanted as soon as possible.
    Throughput,
    /// Frames as they arrive.
    Live,
}

impl Pipeline {
    pub fn new(
        encoder: &'static str,
        hwaccel: Option<&'static str>,
        device: Option<String>,
    ) -> Self {
        Self {
            encoder,
            hwaccel,
            device,
        }
    }

    pub fn encoder(&self) -> &'static str {
        self.encoder
    }

    /// Arguments before `-i`, and those for the output video stream.
    fn video_args(&self, latency: Latency) -> (Vec<String>, Vec<String>) {
        // A CPU filter keeps decoded frames in system memory, where a stream
        // the GPU cannot decode ends up as well.
        let plan = plan_hw_pipeline(
            self.encoder,
            self.hwaccel,
            self.device.as_deref(),
            false,
            true,
            &[],
        );
        let family = EncoderFamily::from_ffmpeg_name(self.encoder);
        // Browsers and most hardware encoders take only 8-bit 4:2:0 H.264,
        // while HEVC is often 10-bit. The upload filter that VA-API and Vulkan
        // need converts by itself.
        let formats = match family {
            EncoderFamily::Vaapi | EncoderFamily::Vulkan => Vec::new(),
            _ => vec!["format=yuv420p|nv12".to_owned()],
        };

        let mut output = Vec::new();
        if let Some(filter) = plan.compose_video_filter(formats, None) {
            output.extend(["-vf".to_owned(), filter]);
        }
        output.extend(["-c:v".to_owned(), self.encoder.to_owned()]);
        let preset = match (family, latency) {
            (EncoderFamily::SoftwareCrf, _) => "ultrafast",
            (EncoderFamily::Nvenc, Latency::Throughput) => "p4",
            (EncoderFamily::Nvenc, Latency::Live) => "ll",
            (EncoderFamily::Amf, _) => "speed",
            _ => "veryfast",
        };
        append_preset_args(&mut output, self.encoder, preset);
        if family == EncoderFamily::SoftwareCrf && latency == Latency::Live {
            output.extend(["-tune", "zerolatency"].map(str::to_owned));
        }
        if family == EncoderFamily::VideoToolbox {
            output.extend(["-b:v", VIDEOTOOLBOX_BITRATE].map(str::to_owned));
        } else {
            append_quality_args(&mut output, self.encoder, QUALITY, false);
        }
        // B-frames delay live video, and make the muxer shift the first
        // segment of a recording to keep its timestamps positive.
        output.extend(["-bf", "0", "-g", "120"].map(str::to_owned));
        (plan.input_args, output)
    }
}

/// Convert HEVC from standard input to raw H.264 on standard output.
pub(super) fn trial(ffmpeg_path: &str, pipeline: &Pipeline) -> Command {
    let (input, output) = pipeline.video_args(Latency::Throughput);
    let mut command = base(ffmpeg_path);
    command
        .args(input)
        .args(["-f", "hevc", "-i", "pipe:0", "-map", "0:v:0"])
        .args(output)
        .args(["-f", "h264", "pipe:1"]);
    command
}

/// Print what FFmpeg finds in `path` to standard error. Without an output
/// this always exits with an error.
pub(super) fn describe(ffmpeg_path: &str, path: &Path) -> Command {
    let mut command = process_utils::tokio_command(ffmpeg_path);
    srec_core::utils::configure_ffmpeg_locale(&mut command);
    command
        .args(["-hide_banner", "-nostdin"])
        .args(file_input(path));
    command
}

/// Convert one segment of a recording to MPEG-TS.
///
/// Neighbouring segments come from separate processes and have to join without
/// a gap or an overlap:
/// - The time base of 90 kHz, the one MPEG-TS uses, keeps the timestamps of
///   the frames. By default they are rounded to the frame rate, which drops a
///   frame at every edge of variable frame rate or FLV input.
/// - Copied audio keeps the packets of exactly this segment. Encoded audio
///   starts with a frame of silence, so only audio that MPEG-TS players do not
///   take is encoded.
pub(super) fn segment(
    ffmpeg_path: &str,
    pipeline: &Pipeline,
    recording: &HevcRecording,
    segment: Segment,
) -> Command {
    let (input, output) = pipeline.video_args(Latency::Throughput);
    let mut command = base(ffmpeg_path);
    command.args(input);
    recorded_input(&mut command, recording, segment);
    command.args(["-map", "0:v:0", "-map", "0:a:0?"]);
    command.args(recorded_audio(recording));
    segment_output(&mut command, output, segment);
    command
}

/// What is heard in a segment without a picture.
#[derive(Debug, Clone, Copy)]
pub(super) enum Sound {
    Recorded,
    Silence,
}

/// A black segment, for a stretch the recording has no video for.
pub(super) fn blank_segment(
    ffmpeg_path: &str,
    pipeline: &Pipeline,
    recording: &HevcRecording,
    segment: Segment,
    sound: Sound,
) -> Command {
    let (input, output) = pipeline.video_args(Latency::Throughput);
    let mut command = base(ffmpeg_path);
    command.args(input).args(["-f", "lavfi", "-i", BLANK_VIDEO]);
    match (sound, recording.silence()) {
        (Sound::Recorded, _) => {
            recorded_input(&mut command, recording, segment);
            command.args(["-map", "0:v:0", "-map", "1:a:0"]);
            command.args(recorded_audio(recording));
        }
        (Sound::Silence, Some(silence)) => {
            command.args(["-f", "lavfi", "-i", &silence.source]);
            command.args(["-map", "0:v:0", "-map", "1:a:0", "-c:a", silence.encoder]);
        }
        (Sound::Silence, None) => {
            command.args(["-map", "0:v:0"]);
        }
    }
    segment_output(&mut command, output, segment);
    command
}

/// Read `recording` from the start of `segment`. Belongs behind all other
/// inputs, because the exact part of the seek is an option of the output.
fn recorded_input(command: &mut Command, recording: &HevcRecording, segment: Segment) {
    let lead = segment.start.min(recording.seek_lead());
    let seek = segment.start - lead;
    if !seek.is_zero() {
        command.args(["-ss", &seconds(seek)]);
    }
    command.args(file_input(recording.path()));
    if !lead.is_zero() {
        command.args(["-ss", &seconds(lead)]);
    }
}

fn recorded_audio(recording: &HevcRecording) -> [&'static str; 4] {
    if recording.copies_audio() {
        ["-c:a", "copy", "-copypriorss:a", "0"]
    } else {
        ["-c:a", "aac", "-b:a", "160k"]
    }
}

fn segment_output(command: &mut Command, video: Vec<String>, segment: Segment) {
    command
        .args(["-t", &seconds(segment.length)])
        .args(video)
        .args(["-enc_time_base:v", "1:90000"])
        .args(["-output_ts_offset", &seconds(segment.start)])
        .args(["-mpegts_start_pid", &VIDEO_PID.to_string()])
        .args(["-f", "mpegts", "pipe:1"]);
}

/// Convert FLV from standard input to FLV on standard output.
pub(super) fn live(ffmpeg_path: &str, pipeline: &Pipeline) -> Command {
    let (input, output) = pipeline.video_args(Latency::Live);
    let mut command = base(ffmpeg_path);
    command
        .args(input)
        .args(["-analyzeduration", LIVE_ANALYZE_MICROS])
        .args(["-f", "flv", "-i", "pipe:0"])
        .args(["-map", "0:v:0", "-map", "0:a:0?"])
        .args(output)
        .args(["-c:a", "copy", "-flush_packets", "1"])
        .args(["-flvflags", "no_duration_filesize", "-f", "flv", "pipe:1"]);
    command
}

fn base(ffmpeg_path: &str) -> Command {
    let mut command = process_utils::tokio_command(ffmpeg_path);
    srec_core::utils::configure_ffmpeg_locale(&mut command);
    command
        .args(["-hide_banner", "-nostdin", "-loglevel", "error"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// `path` as the only file FFmpeg may open. Without the prefix a name such as
/// `a:b.flv` would be taken for the address of a protocol `a`.
fn file_input(path: &Path) -> [OsString; 4] {
    let mut url = OsString::from("file:");
    url.push(path);
    [
        "-protocol_whitelist".into(),
        "file".into(),
        "-i".into(),
        url,
    ]
}

fn seconds(duration: std::time::Duration) -> String {
    format!("{:.3}", duration.as_secs_f64())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn arguments(command: &Command) -> String {
        let arguments: Vec<_> = command
            .as_std()
            .get_args()
            .map(|argument| argument.to_string_lossy())
            .collect();
        arguments.join(" ")
    }

    fn segment_arguments(container: &str, audio: &str, start: u64) -> String {
        let recording = HevcRecording::for_test(container, audio);
        let segment = Segment {
            start: Duration::from_secs(start),
            length: Duration::from_secs(6),
        };
        let pipeline = Pipeline::new("libx264", None, None);
        arguments(&super::segment("ffmpeg", &pipeline, &recording, segment))
    }

    #[test]
    fn segments_are_decoded_from_before_their_start_and_keep_playable_audio() {
        let mp4 = segment_arguments("mov,mp4,m4a,3gp,3g2,mj2", "aac (LC)", 18);
        assert!(
            mp4.contains(
                " -ss 17.000 -protocol_whitelist file -i file:/rec/a.bin -ss 1.000 -map 0:v:0 "
            ),
            "{mp4}"
        );
        assert!(mp4.contains(" -c:a copy "), "{mp4}");
        assert!(mp4.contains(" -t 6.000 "), "{mp4}");
        assert!(mp4.contains(" -output_ts_offset 18.000 "), "{mp4}");

        let ts = segment_arguments("mpegts", "opus", 18);
        assert!(
            ts.contains(" -ss 8.000 -protocol_whitelist file -i file:/rec/a.bin -ss 10.000 -map "),
            "{ts}"
        );
        assert!(ts.contains(" -c:a aac "), "{ts}");

        // A seek to the start would skip the first keyframe of an FLV file.
        let first = segment_arguments("mpegts", "aac", 0);
        assert!(!first.contains("-ss"), "{first}");
        let second = segment_arguments("mpegts", "aac", 6);
        assert!(
            second.contains("error -protocol_whitelist file -i file:/rec/a.bin -ss 6.000 -map "),
            "{second}"
        );
    }

    #[test]
    fn a_blank_segment_has_the_format_of_the_recording() {
        let blank = |audio, sound| {
            let recording = HevcRecording::for_test("mpegts", audio);
            let segment = Segment {
                start: Duration::from_secs(12),
                length: Duration::from_secs(6),
            };
            let pipeline = Pipeline::new("libx264", None, None);
            arguments(&blank_segment(
                "ffmpeg", &pipeline, &recording, segment, sound,
            ))
        };
        let aac = "aac (LC), 44100 Hz, mono, fltp, 64 kb/s";
        let recorded = blank(aac, Sound::Recorded);
        assert!(
            recorded.contains(
                " -ss 2.000 -protocol_whitelist file -i file:/rec/a.bin -ss 10.000 \
                 -map 0:v:0 -map 1:a:0 -c:a copy "
            ),
            "{recorded}"
        );
        let aac = blank(aac, Sound::Silence);
        assert!(
            aac.contains(" -i anullsrc=r=44100:cl=mono -map 0:v:0 -map 1:a:0 -c:a aac "),
            "{aac}"
        );
        let mp3 = blank("mp3, 48000 Hz, stereo, fltp", Sound::Silence);
        assert!(
            mp3.contains(" -i anullsrc=r=48000:cl=stereo -map 0:v:0 -map 1:a:0 -c:a libmp3lame "),
            "{mp3}"
        );
    }

    #[test]
    fn encoders_get_8_bit_frames_and_no_b_frames() {
        let device = Some("/dev/dri/renderD129".to_owned());
        let vaapi = live(
            "ffmpeg",
            &Pipeline::new("h264_vaapi", Some("vaapi"), device),
        );
        let vaapi = arguments(&vaapi);
        assert!(
            vaapi.contains(" -vaapi_device /dev/dri/renderD129 -hwaccel vaapi "),
            "{vaapi}"
        );
        assert!(
            vaapi.contains(" -vf format=nv12|vaapi,hwupload -c:v h264_vaapi -qp 23 -bf 0 "),
            "{vaapi}"
        );

        let nvenc = live("ffmpeg", &Pipeline::new("h264_nvenc", Some("cuda"), None));
        let nvenc = arguments(&nvenc);
        assert!(nvenc.contains(" -hwaccel cuda "), "{nvenc}");
        assert!(
            nvenc.contains(
                " -vf format=yuv420p|nv12 -c:v h264_nvenc -preset p4 -tune ll -rc vbr -cq 23 \
                 -b:v 0 -bf 0 "
            ),
            "{nvenc}"
        );
    }
}
