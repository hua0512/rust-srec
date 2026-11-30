//! Shared FFmpeg video encoding and hardware acceleration argument builders.
//!
//! Used by [`super::remux::RemuxProcessor`] and
//! [`super::ass_burnin::AssBurnInProcessor`] so hardware device initialization,
//! quality control flags, encoder presets, and surface upload/scaling filters
//! stay consistent across every FFmpeg transcoding step.

pub mod probe;

/// Default Linux DRI render node used when a VA-API encoder runs without an
/// explicit `hwaccel_device`.
pub const DEFAULT_VAAPI_DEVICE: &str = "/dev/dri/renderD128";

/// Hardware acceleration / encoder family inferred from an FFmpeg video codec name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderFamily {
    /// Stream copy (`copy`) — no re-encoding.
    Copy,
    /// Standard software CRF encoders (`libx264`, `libx265`, `libvpx-vp9`, `libaom-av1`).
    SoftwareCrf,
    /// SVT-AV1 software encoder (`libsvtav1`), which uses numeric presets `0`–`13`.
    SvtAv1,
    /// NVIDIA NVENC (`h264_nvenc`, `hevc_nvenc`, `av1_nvenc`).
    Nvenc,
    /// Intel Quick Sync Video (`h264_qsv`, `hevc_qsv`, `av1_qsv`, `vp9_qsv`).
    Qsv,
    /// Linux VA-API (`h264_vaapi`, `hevc_vaapi`, `av1_vaapi`, `vp9_vaapi`).
    Vaapi,
    /// Apple VideoToolbox (`h264_videotoolbox`, `hevc_videotoolbox`).
    VideoToolbox,
    /// AMD AMF (`h264_amf`, `hevc_amf`, `av1_amf`).
    Amf,
    /// Vulkan Video (`h264_vulkan`, `hevc_vulkan`, `av1_vulkan`).
    Vulkan,
    /// Any other custom FFmpeg video encoder (e.g. `h264_v4l2m2m`, `libopenh264`).
    Other,
}

impl EncoderFamily {
    /// Classify an FFmpeg video encoder name (e.g. `"libx264"`, `"h264_vaapi"`).
    pub fn from_ffmpeg_name(codec: &str) -> Self {
        let lower = codec.trim().to_ascii_lowercase();
        match lower.as_str() {
            "copy" => Self::Copy,
            "libsvtav1" => Self::SvtAv1,
            "libx264" | "libx264rgb" | "libx265" | "libvpx-vp9" | "libaom-av1" => Self::SoftwareCrf,
            s if s.ends_with("_nvenc") => Self::Nvenc,
            s if s.ends_with("_qsv") => Self::Qsv,
            s if s.ends_with("_vaapi") => Self::Vaapi,
            s if s.ends_with("_videotoolbox") => Self::VideoToolbox,
            s if s.ends_with("_amf") => Self::Amf,
            s if s.ends_with("_vulkan") => Self::Vulkan,
            _ => Self::Other,
        }
    }
}

/// Normalize an optional `hwaccel` setting, treating blank strings and `"none"`
/// as disabled (`None`).
pub fn normalize_hwaccel(hwaccel: Option<&str>) -> Option<&str> {
    hwaccel
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
}

/// Normalize an optional non-empty trimmed string.
pub fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn push_pair(args: &mut Vec<String>, flag: &str, value: impl Into<String>) {
    args.push(flag.to_string());
    args.push(value.into());
}

fn has_option(options: &[String], flag: &str) -> bool {
    options.iter().any(|opt| opt == flag)
}

fn push_if_absent(
    args: &mut Vec<String>,
    options: &[String],
    flag: &str,
    value: impl Into<String>,
) {
    if !has_option(options, flag) {
        push_pair(args, flag, value);
    }
}

fn push_decode_hwaccel(
    args: &mut Vec<String>,
    options: &[String],
    hwaccel: Option<&str>,
    output_format: Option<&str>,
    device: Option<&str>,
) {
    let Some(hw) = hwaccel else {
        return;
    };
    push_if_absent(args, options, "-hwaccel", hw);
    if let Some(dev) = device {
        push_if_absent(args, options, "-hwaccel_device", dev);
    }
    if let Some(fmt) = output_format {
        push_if_absent(args, options, "-hwaccel_output_format", fmt);
    }
}

fn codec_uses_x26x_presets(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "libx264" | "libx264rgb" | "libx265"
    )
}

fn codec_uses_vaapi_qp(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "h264_vaapi" | "hevc_vaapi"
    )
}

fn codec_needs_zero_bitrate_for_crf(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "libvpx-vp9" | "libaom-av1"
    )
}

/// Map legacy NVENC presets removed in FFmpeg 8.x (`hp`, `hq`, `bd`, `ll`,
/// `llhq`, `llhp`, `lossless`, `losslesshp`) to modern `-preset p1..p7` +
/// `-tune` pairs so older saved presets keep working on current FFmpeg builds.
fn resolve_nvenc_preset(lower: &str) -> Option<(&'static str, Option<&'static str>)> {
    match lower {
        "fast" => Some(("fast", None)),
        "medium" => Some(("medium", None)),
        "slow" => Some(("slow", None)),
        "p1" => Some(("p1", None)),
        "p2" => Some(("p2", None)),
        "p3" => Some(("p3", None)),
        "p4" => Some(("p4", None)),
        "p5" => Some(("p5", None)),
        "p6" => Some(("p6", None)),
        "p7" => Some(("p7", None)),
        "hp" => Some(("p1", None)),
        "hq" => Some(("p7", Some("hq"))),
        "bd" => Some(("p5", Some("hq"))),
        "ll" => Some(("p4", Some("ll"))),
        "llhq" => Some(("p6", Some("ll"))),
        "llhp" => Some(("p1", Some("ull"))),
        "lossless" => Some(("p4", Some("lossless"))),
        "losslesshp" => Some(("p1", Some("lossless"))),
        _ => None,
    }
}

fn codec_is_av1_amf(codec: &str) -> bool {
    codec.eq_ignore_ascii_case("av1_amf")
}

/// Resolve an AMF `-quality` preset for `codec`. Only `av1_amf` accepts
/// `high_quality`; `h264_amf` and `hevc_amf` reject it, so map it down to
/// `quality` there.
fn resolve_amf_quality<'a>(codec: &str, lower: &'a str) -> Option<&'a str> {
    match lower {
        "speed" | "balanced" | "quality" => Some(lower),
        "high_quality" => Some(if codec_is_av1_amf(codec) {
            "high_quality"
        } else {
            "quality"
        }),
        _ => None,
    }
}

fn is_valid_preset_for_family(family: EncoderFamily, codec: &str, lower: &str) -> bool {
    match family {
        EncoderFamily::SoftwareCrf => {
            codec_uses_x26x_presets(codec)
                && matches!(
                    lower,
                    "ultrafast"
                        | "superfast"
                        | "veryfast"
                        | "faster"
                        | "fast"
                        | "medium"
                        | "slow"
                        | "slower"
                        | "veryslow"
                        | "placebo"
                )
        }
        EncoderFamily::SvtAv1 => lower.parse::<u8>().is_ok_and(|n| n <= 13),
        EncoderFamily::Nvenc => resolve_nvenc_preset(lower).is_some(),
        EncoderFamily::Qsv => matches!(
            lower,
            "veryfast" | "faster" | "fast" | "medium" | "slow" | "slower" | "veryslow"
        ),
        EncoderFamily::Amf => resolve_amf_quality(codec, lower).is_some(),
        EncoderFamily::Copy
        | EncoderFamily::Vaapi
        | EncoderFamily::VideoToolbox
        | EncoderFamily::Vulkan
        | EncoderFamily::Other => false,
    }
}

/// Hardware input initialization and filter-chain planning for a single FFmpeg
/// invocation.
#[derive(Debug, Clone)]
pub struct HwPipelinePlan {
    /// Arguments placed before `-i` to configure hardware decoding / devices.
    pub input_args: Vec<String>,
    /// Hardware scale filter name when scaling can run directly on GPU surfaces
    /// (e.g. `"scale_cuda"`, `"scale_qsv"`, `"scale_vaapi"`, `"scale_vulkan"`).
    /// `None` means use CPU `scale`.
    gpu_scale_filter: Option<&'static str>,
    /// Filter snippet appended after any CPU filters to upload frames into a
    /// hardware pixel format required by the encoder (VA-API / Vulkan).
    post_cpu_upload_filter: Option<&'static str>,
}

impl HwPipelinePlan {
    /// Compose the `-vf` filtergraph string from CPU filters and optional scaling.
    ///
    /// For encoders that require hardware frames (VA-API / Vulkan), CPU filters
    /// run first, frames are uploaded once unless a user filter already includes
    /// `hwupload`, and GPU scaling runs after upload. For all other encoders,
    /// scaling precedes CPU filters (or runs on GPU when `gpu_scale_filter` is set).
    pub fn compose_video_filter(
        &self,
        cpu_filters: Vec<String>,
        resolution: Option<&str>,
    ) -> Option<String> {
        let scale_expr = non_empty_trimmed(resolution).map(|res| {
            let filter = self.gpu_scale_filter.unwrap_or("scale");
            format!("{filter}={}", res.replace('x', ":"))
        });

        let mut parts = Vec::with_capacity(cpu_filters.len() + 2);
        if let Some(upload) = self.post_cpu_upload_filter {
            let user_handles_upload = cpu_filters.iter().any(|f| f.contains("hwupload"));
            parts.extend(cpu_filters);
            if !user_handles_upload {
                parts.push(upload.to_string());
            }
            if let Some(scale) = scale_expr {
                parts.push(scale);
            }
        } else {
            if let Some(scale) = scale_expr {
                parts.push(scale);
            }
            parts.extend(cpu_filters);
        }

        (!parts.is_empty()).then(|| parts.join(","))
    }
}

/// Plan hardware acceleration input flags and filter graph integration.
///
/// `has_cpu_filters` must be `true` whenever CPU-only filters (`fps=`,
/// `subtitles=`, or custom `video_filter`) will run in the filter graph, so
/// decoded frames stay in system memory rather than being locked in hardware
/// surfaces that CPU filters cannot read.
pub fn plan_hw_pipeline(
    ffmpeg_codec: &str,
    hwaccel: Option<&str>,
    hwaccel_device: Option<&str>,
    has_resolution: bool,
    has_cpu_filters: bool,
    input_options: &[String],
) -> HwPipelinePlan {
    let family = EncoderFamily::from_ffmpeg_name(ffmpeg_codec);
    let hwaccel = normalize_hwaccel(hwaccel);
    let device = non_empty_trimmed(hwaccel_device);

    let mut input_args = Vec::new();
    let mut gpu_scale_filter = None;
    let mut post_cpu_upload_filter = None;
    let hw_is = |expected: &str| hwaccel.is_some_and(|h| h.eq_ignore_ascii_case(expected));

    match family {
        EncoderFamily::Copy => {
            // Stream copy does not decode or encode video, so skip hardware
            // acceleration initialization.
        }
        EncoderFamily::Vaapi => {
            // VA-API encoders only accept `vaapi` surfaces: always initialize
            // the device and upload frames with `format=nv12|vaapi,hwupload`
            // (a zero-copy no-op when frames are already VA-API surfaces).
            if !has_option(input_options, "-vaapi_device")
                && !has_option(input_options, "-init_hw_device")
            {
                push_pair(
                    &mut input_args,
                    "-vaapi_device",
                    device.unwrap_or(DEFAULT_VAAPI_DEVICE),
                );
            }
            push_decode_hwaccel(
                &mut input_args,
                input_options,
                hwaccel,
                (hw_is("vaapi") && !has_cpu_filters).then_some("vaapi"),
                None,
            );
            post_cpu_upload_filter = Some("format=nv12|vaapi,hwupload");
            if has_resolution {
                gpu_scale_filter = Some("scale_vaapi");
            }
        }
        EncoderFamily::Vulkan => {
            // Vulkan Video encoders only accept `vulkan` hardware frames.
            if !has_option(input_options, "-init_hw_device") {
                let init_spec = match device {
                    Some(dev) => format!("vulkan=vk:{dev}"),
                    None => "vulkan=vk".to_string(),
                };
                push_pair(&mut input_args, "-init_hw_device", init_spec);
                push_if_absent(&mut input_args, input_options, "-filter_hw_device", "vk");
            }
            push_decode_hwaccel(
                &mut input_args,
                input_options,
                hwaccel,
                (hw_is("vulkan") && !has_cpu_filters).then_some("vulkan"),
                None,
            );
            post_cpu_upload_filter = Some("format=nv12|vulkan,hwupload");
            if has_resolution {
                gpu_scale_filter = Some("scale_vulkan");
            }
        }
        EncoderFamily::Qsv => {
            if let Some(dev) = device
                && !has_option(input_options, "-qsv_device")
                && !has_option(input_options, "-init_hw_device")
            {
                push_pair(&mut input_args, "-qsv_device", dev);
            }
            // FFmpeg defaults `-hwaccel qsv` to `qsv` GPU surfaces (and warns
            // unless `-hwaccel_output_format` is explicit), which breaks CPU
            // filters such as `subtitles=` or `fps=`. Select `nv12` whenever
            // CPU filters run and `qsv` otherwise for zero-copy GPU decode/encode.
            let output_fmt = hw_is("qsv").then_some(if has_cpu_filters { "nv12" } else { "qsv" });
            push_decode_hwaccel(&mut input_args, input_options, hwaccel, output_fmt, None);
            if hw_is("qsv") && has_resolution && !has_cpu_filters {
                gpu_scale_filter = Some("scale_qsv");
            }
        }
        EncoderFamily::Nvenc => {
            let pure_gpu_scale = hw_is("cuda") && has_resolution && !has_cpu_filters;
            push_decode_hwaccel(
                &mut input_args,
                input_options,
                hwaccel,
                pure_gpu_scale.then_some("cuda"),
                device,
            );
            if pure_gpu_scale {
                gpu_scale_filter = Some("scale_cuda");
            }
        }
        EncoderFamily::Amf => {
            // FFmpeg 8+ supports `-hwaccel amf` with `vpp_amf` GPU scaling;
            // Windows `-hwaccel d3d11va` stays compatible across FFmpeg 6.1–8.x.
            let pure_amf_scale = hw_is("amf") && has_resolution && !has_cpu_filters;
            push_decode_hwaccel(
                &mut input_args,
                input_options,
                hwaccel,
                pure_amf_scale.then_some("amf"),
                device,
            );
            if pure_amf_scale {
                gpu_scale_filter = Some("vpp_amf");
            }
        }
        _ => {
            let output_fmt = hw_is("qsv").then_some("nv12");
            push_decode_hwaccel(&mut input_args, input_options, hwaccel, output_fmt, device);
        }
    }

    HwPipelinePlan {
        input_args,
        gpu_scale_filter,
        post_cpu_upload_filter,
    }
}

/// Append quality control arguments for `ffmpeg_codec` based on a numeric
/// quality value (`crf` field in config).
///
/// `has_video_bitrate` indicates whether `-b:v` is also configured, which
/// switches CQP-only hardware encoders (AMF / VA-API) to QVBR when both are set
/// and suppresses VideoToolbox's mutually exclusive `-q:v`.
pub fn append_quality_args(
    args: &mut Vec<String>,
    ffmpeg_codec: &str,
    quality: u8,
    has_video_bitrate: bool,
) {
    let family = EncoderFamily::from_ffmpeg_name(ffmpeg_codec);
    let q = quality.to_string();
    match family {
        EncoderFamily::Copy | EncoderFamily::Other => {}
        EncoderFamily::SoftwareCrf => {
            push_pair(args, "-crf", q);
            // `libvpx-vp9` and `libaom-av1` default to constrained bitrate
            // (200 kbps for VP9) unless `-b:v 0` is paired with `-crf`.
            if !has_video_bitrate && codec_needs_zero_bitrate_for_crf(ffmpeg_codec) {
                push_pair(args, "-b:v", "0");
            }
        }
        EncoderFamily::SvtAv1 => push_pair(args, "-crf", q),
        EncoderFamily::Nvenc => {
            // NVENC constant-quality VBR requires `-rc vbr -cq <val>` plus
            // `-b:v 0` when unconstrained (otherwise FFmpeg caps at 2 Mbps).
            push_pair(args, "-rc", "vbr");
            push_pair(args, "-cq", q);
            if !has_video_bitrate {
                push_pair(args, "-b:v", "0");
            }
        }
        EncoderFamily::Qsv => push_pair(args, "-global_quality", q),
        EncoderFamily::Vaapi => {
            if has_video_bitrate {
                push_pair(args, "-rc_mode", "QVBR");
                push_pair(args, "-global_quality", q);
            } else if codec_uses_vaapi_qp(ffmpeg_codec) {
                push_pair(args, "-qp", q);
            } else {
                // `av1_vaapi` and `vp9_vaapi` have no `-qp` option.
                push_pair(args, "-rc_mode", "CQP");
                push_pair(args, "-global_quality", q);
            }
        }
        EncoderFamily::VideoToolbox => {
            // `-q:v` uses a 1–100 scale (higher = better) and is mutually
            // exclusive with `-b:v` (Intel Macs require `-b:v` instead).
            if !has_video_bitrate {
                push_pair(args, "-q:v", quality.clamp(1, 100).to_string());
            }
        }
        EncoderFamily::Amf => {
            if has_video_bitrate {
                // `-qvbr_quality_level` is 0–51 across all AMF encoders (even
                // `av1_amf`, whose CQP `-qp_i/-qp_p` scale is 0–255). Scale
                // AV1 CQP-range values proportionally so defaults like 100
                // do not exceed 51.
                let qvbr = if codec_is_av1_amf(ffmpeg_codec) && quality > 51 {
                    ((u16::from(quality) * 51) / 255) as u8
                } else {
                    quality.min(51)
                };
                push_pair(args, "-rc", "qvbr");
                push_pair(args, "-qvbr_quality_level", qvbr.to_string());
            } else {
                let qp = if codec_is_av1_amf(ffmpeg_codec) {
                    quality
                } else {
                    quality.min(51)
                }
                .to_string();
                push_pair(args, "-rc", "cqp");
                push_pair(args, "-qp_i", qp.clone());
                push_pair(args, "-qp_p", qp);
            }
        }
        EncoderFamily::Vulkan => {
            if !has_video_bitrate {
                push_pair(args, "-rc_mode", "cqp");
                push_pair(args, "-qp", q);
            }
        }
    }
}

/// Append encoder speed/quality preset arguments for `ffmpeg_codec`, skipping
/// encoders that reject `-preset` (VA-API, VideoToolbox, Vulkan, VP9/libaom)
/// or presets that are invalid for the selected encoder family.
pub fn append_preset_args(args: &mut Vec<String>, ffmpeg_codec: &str, preset: &str) {
    let trimmed = preset.trim();
    if trimmed.is_empty() {
        return;
    }
    let family = EncoderFamily::from_ffmpeg_name(ffmpeg_codec);
    let lower = trimmed.to_ascii_lowercase();
    if family == EncoderFamily::Nvenc {
        if let Some((mapped_preset, tune)) = resolve_nvenc_preset(&lower) {
            push_pair(args, "-preset", mapped_preset);
            if let Some(tune_val) = tune {
                push_pair(args, "-tune", tune_val);
            }
        }
        return;
    }
    if family == EncoderFamily::Amf {
        // AMF uses `-quality` across all FFmpeg versions (4.x–8.x), whereas
        // `-preset` as an alias was only added in recent FFmpeg.
        if let Some(mapped_quality) = resolve_amf_quality(ffmpeg_codec, &lower) {
            push_pair(args, "-quality", mapped_quality);
        }
        return;
    }
    if !is_valid_preset_for_family(family, ffmpeg_codec, &lower) {
        return;
    }
    push_pair(args, "-preset", lower);
}
