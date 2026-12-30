//! Remux/transcode processor for converting video formats.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::process::Command;
use tracing::{debug, info, warn};

use super::content_check::{ContentCheck, KeptSources, TrackHandling};
use super::hwaccel::{
    append_preset_args, append_quality_args, non_empty_trimmed, plan_hw_pipeline,
};
use super::outputs::{OutputBatch, output_size};
use super::traits::{
    ConfigProblem, Processor, ProcessorContext, ProcessorInput, ProcessorOutput, ProcessorType,
    TimeAnchor,
};
use super::utils::{get_extension, is_media, parse_config_or_default};
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{
    FileFlow, FileKind, JobLogEntry, MadeFrom, Needs, ProcessorContract, Produces, SkipReason,
    Tool, VideoRole, WrittenFile,
};

use super::paths::{remux_command_path as make_absolute, remux_comparison_key as comparison_key};

/// What a file gets after its name when it would otherwise be written over the
/// input it is made from.
const SUFFIX_IN_PLACE: &str = "_remux";

/// Video codec options.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VideoCodec {
    /// Copy video stream without re-encoding.
    #[default]
    Copy,
    /// H.264/AVC software codec (`libx264`).
    H264,
    /// H.265/HEVC software codec (`libx265`).
    H265,
    /// VP9 software codec (`libvpx-vp9`).
    Vp9,
    /// AV1 software codec (`libaom-av1`).
    Av1,
    /// AV1 software codec (`libsvtav1`).
    SvtAv1,
    /// H.264 NVENC (NVIDIA hardware encoder).
    H264Nvenc,
    /// H.265 NVENC (NVIDIA hardware encoder).
    HevcNvenc,
    /// AV1 NVENC (NVIDIA hardware encoder, requires RTX 4000+).
    Av1Nvenc,
    /// H.264 QSV (Intel Quick Sync Video).
    H264Qsv,
    /// H.265/HEVC QSV (Intel Quick Sync Video).
    HevcQsv,
    /// AV1 QSV (Intel Quick Sync Video, Arc / Core Ultra+).
    Av1Qsv,
    /// VP9 QSV (Intel Quick Sync Video).
    Vp9Qsv,
    /// H.264 VA-API (Linux Intel / AMD).
    H264Vaapi,
    /// H.265/HEVC VA-API (Linux Intel / AMD).
    HevcVaapi,
    /// AV1 VA-API (Linux Intel Arc / AMD RDNA 3+).
    Av1Vaapi,
    /// VP9 VA-API (Linux Intel / AMD).
    Vp9Vaapi,
    /// H.264 VideoToolbox (macOS).
    H264Videotoolbox,
    /// H.265/HEVC VideoToolbox (macOS).
    HevcVideotoolbox,
    /// H.264 AMF (AMD).
    H264Amf,
    /// H.265/HEVC AMF (AMD).
    HevcAmf,
    /// AV1 AMF (AMD RX 7000+ / RDNA 3+).
    Av1Amf,
    /// H.264 Vulkan Video.
    H264Vulkan,
    /// H.265/HEVC Vulkan Video.
    HevcVulkan,
    /// AV1 Vulkan Video.
    Av1Vulkan,
    /// Custom FFmpeg encoder name (e.g. `"h264_v4l2m2m"`).
    Custom(String),
}

impl VideoCodec {
    fn from_wire_str(raw: &str) -> Self {
        let trimmed = raw.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "copy" => Self::Copy,
            "h264" | "libx264" => Self::H264,
            "h265" | "hevc" | "libx265" => Self::H265,
            "vp9" | "libvpx-vp9" => Self::Vp9,
            "av1" | "libaom-av1" => Self::Av1,
            "libsvtav1" | "svtav1" | "svt_av1" | "svt-av1" => Self::SvtAv1,
            "h264nvenc" | "h264_nvenc" => Self::H264Nvenc,
            "hevcnvenc" | "hevc_nvenc" | "h265nvenc" | "h265_nvenc" => Self::HevcNvenc,
            "av1nvenc" | "av1_nvenc" => Self::Av1Nvenc,
            "h264_qsv" | "h264qsv" => Self::H264Qsv,
            "hevc_qsv" | "hevcqsv" | "h265_qsv" | "h265qsv" => Self::HevcQsv,
            "av1_qsv" | "av1qsv" => Self::Av1Qsv,
            "vp9_qsv" | "vp9qsv" => Self::Vp9Qsv,
            "h264_vaapi" | "h264vaapi" => Self::H264Vaapi,
            "hevc_vaapi" | "hevcvaapi" | "h265_vaapi" | "h265vaapi" => Self::HevcVaapi,
            "av1_vaapi" | "av1vaapi" => Self::Av1Vaapi,
            "vp9_vaapi" | "vp9vaapi" => Self::Vp9Vaapi,
            "h264_videotoolbox" | "h264videotoolbox" => Self::H264Videotoolbox,
            "hevc_videotoolbox" | "hevcvideotoolbox" | "h265_videotoolbox" | "h265videotoolbox" => {
                Self::HevcVideotoolbox
            }
            "h264_amf" | "h264amf" => Self::H264Amf,
            "hevc_amf" | "hevcamf" | "h265_amf" | "h265amf" => Self::HevcAmf,
            "av1_amf" | "av1amf" => Self::Av1Amf,
            "h264_vulkan" | "h264vulkan" => Self::H264Vulkan,
            "hevc_vulkan" | "hevcvulkan" | "h265_vulkan" | "h265vulkan" => Self::HevcVulkan,
            "av1_vulkan" | "av1vulkan" => Self::Av1Vulkan,
            _ => Self::Custom(trimmed.to_string()),
        }
    }

    fn wire_name(&self) -> &str {
        match self {
            Self::Copy => "copy",
            Self::H264 => "h264",
            Self::H265 => "h265",
            Self::Vp9 => "vp9",
            Self::Av1 => "av1",
            Self::SvtAv1 => "libsvtav1",
            Self::H264Nvenc => "h264nvenc",
            Self::HevcNvenc => "hevcnvenc",
            Self::Av1Nvenc => "av1nvenc",
            Self::H264Qsv => "h264_qsv",
            Self::HevcQsv => "hevc_qsv",
            Self::Av1Qsv => "av1_qsv",
            Self::Vp9Qsv => "vp9_qsv",
            Self::H264Vaapi => "h264_vaapi",
            Self::HevcVaapi => "hevc_vaapi",
            Self::Av1Vaapi => "av1_vaapi",
            Self::Vp9Vaapi => "vp9_vaapi",
            Self::H264Videotoolbox => "h264_videotoolbox",
            Self::HevcVideotoolbox => "hevc_videotoolbox",
            Self::H264Amf => "h264_amf",
            Self::HevcAmf => "hevc_amf",
            Self::Av1Amf => "av1_amf",
            Self::H264Vulkan => "h264_vulkan",
            Self::HevcVulkan => "hevc_vulkan",
            Self::Av1Vulkan => "av1_vulkan",
            Self::Custom(codec) => codec,
        }
    }

    fn ffmpeg_name(&self) -> &str {
        match self {
            Self::H264 => "libx264",
            Self::H265 => "libx265",
            Self::Vp9 => "libvpx-vp9",
            Self::Av1 => "libaom-av1",
            Self::H264Nvenc => "h264_nvenc",
            Self::HevcNvenc => "hevc_nvenc",
            Self::Av1Nvenc => "av1_nvenc",
            _ => self.wire_name(),
        }
    }

    fn as_ffmpeg_args(&self) -> Vec<String> {
        vec!["-c:v".to_string(), self.ffmpeg_name().to_string()]
    }
}

impl Serialize for VideoCodec {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.wire_name())
    }
}

impl<'de> Deserialize<'de> for VideoCodec {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = VideoCodec;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a video codec string or legacy {\"custom\": \"...\"} map")
            }

            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<Self::Value, E> {
                Ok(VideoCodec::from_wire_str(value))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                // Backwards compatibility for externally-tagged `{"custom": "..."}` configs.
                let mut custom: Option<String> = None;
                while let Some((key, val)) = map.next_entry::<String, String>()? {
                    if key == "custom" {
                        custom = Some(val);
                    }
                }
                custom
                    .map(|val| VideoCodec::from_wire_str(&val))
                    .ok_or_else(|| serde::de::Error::missing_field("custom"))
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

/// Audio codec options.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    /// Copy audio stream without re-encoding.
    #[default]
    Copy,
    /// AAC codec.
    Aac,
    /// MP3 codec.
    Mp3,
    /// Opus codec.
    Opus,
    /// FLAC codec (lossless).
    Flac,
    /// No audio.
    None,
    /// Custom codec string.
    Custom(String),
}

impl AudioCodec {
    fn ffmpeg_name(&self) -> Option<&str> {
        match self {
            Self::Copy => Some("copy"),
            Self::Aac => Some("aac"),
            Self::Mp3 => Some("libmp3lame"),
            Self::Opus => Some("libopus"),
            Self::Flac => Some("flac"),
            Self::None => None,
            Self::Custom(codec) if codec.trim().eq_ignore_ascii_case("copy") => Some("copy"),
            Self::Custom(codec) => Some(codec),
        }
    }

    /// Whether audio is encoded, so filters can apply to it.
    fn encodes(&self) -> bool {
        !matches!(self.ffmpeg_name(), None | Some("copy"))
    }

    fn as_ffmpeg_args(&self) -> Vec<String> {
        match self.ffmpeg_name() {
            Some(name) => vec!["-c:a".to_string(), name.to_string()],
            None => vec!["-an".to_string()],
        }
    }
}

/// Video quality preset (for encoding speed vs quality tradeoff).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Preset {
    Ultrafast,
    Superfast,
    Veryfast,
    Faster,
    Fast,
    #[default]
    Medium,
    Slow,
    Slower,
    Veryslow,
    // NVENC-specific presets
    P1,
    P2,
    P3,
    P4,
    P5,
    P6,
    P7,
    /// NVENC low-latency.
    Ll,
    /// NVENC high quality.
    Hq,
    /// NVENC high performance.
    Hp,
    /// NVENC Blu-ray disc.
    Bd,
    /// NVENC low-latency high quality.
    Llhq,
    /// NVENC low-latency high performance.
    Llhp,
    /// NVENC lossless.
    Lossless,
    /// NVENC lossless high performance.
    Losslesshp,
    // AMD AMF quality presets
    Speed,
    Balanced,
    Quality,
    HighQuality,
    /// Custom preset value (e.g. SVT-AV1 numeric `"0"`–`"13"`).
    Custom(String),
}

impl Preset {
    fn from_wire_str(raw: &str) -> Self {
        let trimmed = raw.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "ultrafast" => Self::Ultrafast,
            "superfast" => Self::Superfast,
            "veryfast" => Self::Veryfast,
            "faster" => Self::Faster,
            "fast" => Self::Fast,
            "medium" => Self::Medium,
            "slow" => Self::Slow,
            "slower" => Self::Slower,
            "veryslow" => Self::Veryslow,
            "p1" => Self::P1,
            "p2" => Self::P2,
            "p3" => Self::P3,
            "p4" => Self::P4,
            "p5" => Self::P5,
            "p6" => Self::P6,
            "p7" => Self::P7,
            "ll" => Self::Ll,
            "hq" => Self::Hq,
            "hp" => Self::Hp,
            "bd" => Self::Bd,
            "llhq" => Self::Llhq,
            "llhp" => Self::Llhp,
            "lossless" => Self::Lossless,
            "losslesshp" => Self::Losslesshp,
            "speed" => Self::Speed,
            "balanced" => Self::Balanced,
            "quality" => Self::Quality,
            "high_quality" | "highquality" => Self::HighQuality,
            _ => Self::Custom(trimmed.to_string()),
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Ultrafast => "ultrafast",
            Self::Superfast => "superfast",
            Self::Veryfast => "veryfast",
            Self::Faster => "faster",
            Self::Fast => "fast",
            Self::Medium => "medium",
            Self::Slow => "slow",
            Self::Slower => "slower",
            Self::Veryslow => "veryslow",
            Self::P1 => "p1",
            Self::P2 => "p2",
            Self::P3 => "p3",
            Self::P4 => "p4",
            Self::P5 => "p5",
            Self::P6 => "p6",
            Self::P7 => "p7",
            Self::Ll => "ll",
            Self::Hq => "hq",
            Self::Hp => "hp",
            Self::Bd => "bd",
            Self::Llhq => "llhq",
            Self::Llhp => "llhp",
            Self::Lossless => "lossless",
            Self::Losslesshp => "losslesshp",
            Self::Speed => "speed",
            Self::Balanced => "balanced",
            Self::Quality => "quality",
            Self::HighQuality => "high_quality",
            Self::Custom(value) => value,
        }
    }
}

impl Serialize for Preset {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Preset {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_wire_str(&raw))
    }
}

/// Configuration for remux/transcode operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemuxConfig {
    /// Video codec to use.
    #[serde(default)]
    pub video_codec: VideoCodec,

    /// Audio codec to use.
    #[serde(default)]
    pub audio_codec: AudioCodec,

    /// Output container format (e.g., "mp4", "mkv", "webm").
    /// If not specified, inferred from output file extension.
    #[serde(default)]
    pub format: Option<String>,

    /// Video bitrate (e.g., "2M", "5000k").
    #[serde(default)]
    pub video_bitrate: Option<String>,

    /// Audio bitrate (e.g., "128k", "320k").
    #[serde(default)]
    pub audio_bitrate: Option<String>,

    /// Quality target for quality-based encoding (CRF for software, CQ for NVENC,
    /// global quality for QSV, QP for VA-API/AMF/Vulkan, 1–100 `-q:v` for VideoToolbox).
    #[serde(default)]
    pub crf: Option<u8>,

    /// Encoding preset (speed vs quality tradeoff).
    #[serde(default)]
    pub preset: Option<Preset>,

    /// Video resolution (e.g., "1920x1080", "1280x720").
    #[serde(default)]
    pub resolution: Option<String>,

    /// Frame rate (e.g., 30, 60).
    #[serde(default)]
    pub fps: Option<f32>,

    /// Start time in seconds (for trimming).
    #[serde(default)]
    pub start_time: Option<f64>,

    /// Duration in seconds (for trimming).
    #[serde(default)]
    pub duration: Option<f64>,

    /// End time in seconds (alternative to duration).
    #[serde(default)]
    pub end_time: Option<f64>,

    /// Video filters (e.g., "scale=1280:720,fps=30").
    #[serde(default)]
    pub video_filter: Option<String>,

    /// Audio filters (e.g., "volume=2.0").
    #[serde(default)]
    pub audio_filter: Option<String>,

    /// Hardware acceleration (e.g., "cuda", "qsv", "vaapi", "videotoolbox", "d3d11va", "vulkan").
    #[serde(default)]
    pub hwaccel: Option<String>,

    /// Hardware acceleration device (e.g., "/dev/dri/renderD128" for VA-API/QSV, "0" for CUDA/Vulkan).
    #[serde(default)]
    pub hwaccel_device: Option<String>,

    /// Additional FFmpeg input options.
    #[serde(default)]
    pub input_options: Vec<String>,

    /// Additional FFmpeg output options.
    #[serde(default)]
    pub output_options: Vec<String>,

    /// Whether to use fast start for MP4 (moves moov atom to beginning).
    #[serde(default = "default_faststart")]
    pub faststart: bool,

    /// Whether to overwrite output file if it exists.
    #[serde(default = "default_overwrite")]
    pub overwrite: bool,

    /// Map specific streams (e.g., ["0:v:0", "0:a:0"]).
    #[serde(default)]
    pub map_streams: Vec<String>,

    /// Metadata to add (key-value pairs).
    #[serde(default)]
    pub metadata: Vec<(String, String)>,

    /// Fill artist, title and date from the recording; explicit metadata wins.
    /// Date uses the session start (or original job timestamp) in UTC.
    #[serde(default)]
    pub include_recording_metadata: bool,

    /// Whether to remove input file after successful remux.
    #[serde(default)]
    pub remove_input_on_success: bool,
}

fn default_faststart() -> bool {
    true
}

fn default_overwrite() -> bool {
    true
}

impl Default for RemuxConfig {
    fn default() -> Self {
        Self {
            video_codec: VideoCodec::Copy,
            audio_codec: AudioCodec::Copy,
            format: None,
            video_bitrate: None,
            audio_bitrate: None,
            crf: None,
            preset: None,
            resolution: None,
            fps: None,
            start_time: None,
            duration: None,
            end_time: None,
            video_filter: None,
            audio_filter: None,
            hwaccel: None,
            hwaccel_device: None,
            input_options: Vec::new(),
            output_options: Vec::new(),
            faststart: true,
            overwrite: true,
            map_streams: Vec::new(),
            metadata: Vec::new(),
            include_recording_metadata: false,
            remove_input_on_success: false,
        }
    }
}

impl RemuxConfig {
    /// The check that `result` holds what this config keeps of `source`.
    fn content_check<'a>(
        &self,
        ffprobe_path: &'a str,
        source: &'a String,
        result: &'a Path,
    ) -> ContentCheck<'a> {
        let video_codec = self.video_codec.ffmpeg_name();
        let video = TrackHandling::of_codec(Some(video_codec));
        let audio = TrackHandling::of_codec(self.audio_codec.ffmpeg_name());
        let filters_video = video == TrackHandling::Encoded
            && non_empty_trimmed(self.video_filter.as_deref()).is_some();
        let filters_audio = audio == TrackHandling::Encoded
            && non_empty_trimmed(self.audio_filter.as_deref()).is_some();
        let start = self.start_time.unwrap_or(0.0);
        let length = self.duration.or(self.end_time);
        let cut = (self.start_time.is_some() || length.is_some())
            .then(|| start..length.map_or(f64::INFINITY, |length| start + length));
        ContentCheck::of_copy(ffprobe_path, std::slice::from_ref(source), result)
            .with_tracks(video, audio)
            .with_cut(cut)
            .with_chosen_tracks(!self.map_streams.is_empty())
            .with_custom_processing(
                filters_video || filters_audio || !self.input_options.is_empty(),
            )
            .with_output_options(&self.output_options)
    }

    fn resolve_recording_metadata(&mut self, input: &ProcessorInput) {
        if !self.include_recording_metadata {
            return;
        }
        let artist = input
            .streamer_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .or_else(|| (!input.streamer_id.is_empty()).then_some(input.streamer_id.as_str()));
        let date = TimeAnchor::SessionStart
            .reference_time(input)
            .strftime("%Y-%m-%d")
            .to_string();
        // These are tag values, not filename templates. Keep braces, percent
        // signs and Unicode unchanged, and never expand literal custom tags.
        for (key, value) in [
            ("artist", artist),
            (
                "title",
                input
                    .session_title
                    .as_deref()
                    .filter(|title| !title.is_empty()),
            ),
            ("date", Some(date.as_str())),
        ] {
            if let Some(value) = value
                && !self
                    .metadata
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(key))
            {
                self.metadata.push((key.to_owned(), value.to_owned()));
            }
        }
    }
}

/// Processor for remuxing/transcoding video files.
pub struct RemuxProcessor {
    /// Path to ffmpeg binary.
    ffmpeg_path: String,
    /// Path to ffprobe binary, which checks results before their sources are
    /// removed.
    ffprobe_path: String,
}

impl RemuxProcessor {
    /// Create a new remux processor.
    pub fn new() -> Self {
        Self::with_ffmpeg_path(srec_core::utils::tools::resolve(
            None,
            "FFMPEG_PATH",
            "ffmpeg",
        ))
    }

    /// Create with a custom ffmpeg path.
    pub fn with_ffmpeg_path(path: impl Into<String>) -> Self {
        Self {
            ffmpeg_path: path.into(),
            ffprobe_path: srec_core::utils::tools::resolve(None, "FFPROBE_PATH", "ffprobe"),
        }
    }

    /// Map user-friendly format names to FFmpeg's internal format names.
    fn normalize_format(format: &str) -> &str {
        match format.to_ascii_lowercase().as_str() {
            "mkv" => "matroska",
            "ts" | "m2ts" | "mts" => "mpegts",
            "mp4" | "m4v" => "mp4",
            "ogg" | "ogv" => "ogg",
            "wmv" | "asf" => "asf",
            _ => format,
        }
    }

    /// Build FFmpeg command arguments from config.
    fn build_args(&self, input_path: &str, config: &RemuxConfig, output_path: &str) -> Vec<String> {
        let mut args = Vec::with_capacity(32);

        // Overwrite flag
        if config.overwrite {
            args.push("-y".to_string());
        }

        args.push("-hide_banner".to_string());
        args.push("-nostats".to_string());
        args.extend(["-loglevel".to_string(), "info".to_string()]);
        args.extend(["-progress".to_string(), "pipe:1".to_string()]);

        let ffmpeg_vcodec = config.video_codec.ffmpeg_name();
        let is_video_copy = matches!(config.video_codec, VideoCodec::Copy);
        let resolution = (!is_video_copy)
            .then(|| non_empty_trimmed(config.resolution.as_deref()))
            .flatten();
        let video_filter = non_empty_trimmed(config.video_filter.as_deref());
        let has_cpu_filters = config.fps.is_some() || video_filter.is_some();
        let hw_plan = plan_hw_pipeline(
            ffmpeg_vcodec,
            config.hwaccel.as_deref(),
            config.hwaccel_device.as_deref(),
            resolution.is_some(),
            has_cpu_filters,
            &config.input_options,
        );

        // Hardware acceleration and device initialization
        args.extend(hw_plan.input_args.iter().cloned());

        // Input options
        for opt in &config.input_options {
            args.push(opt.clone());
        }

        // Start time (before input for faster seeking)
        if let Some(start) = config.start_time {
            args.extend(["-ss".to_string(), format!("{:.3}", start)]);
        }

        // Input file
        args.extend(["-i".to_string(), input_path.to_string()]);

        // Duration or end time
        if let Some(duration) = config.duration {
            args.extend(["-t".to_string(), format!("{:.3}", duration)]);
        } else if let Some(end) = config.end_time {
            args.extend(["-to".to_string(), format!("{:.3}", end)]);
        }

        // Stream mapping
        for map in &config.map_streams {
            args.extend(["-map".to_string(), map.clone()]);
        }

        // Video codec
        args.extend(config.video_codec.as_ffmpeg_args());

        // Audio codec
        args.extend(config.audio_codec.as_ffmpeg_args());

        // Video and audio bitrates
        let video_bitrate = non_empty_trimmed(config.video_bitrate.as_deref());
        if let Some(bitrate) = video_bitrate {
            args.extend(["-b:v".to_string(), bitrate.to_string()]);
        }
        if let Some(bitrate) = non_empty_trimmed(config.audio_bitrate.as_deref()) {
            args.extend(["-b:a".to_string(), bitrate.to_string()]);
        }

        // Quality-based encoding (codec-family specific flags)
        if let Some(crf) = config.crf {
            append_quality_args(&mut args, ffmpeg_vcodec, crf, video_bitrate.is_some());
        }

        // Preset (codec-family specific flag and validation)
        if let Some(ref preset) = config.preset {
            append_preset_args(&mut args, ffmpeg_vcodec, preset.as_str());
        }

        // Video filters (never emitted for stream copy)
        if !is_video_copy {
            let mut cpu_filters = Vec::new();
            if let Some(fps) = config.fps {
                cpu_filters.push(format!("fps={fps}"));
            }
            if let Some(filter) = video_filter {
                cpu_filters.push(filter.to_string());
            }
            if let Some(vf) = hw_plan.compose_video_filter(cpu_filters, resolution) {
                args.extend(["-vf".to_string(), vf]);
            }
        }

        // Audio filters (ffmpeg refuses them for stream copy)
        if config.audio_codec.encodes()
            && let Some(filter) = non_empty_trimmed(config.audio_filter.as_deref())
        {
            args.extend(["-af".to_string(), filter.to_string()]);
        }

        // Metadata
        for (key, value) in &config.metadata {
            args.extend(["-metadata".to_string(), format!("{}={}", key, value)]);
        }

        // Output format
        if let Some(ref format) = config.format {
            let normalized = Self::normalize_format(format);
            args.extend(["-f".to_string(), normalized.to_string()]);
        }

        // Fast start for MP4-family containers only (moves moov atom to beginning).
        // Applying `-movflags +faststart` to non-MP4 outputs (e.g. MKV) can cause ffmpeg to fail
        // with "Error opening output files: Invalid argument".
        let output_ext = get_extension(output_path);
        let output_format = config.format.as_deref().or(output_ext.as_deref());
        let faststart_supported = matches!(
            output_format.map(|s| s.to_ascii_lowercase()).as_deref(),
            Some("mp4" | "mov" | "m4v")
        );
        if config.faststart && faststart_supported {
            args.extend(["-movflags".to_string(), "+faststart".to_string()]);
        }

        // Additional output options
        for opt in &config.output_options {
            args.push(opt.clone());
        }

        // Output file
        args.push(output_path.to_string());

        args
    }

    async fn determine_output_path_for_input(
        input_path: &str,
        config: &RemuxConfig,
        output_override: Option<&str>,
    ) -> Result<String> {
        let input_abs = comparison_key(input_path).await;

        if let Some(out) = output_override.filter(|s| !s.is_empty()) {
            let out_abs = comparison_key(out).await;
            if super::paths::spelling_equal(
                &input_abs,
                &out_abs,
                super::paths::CasePolicy::WindowsAndMacOs,
            ) {
                return Err(srec_core::CoreError::PipelineError(
                    "Remux output path must not be the same as the input path (use a different output or omit outputs for an auto-generated path)".to_string(),
                ));
            }
            return Ok(out.to_string());
        }

        // Generate dynamic output path: input_filename.{extension}
        let input_path_obj = std::path::Path::new(input_path);
        let file_stem = input_path_obj
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let parent = input_path_obj
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));

        // Determine extension based on config format or default to "mp4"
        let ext = config.format.as_deref().unwrap_or("mp4");

        let candidate = parent
            .join(format!("{}.{}", file_stem, ext))
            .to_string_lossy()
            .to_string();
        let candidate_abs = comparison_key(&candidate).await;

        // Avoid in-place remux (ffmpeg cannot safely write to the same path it's reading from).
        if super::paths::spelling_equal(
            &input_abs,
            &candidate_abs,
            super::paths::CasePolicy::WindowsAndMacOs,
        ) {
            return Ok(parent
                .join(format!("{file_stem}{SUFFIX_IN_PLACE}.{ext}"))
                .to_string_lossy()
                .to_string());
        }

        Ok(candidate)
    }

    /// Remux one input into a staged file owned by `batch`; the caller publishes
    /// the whole batch and deletes sources only after that.
    async fn process_one(
        &self,
        input_path: &str,
        output_override: Option<&str>,
        config: &RemuxConfig,
        ctx: &ProcessorContext,
        batch: &mut OutputBatch,
        kept_sources: &KeptSources,
    ) -> Result<ProcessorOutput> {
        let start = std::time::Instant::now();

        let input_path_string = make_absolute(input_path).await;
        let input_path = input_path_string.as_str();

        let input_path_obj = Path::new(input_path);
        let input_exists = tokio::fs::try_exists(input_path_obj)
            .await
            .map_err(|error| srec_core::CoreError::io_path("try_exists", input_path_obj, error))?;
        if !input_exists {
            return Err(srec_core::CoreError::PipelineError(format!(
                "Input file does not exist: {}",
                input_path
            )));
        }

        // Get extension once for reuse
        let ext = get_extension(input_path).unwrap_or_default();

        // Check if input is a supported media format
        // If not supported, pass through the input file instead of failing
        if !is_media(&ext) {
            let duration = start.elapsed().as_secs_f64();
            ctx.info(format!(
                "Input file is not a supported media format for remuxing, passing through: {}",
                input_path
            ));
            return Ok(ProcessorOutput::skipped_file(
                input_path,
                SkipReason::WrongKind,
                "unsupported_media_format",
                duration,
                Vec::new(),
            ));
        }

        // Determine output path: use provided output or generate one dynamically.
        // Ensures we never choose an output path equal to the input path.
        let output_string =
            Self::determine_output_path_for_input(input_path, config, output_override).await?;
        let output_path_string = make_absolute(&output_string).await;
        let output_path = output_path_string.as_str();

        let output_path_obj = Path::new(output_path);
        let output_exists = tokio::fs::try_exists(output_path_obj)
            .await
            .map_err(|error| srec_core::CoreError::io_path("try_exists", output_path_obj, error))?;
        if !config.overwrite && output_exists {
            return Err(srec_core::CoreError::PipelineError(format!(
                "Output file already exists and overwrite is disabled: {}",
                output_path
            )));
        }

        ctx.info(format!(
            "Processing {} -> {} (video: {:?}, audio: {:?})",
            input_path, output_path, config.video_codec, config.audio_codec
        ));

        // Staging validates the destination against every input of the batch, so
        // one item's output can never overwrite a sibling input that has not been
        // remuxed yet.
        let temp_path = batch.stage(output_path_obj, config.overwrite).await?;
        let mut args = self.build_args(input_path, config, output_path);
        let output_arg = args.last_mut().ok_or_else(|| {
            srec_core::CoreError::PipelineError("FFmpeg command has no output path".to_string())
        })?;
        *output_arg = temp_path.to_string_lossy().into_owned();
        debug!("FFmpeg args: {:?}", args);

        // Build ffmpeg command
        let mut cmd = Command::new(&self.ffmpeg_path);
        srec_core::utils::configure_ffmpeg_locale(&mut cmd);
        cmd.args(&args);

        // `-ss` is an input option, so output timestamps start at zero and the
        // output `-to` limits the length just like `-t`.
        let start = config.start_time.unwrap_or(0.0);
        let end = config
            .duration
            .or(config.end_time)
            .map_or(f64::INFINITY, |length| start + length);

        // Execute command and capture logs
        let command_output = crate::processors::utils::run_ffmpeg_with_progress(
            &mut cmd,
            &ctx.progress,
            Some(ctx.log_sink.clone()),
            Some(start..end),
        )
        .await?;

        if !command_output.status.success() {
            // Find the last error log
            let error_msg = command_output
                .last_error_message()
                .map(str::to_owned)
                .unwrap_or_else(|| "Unknown ffmpeg error".to_string());

            ctx.error(format!("ffmpeg failed: {}", error_msg));

            return Err(srec_core::CoreError::Other(format!(
                "ffmpeg failed with exit code {}: {}",
                command_output.status.code().unwrap_or(-1),
                error_msg
            )));
        }

        let output_size_bytes = Some(output_size(&temp_path).await?);

        ctx.info(format!(
            "Processing completed in {:.2}s: {}",
            command_output.duration, output_path
        ));

        if config.remove_input_on_success {
            let removable = config
                .content_check(&self.ffprobe_path, &input_path_string, &temp_path)
                .with_run_logs(&command_output.logs)
                .sources_may_be_removed(ctx)
                .await?;
            if !removable {
                kept_sources.lock().insert(input_path_string.clone());
            }
        }

        let input_size_bytes = tokio::fs::metadata(input_path).await.ok().map(|m| m.len());

        // Only return the newly produced output file (no additive passthrough)
        Ok(ProcessorOutput {
            outputs: vec![output_path.to_string()],
            duration_secs: command_output.duration,
            items_produced: vec![output_path.to_string()],
            input_size_bytes,
            output_size_bytes,
            succeeded_inputs: vec![input_path.to_string()],
            logs: command_output.logs,
            ..Default::default()
        })
    }
}

struct RemuxProcessorItem<'a> {
    processor: &'a RemuxProcessor,
    config: &'a RemuxConfig,
    ctx: &'a ProcessorContext,
    kept_sources: KeptSources,
}

#[async_trait]
impl super::media_driver::MediaItem for RemuxProcessorItem<'_> {
    fn runs_ffmpeg(&self, input: &str) -> bool {
        is_media(&get_extension(input).unwrap_or_default())
    }

    async fn process(
        &self,
        input: &str,
        output: Option<&str>,
        batch: &mut OutputBatch,
    ) -> Result<ProcessorOutput> {
        self.processor
            .process_one(
                input,
                output,
                self.config,
                self.ctx,
                batch,
                &self.kept_sources,
            )
            .await
    }
}

impl Default for RemuxProcessor {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Processor for RemuxProcessor {
    fn contract(&self) -> ProcessorContract {
        ProcessorContract {
            accepts: &[FileKind::Video, FileKind::Audio],
            needs: Needs::Single,
            produces: Produces::SameKind,
            passes_on_skipped: true,
            tools: &[Tool::Ffmpeg],
            checked: true,
        }
    }

    fn file_flow(&self, config: &serde_json::Value) -> FileFlow {
        let config: RemuxConfig = super::utils::step_config(config);
        FileFlow::of(&self.contract())
            .removing_sources("remove_input_on_success", config.remove_input_on_success)
    }

    fn written_file(&self, config: &serde_json::Value) -> Option<WrittenFile> {
        let config: RemuxConfig = super::utils::step_config(config);
        Some(WrittenFile {
            suffix_in_place: SUFFIX_IN_PLACE,
            ..WrittenFile::version(
                MadeFrom::Each,
                VideoRole::Converted,
                Some(config.format.as_deref().unwrap_or("mp4")),
            )
            .overwriting(config.overwrite)
        })
    }

    fn config_problem(&self, config: &serde_json::Value) -> Option<ConfigProblem> {
        super::utils::step_config_error::<RemuxConfig>(config).map(ConfigProblem::Ignored)
    }

    fn tool_command(&self, tool: Tool, _config: Option<&str>) -> Option<String> {
        (tool == Tool::Ffmpeg).then(|| self.ffmpeg_path.clone())
    }

    fn processor_type(&self) -> ProcessorType {
        ProcessorType::Cpu
    }

    fn job_types(&self) -> Vec<&'static str> {
        vec!["remux", "transcode", "convert"]
    }

    fn name(&self) -> &'static str {
        "RemuxProcessor"
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        let mut config: RemuxConfig =
            parse_config_or_default(input.config.as_deref(), ctx, "remux", None);
        config.resolve_recording_metadata(input);

        if input.inputs.is_empty() {
            return Err(srec_core::CoreError::PipelineError(
                "No input file specified for remuxing".to_string(),
            ));
        }

        let plan = super::planning::OutputPlan::unary_or_mapped(&input.inputs, &input.outputs)
            .map_err(|_| srec_core::CoreError::PipelineError(format!("Remux batch job requires outputs to be empty or have the same length as inputs (inputs={}, outputs={})", input.inputs.len(), input.outputs.len())))?;
        let is_batch = plan.is_batch();
        let item = RemuxProcessorItem {
            processor: self,
            config: &config,
            ctx,
            kept_sources: KeptSources::default(),
        };
        let mut output = super::media_driver::run_media(
            plan,
            OutputBatch::new(&input.inputs, ctx),
            &ctx.progress,
            &item,
        )
        .await?;
        if !is_batch && output.succeeded_inputs.is_empty() {
            // A single unsupported input keeps the shared skip result unchanged.
            return Ok(output);
        }
        // Sources are deleted only after every output of the job has been published.
        let mut removed_inputs = 0usize;
        if config.remove_input_on_success {
            // An input the remux wrote back over (see the identity check in process_one) is now the
            // output itself, so removing it would delete the result.
            let mut output_keys = Vec::with_capacity(output.outputs.len());
            for output_path in &output.outputs {
                output_keys.push(comparison_key(output_path).await);
            }

            // Only remove inputs that were actually remuxed. Skipped inputs should never be removed.
            let kept_sources = item.kept_sources.into_inner();
            let mut to_remove = Vec::with_capacity(output.succeeded_inputs.len());
            for input_path in &output.succeeded_inputs {
                if kept_sources.contains(input_path) {
                    continue;
                }
                let input_key = comparison_key(input_path).await;
                if output_keys.iter().any(|output_key| {
                    super::paths::spelling_equal(
                        &input_key,
                        output_key,
                        super::paths::CasePolicy::WindowsAndMacOs,
                    )
                }) {
                    let msg = format!(
                        "Not removing input {input_path}: it is the same file as a remux output"
                    );
                    warn!("{msg}");
                    output.logs.push(JobLogEntry::warn(msg));
                    continue;
                }

                to_remove.push(make_absolute(input_path).await);
            }

            let summary = super::utils::remove_sources(&to_remove, "input file", ctx).await;
            removed_inputs = summary.removed.len();
            for input_path in &to_remove {
                let message = if summary.absent.contains(input_path) {
                    format!("Input file was already absent: {input_path}")
                } else if summary.removed.contains(input_path) {
                    info!("Removed input file after successful remux: {}", input_path);
                    format!("Removed input file: {input_path}")
                } else {
                    continue;
                };
                output.logs.push(JobLogEntry::info(message));
            }
        }

        let metadata = if is_batch {
            serde_json::json!({
                "batch": true,
                "inputs": input.inputs.len(),
                "input_removed": removed_inputs > 0,
                "video_codec": format!("{:?}", config.video_codec),
                "audio_codec": format!("{:?}", config.audio_codec),
            })
        } else {
            serde_json::json!({
                "video_codec": format!("{:?}", config.video_codec),
                "audio_codec": format!("{:?}", config.audio_codec),
                "input_removed": removed_inputs > 0,
            })
        };

        output.metadata = Some(metadata.to_string());
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_tags_are_opt_in_literal_overridable_and_use_stable_dates() {
        use super::super::test_utils::utc_datetime;

        let input = ProcessorInput::default()
            .with_streamer_name("主播 / {title}")
            .with_session_title("A title with {artist}, %Y and 🦀")
            .with_session_start(utc_datetime(2024, 1, 1, 23, 30, 0))
            .with_created_at(utc_datetime(2024, 1, 3, 0, 0, 0));
        let args = |mut config: RemuxConfig, input: &ProcessorInput| {
            config.resolve_recording_metadata(input);
            RemuxProcessor::new()
                .build_args("in.mp4", &config, "out.mp4")
                .windows(2)
                .filter(|pair| pair[0] == "-metadata")
                .map(|pair| pair[1].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            args(
                RemuxConfig {
                    metadata: vec![("title".into(), "{title}".into())],
                    ..Default::default()
                },
                &input
            ),
            ["title={title}"]
        );
        assert_eq!(
            args(
                RemuxConfig {
                    include_recording_metadata: true,
                    ..Default::default()
                },
                &input
            ),
            [
                "artist=主播 / {title}",
                "title=A title with {artist}, %Y and 🦀",
                "date=2024-01-01"
            ]
        );
        assert_eq!(
            args(
                RemuxConfig {
                    include_recording_metadata: true,
                    metadata: vec![
                        ("TITLE".into(), "literal {title}".into()),
                        ("date".into(), String::new())
                    ],
                    ..Default::default()
                },
                &input
            ),
            ["TITLE=literal {title}", "date=", "artist=主播 / {title}"]
        );
        let fallback = ProcessorInput {
            streamer_id: "streamer-id".into(),
            created_at: input.created_at,
            ..Default::default()
        };
        assert_eq!(
            args(
                RemuxConfig {
                    include_recording_metadata: true,
                    ..Default::default()
                },
                &fallback
            ),
            ["artist=streamer-id", "date=2024-01-03"]
        );
        assert_eq!(
            args(
                RemuxConfig {
                    include_recording_metadata: true,
                    ..Default::default()
                },
                &ProcessorInput {
                    streamer_name: Some(String::new()),
                    session_title: Some(String::new()),
                    created_at: input.created_at,
                    ..Default::default()
                }
            ),
            ["date=2024-01-03"]
        );
    }

    #[tokio::test]
    #[ignore = "requires ffmpeg and ffprobe"]
    async fn recording_tags_reach_the_remuxed_file_without_an_extra_metadata_pass() {
        use super::super::test_utils::utc_datetime;
        use std::time::Duration;

        let dir = tempfile::TempDir::new().unwrap();
        let source = dir.path().join("source.mp4");
        let generated = tokio::time::timeout(
            Duration::from_secs(10),
            Command::new("ffmpeg")
                .kill_on_drop(true)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=1000:duration=0.1",
                    "-c:a",
                    "aac",
                    "-y",
                ])
                .arg(&source)
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            generated.status.success(),
            "{}",
            String::from_utf8_lossy(&generated.stderr)
        );
        for include in [false, true] {
            let output_path = dir
                .path()
                .join(if include { "tagged.mp4" } else { "literal.mp4" });
            let input = ProcessorInput {
                inputs: vec![source.to_string_lossy().into_owned()],
                outputs: vec![output_path.to_string_lossy().into_owned()],
                config: Some(
                    serde_json::json!({
                        "include_recording_metadata": include,
                        "metadata": if include { vec![] } else { vec![("title", "{title}")] }
                    })
                    .to_string(),
                ),
                streamer_name: Some("主播 / {title}".into()),
                session_title: Some("{artist} %Y 🦀".into()),
                session_start: Some(utc_datetime(2024, 1, 1, 23, 30, 0)),
                created_at: utc_datetime(2024, 1, 3, 0, 0, 0),
                ..Default::default()
            };
            let output = tokio::time::timeout(
                Duration::from_secs(10),
                RemuxProcessor::with_ffmpeg_path("ffmpeg").process(
                    &input,
                    &ProcessorContext::noop("recording-tags").with_retry(true),
                ),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(output.outputs, input.outputs);
            let probe = tokio::time::timeout(
                Duration::from_secs(10),
                Command::new("ffprobe")
                    .kill_on_drop(true)
                    .args([
                        "-v",
                        "error",
                        "-show_entries",
                        "format_tags=artist,title,date",
                        "-of",
                        "json",
                    ])
                    .arg(&output_path)
                    .output(),
            )
            .await
            .unwrap()
            .unwrap();
            assert!(
                probe.status.success(),
                "{}",
                String::from_utf8_lossy(&probe.stderr)
            );
            let probe: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
            assert_eq!(
                probe["format"]["tags"],
                if include {
                    serde_json::json!({ "artist": "主播 / {title}", "title": "{artist} %Y 🦀", "date": "2024-01-01" })
                } else {
                    serde_json::json!({ "title": "{title}" })
                }
            );
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn test_build_args_faststart_only_applies_to_mp4_family_outputs() {
        let processor = RemuxProcessor::new();

        // MP4 should include faststart by default.
        let mp4_config = RemuxConfig {
            format: Some("mp4".to_string()),
            ..Default::default()
        };
        let mp4_args = processor.build_args("/input.flv", &mp4_config, "/output.mp4");
        assert!(mp4_args.contains(&"-movflags".to_string()));
        assert!(mp4_args.contains(&"+faststart".to_string()));

        // MKV must not include faststart (movflags is not applicable).
        let mkv_config = RemuxConfig {
            format: Some("mkv".to_string()),
            ..Default::default()
        };
        let mkv_args = processor.build_args("/input.flv", &mkv_config, "/output.mkv");
        assert!(!mkv_args.contains(&"-movflags".to_string()));
        assert!(!mkv_args.contains(&"+faststart".to_string()));
    }

    #[test]
    fn test_build_args_nvenc_uses_cq_and_scale_cuda() {
        let processor = RemuxProcessor::new();
        let config = RemuxConfig {
            video_codec: VideoCodec::H264Nvenc,
            audio_codec: AudioCodec::Aac,
            crf: Some(23),
            preset: Some(Preset::P4),
            resolution: Some("1280x720".to_string()),
            hwaccel: Some("cuda".to_string()),
            ..Default::default()
        };

        let args = processor.build_args("/input.flv", &config, "/output.mp4");

        assert!(args.contains(&"h264_nvenc".to_string()));
        assert!(args.contains(&"-cq".to_string()));
        assert!(!args.contains(&"-crf".to_string()));
        assert!(args.contains(&"-preset".to_string()));
        assert!(args.contains(&"p4".to_string()));

        let vf_idx = args.iter().position(|a| a == "-vf").unwrap();
        assert!(args[vf_idx + 1].starts_with("scale_cuda="));
    }

    #[test]
    fn test_build_args_software_uses_crf_and_scale() {
        let processor = RemuxProcessor::new();
        let config = RemuxConfig {
            video_codec: VideoCodec::H264,
            crf: Some(23),
            resolution: Some("1280x720".to_string()),
            ..Default::default()
        };

        let args = processor.build_args("/input.flv", &config, "/output.mp4");

        assert!(args.contains(&"-crf".to_string()));
        assert!(!args.contains(&"-cq".to_string()));

        let vf_idx = args.iter().position(|a| a == "-vf").unwrap();
        assert!(args[vf_idx + 1].starts_with("scale="));
    }

    #[test]
    fn audio_filters_apply_only_to_encoded_audio() {
        let audio_args = |audio_codec: AudioCodec| {
            let config = RemuxConfig {
                audio_codec,
                audio_filter: Some("loudnorm".to_string()),
                ..Default::default()
            };
            let args = RemuxProcessor::new().build_args("/input.flv", &config, "/output.mp4");
            let value = |flag: &str| {
                let flag = args.iter().position(|arg| arg == flag)?;
                args.get(flag + 1).cloned()
            };
            (value("-c:a"), value("-af"))
        };

        for copied in [
            AudioCodec::Copy,
            AudioCodec::Custom("copy".to_string()),
            AudioCodec::Custom(" COPY ".to_string()),
        ] {
            assert_eq!(audio_args(copied), (Some("copy".to_string()), None));
        }
        assert_eq!(audio_args(AudioCodec::None), (None, None));
        assert_eq!(
            audio_args(AudioCodec::Aac),
            (Some("aac".to_string()), Some("loudnorm".to_string()))
        );
    }

    #[test]
    fn test_build_args_hardware_encoder_families() {
        let processor = RemuxProcessor::new();
        let flag_value = |args: &[String], flag: &str| -> Option<String> {
            args.windows(2)
                .find(|pair| pair[0] == flag)
                .map(|pair| pair[1].clone())
        };

        // NVENC with CPU filter (fps) keeps frames on CPU so `fps` does not fail on CUDA surfaces.
        let nvenc_cpu_vf = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::H264Nvenc,
                crf: Some(23),
                preset: Some(Preset::P4),
                resolution: Some("1280x720".to_string()),
                fps: Some(30.0),
                hwaccel: Some("cuda".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(flag_value(&nvenc_cpu_vf, "-hwaccel_output_format"), None);
        assert_eq!(
            flag_value(&nvenc_cpu_vf, "-vf").as_deref(),
            Some("scale=1280:720,fps=30")
        );

        // Intel QSV: device, global_quality, QSV preset, and scale_qsv on pure GPU pipeline.
        let qsv = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::HevcQsv,
                crf: Some(22),
                preset: Some(Preset::Fast),
                resolution: Some("1920x1080".to_string()),
                hwaccel: Some("qsv".to_string()),
                hwaccel_device: Some("/dev/dri/renderD129".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(
            flag_value(&qsv, "-qsv_device").as_deref(),
            Some("/dev/dri/renderD129")
        );
        assert_eq!(
            flag_value(&qsv, "-hwaccel_output_format").as_deref(),
            Some("qsv")
        );
        assert_eq!(flag_value(&qsv, "-c:v").as_deref(), Some("hevc_qsv"));
        assert_eq!(flag_value(&qsv, "-global_quality").as_deref(), Some("22"));
        assert_eq!(flag_value(&qsv, "-preset").as_deref(), Some("fast"));
        assert_eq!(
            flag_value(&qsv, "-vf").as_deref(),
            Some("scale_qsv=1920:1080")
        );

        // Linux VA-API H.264 with CPU fps filter uploads after fps and scales on VA-API.
        let vaapi_h264 = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::H264Vaapi,
                crf: Some(23),
                preset: Some(Preset::Medium),
                resolution: Some("1280x720".to_string()),
                fps: Some(30.0),
                hwaccel: Some("vaapi".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(
            flag_value(&vaapi_h264, "-vaapi_device").as_deref(),
            Some("/dev/dri/renderD128")
        );
        assert_eq!(flag_value(&vaapi_h264, "-hwaccel_output_format"), None);
        assert_eq!(flag_value(&vaapi_h264, "-qp").as_deref(), Some("23"));
        assert!(!vaapi_h264.contains(&"-preset".to_string()));
        assert_eq!(
            flag_value(&vaapi_h264, "-vf").as_deref(),
            Some("fps=30,format=nv12|vaapi,hwupload,scale_vaapi=1280:720")
        );

        // Linux VA-API AV1 uses `-rc_mode CQP -global_quality` (av1_vaapi has no `-qp`).
        let vaapi_av1 = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::Av1Vaapi,
                crf: Some(30),
                hwaccel: Some("vaapi".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(flag_value(&vaapi_av1, "-rc_mode").as_deref(), Some("CQP"));
        assert_eq!(
            flag_value(&vaapi_av1, "-global_quality").as_deref(),
            Some("30")
        );
        assert!(!vaapi_av1.contains(&"-qp".to_string()));
        assert_eq!(
            flag_value(&vaapi_av1, "-hwaccel_output_format").as_deref(),
            Some("vaapi")
        );

        // macOS VideoToolbox: `-q:v` without `-preset`; `-b:v` suppresses `-q:v` for Intel Macs.
        let vt = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::HevcVideotoolbox,
                crf: Some(65),
                preset: Some(Preset::Slow),
                hwaccel: Some("videotoolbox".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(flag_value(&vt, "-q:v").as_deref(), Some("65"));
        assert!(!vt.contains(&"-preset".to_string()));

        let vt_bitrate = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::H264Videotoolbox,
                crf: Some(65),
                video_bitrate: Some("5000k".to_string()),
                hwaccel: Some("videotoolbox".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(flag_value(&vt_bitrate, "-b:v").as_deref(), Some("5000k"));
        assert!(!vt_bitrate.contains(&"-q:v".to_string()));

        // AMD AMF: CQP without bitrate, QVBR with bitrate, and `-quality` preset.
        // Non-AV1 AMF maps `high_quality` down to `quality`; `av1_amf` keeps
        // `high_quality` and scales CQP-range (>51) values into QVBR's 0–51 range.
        let amf = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::H264Amf,
                crf: Some(23),
                preset: Some(Preset::HighQuality),
                hwaccel: Some("d3d11va".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(flag_value(&amf, "-hwaccel").as_deref(), Some("d3d11va"));
        assert_eq!(flag_value(&amf, "-rc").as_deref(), Some("cqp"));
        assert_eq!(flag_value(&amf, "-qp_i").as_deref(), Some("23"));
        assert_eq!(flag_value(&amf, "-qp_p").as_deref(), Some("23"));
        assert_eq!(flag_value(&amf, "-quality").as_deref(), Some("quality"));
        assert!(!amf.contains(&"-preset".to_string()));

        let amf_qvbr = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::Av1Amf,
                crf: Some(100),
                preset: Some(Preset::HighQuality),
                video_bitrate: Some("4000k".to_string()),
                hwaccel: Some("d3d11va".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(flag_value(&amf_qvbr, "-rc").as_deref(), Some("qvbr"));
        assert_eq!(
            flag_value(&amf_qvbr, "-qvbr_quality_level").as_deref(),
            Some("20")
        );
        assert_eq!(
            flag_value(&amf_qvbr, "-quality").as_deref(),
            Some("high_quality")
        );

        // Vulkan Video: device init, filter device, CQP `-qp`, no `-preset`, and `scale_vulkan`.
        let vk = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::H264Vulkan,
                crf: Some(23),
                preset: Some(Preset::Fast),
                resolution: Some("1280x720".to_string()),
                hwaccel: Some("vulkan".to_string()),
                hwaccel_device: Some("0".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(
            flag_value(&vk, "-init_hw_device").as_deref(),
            Some("vulkan=vk:0")
        );
        assert_eq!(flag_value(&vk, "-filter_hw_device").as_deref(), Some("vk"));
        assert_eq!(flag_value(&vk, "-rc_mode").as_deref(), Some("cqp"));
        assert_eq!(flag_value(&vk, "-qp").as_deref(), Some("23"));
        assert!(!vk.contains(&"-preset".to_string()));
        assert_eq!(
            flag_value(&vk, "-vf").as_deref(),
            Some("format=nv12|vulkan,hwupload,scale_vulkan=1280:720")
        );

        // SVT-AV1 software: `-crf` and numeric `-preset`.
        let svt = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::SvtAv1,
                crf: Some(30),
                preset: Some(Preset::Custom("6".to_string())),
                hwaccel: Some("none".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert!(!svt.contains(&"-hwaccel".to_string()));
        assert_eq!(flag_value(&svt, "-c:v").as_deref(), Some("libsvtav1"));
        assert_eq!(flag_value(&svt, "-crf").as_deref(), Some("30"));
        assert_eq!(flag_value(&svt, "-preset").as_deref(), Some("6"));

        // FFmpeg 8.x NVENC constant quality uses `-rc vbr -cq <val> -b:v 0`, and
        // legacy presets removed in FFmpeg 8.x (`ll`, `hq`, ...) map to `p1..p7` + `-tune`.
        let nvenc_legacy_ll = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::H264Nvenc,
                crf: Some(23),
                preset: Some(Preset::Ll),
                hwaccel: Some("cuda".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(flag_value(&nvenc_legacy_ll, "-rc").as_deref(), Some("vbr"));
        assert_eq!(flag_value(&nvenc_legacy_ll, "-cq").as_deref(), Some("23"));
        assert_eq!(flag_value(&nvenc_legacy_ll, "-b:v").as_deref(), Some("0"));
        assert_eq!(
            flag_value(&nvenc_legacy_ll, "-preset").as_deref(),
            Some("p4")
        );
        assert_eq!(flag_value(&nvenc_legacy_ll, "-tune").as_deref(), Some("ll"));

        // VP9 constant quality requires `-b:v 0` alongside `-crf` to avoid a 200 kbps cap.
        let vp9_cq = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::Vp9,
                crf: Some(30),
                ..Default::default()
            },
            "/out.webm",
        );
        assert_eq!(flag_value(&vp9_cq, "-crf").as_deref(), Some("30"));
        assert_eq!(flag_value(&vp9_cq, "-b:v").as_deref(), Some("0"));

        // FFmpeg 8.x `-hwaccel amf` with GPU scaling uses `vpp_amf`.
        let amf_vpp = processor.build_args(
            "/in.flv",
            &RemuxConfig {
                video_codec: VideoCodec::HevcAmf,
                resolution: Some("1280x720".to_string()),
                hwaccel: Some("amf".to_string()),
                ..Default::default()
            },
            "/out.mp4",
        );
        assert_eq!(
            flag_value(&amf_vpp, "-hwaccel_output_format").as_deref(),
            Some("amf")
        );
        assert_eq!(
            flag_value(&amf_vpp, "-vf").as_deref(),
            Some("vpp_amf=1280:720")
        );
    }

    #[test]
    fn test_video_codec_deserializes_aliases_plain_custom_and_legacy_custom() {
        let plain: RemuxConfig =
            serde_json::from_str(r#"{"video_codec":"h264_v4l2m2m","preset":"6"}"#).unwrap();
        assert_eq!(
            plain.video_codec,
            VideoCodec::Custom("h264_v4l2m2m".to_string())
        );
        assert_eq!(plain.preset, Some(Preset::Custom("6".to_string())));

        let legacy: RemuxConfig =
            serde_json::from_str(r#"{"video_codec":{"custom":"h264_vaapi"}}"#).unwrap();
        assert_eq!(legacy.video_codec, VideoCodec::H264Vaapi);

        let alias: RemuxConfig =
            serde_json::from_str(r#"{"video_codec":"hevc_nvenc","preset":"high_quality"}"#)
                .unwrap();
        assert_eq!(alias.video_codec, VideoCodec::HevcNvenc);
        assert_eq!(alias.preset, Some(Preset::HighQuality));
    }

    #[tokio::test]
    async fn test_remux_batch_outputs_len_mismatch_errors() {
        let processor = RemuxProcessor::new();
        let ctx = ProcessorContext::noop("test");

        let input = ProcessorInput {
            inputs: vec!["a.txt".to_string(), "b.txt".to_string()],
            outputs: vec!["out.mp4".to_string()],
            config: None,
            streamer_id: "test".to_string(),
            session_id: "test".to_string(),
            ..Default::default()
        };

        let err = processor.process(&input, &ctx).await.unwrap_err();
        assert!(
            err.to_string()
                .contains("outputs to be empty or have the same length")
        );
    }
}
