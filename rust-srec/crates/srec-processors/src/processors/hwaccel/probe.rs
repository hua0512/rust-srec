//! Runtime probing of the host FFmpeg binary and usable hardware video encoders.
//!
//! Static inspection of `ffmpeg -encoders` is insufficient on modern builds
//! (such as `yt-dlp/FFmpeg-Builds` in Docker), which compile NVENC, QSV,
//! VA-API, AMF, and Vulkan Video via dynamic loading regardless of the host's
//! actual GPUs or codec generations. This module combines:
//!
//! 1. `ffmpeg -version` and `ffmpeg -encoders` to discover compiled encoders.
//! 2. Fast OS/device pre-filtering (e.g. `/dev/dri/renderD*`, `nvcuda.dll`,
//!    `amfrt64.dll`, macOS VideoToolbox) so absent hardware never spawns probes.
//! 3. Bounded parallel 1-frame null-muxer encode probes (`640x360`, `nv12`)
//!    so only hardware encoders that actually initialize and encode a frame on
//!    this host are marked available.

use std::collections::HashSet;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tracing::debug;

use super::DEFAULT_VAAPI_DEVICE;

/// Timeout for fast metadata commands (`ffmpeg -version`, `ffmpeg -encoders`).
const METADATA_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Per-encoder timeout for a 1-frame synthetic hardware encode probe.
const ENCODER_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// Maximum number of concurrent FFmpeg encode probes.
const MAX_CONCURRENT_PROBES: usize = 4;

/// Software video encoders exposed by the UI, in canonical display order.
const KNOWN_SOFTWARE_ENCODERS: &[&str] = &[
    "libx264",
    "libx265",
    "libsvtav1",
    "libvpx-vp9",
    "libaom-av1",
];

/// Hardware encoding backend grouping for pre-filtering and probe args.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HwBackend {
    Cuda,
    Qsv,
    Vaapi,
    VideoToolbox,
    Amf,
    Vulkan,
}

impl HwBackend {
    fn hwaccel_name(self) -> &'static str {
        match self {
            Self::Cuda => "cuda",
            Self::Qsv => "qsv",
            Self::Vaapi => "vaapi",
            Self::VideoToolbox => "videotoolbox",
            Self::Amf => "d3d11va",
            Self::Vulkan => "vulkan",
        }
    }
}

/// Hardware video encoders exposed by the UI, in canonical order.
const KNOWN_HARDWARE_ENCODERS: &[(HwBackend, &str)] = &[
    (HwBackend::Cuda, "h264_nvenc"),
    (HwBackend::Cuda, "hevc_nvenc"),
    (HwBackend::Cuda, "av1_nvenc"),
    (HwBackend::Qsv, "h264_qsv"),
    (HwBackend::Qsv, "hevc_qsv"),
    (HwBackend::Qsv, "av1_qsv"),
    (HwBackend::Qsv, "vp9_qsv"),
    (HwBackend::Vaapi, "h264_vaapi"),
    (HwBackend::Vaapi, "hevc_vaapi"),
    (HwBackend::Vaapi, "av1_vaapi"),
    (HwBackend::Vaapi, "vp9_vaapi"),
    (HwBackend::VideoToolbox, "h264_videotoolbox"),
    (HwBackend::VideoToolbox, "hevc_videotoolbox"),
    (HwBackend::Amf, "h264_amf"),
    (HwBackend::Amf, "hevc_amf"),
    (HwBackend::Amf, "av1_amf"),
    (HwBackend::Vulkan, "h264_vulkan"),
    (HwBackend::Vulkan, "hevc_vulkan"),
    (HwBackend::Vulkan, "av1_vulkan"),
];

/// Result of probing the host FFmpeg binary and hardware video encoders.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FfmpegCapabilities {
    /// Resolved FFmpeg executable path (`FFMPEG_PATH` or `"ffmpeg"`).
    pub ffmpeg_path: String,
    /// Whether the FFmpeg binary spawned and reported a version.
    pub available: bool,
    /// Version identifier parsed from the first line of `ffmpeg -version`.
    pub version: Option<String>,
    /// Supported software video encoders compiled into FFmpeg (canonical FFmpeg
    /// encoder names such as `libx264`, `libx265`, `libsvtav1`).
    pub software_encoders: Vec<String>,
    /// Hardware acceleration methods (`cuda`, `qsv`, `vaapi`, `videotoolbox`,
    /// `d3d11va`, `vulkan`) with at least one verified working encoder on this host.
    pub hardware_accelerators: Vec<String>,
    /// Verified working hardware video encoders on this host (canonical FFmpeg
    /// encoder names such as `h264_nvenc`, `hevc_qsv`, `h264_vaapi`, `av1_amf`).
    pub hardware_encoders: Vec<String>,
    /// Accessible Linux DRI render nodes discovered on this host (e.g.
    /// `["/dev/dri/renderD128"]`). Empty on non-Linux hosts.
    pub dri_devices: Vec<String>,
}

/// Probe the resolved host FFmpeg binary (`FFMPEG_PATH` or `"ffmpeg"`).
pub async fn probe_host_ffmpeg_capabilities() -> FfmpegCapabilities {
    let ffmpeg_path = srec_core::utils::tools::resolve(None, "FFMPEG_PATH", "ffmpeg");
    probe_ffmpeg_capabilities(&ffmpeg_path).await
}

/// Probe the FFmpeg binary at `ffmpeg_path` for compiled software encoders and
/// verified working hardware encoders on the current host.
pub async fn probe_ffmpeg_capabilities(ffmpeg_path: &str) -> FfmpegCapabilities {
    let Some(version_stdout) = run_capture_stdout(
        ffmpeg_path,
        &["-hide_banner", "-version"],
        METADATA_PROBE_TIMEOUT,
    )
    .await
    else {
        return FfmpegCapabilities {
            ffmpeg_path: ffmpeg_path.to_string(),
            available: false,
            version: None,
            software_encoders: Vec::new(),
            hardware_accelerators: Vec::new(),
            hardware_encoders: Vec::new(),
            dri_devices: Vec::new(),
        };
    };

    let version = parse_ffmpeg_version(&version_stdout);

    let compiled_encoders = match run_capture_stdout(
        ffmpeg_path,
        &["-hide_banner", "-encoders"],
        METADATA_PROBE_TIMEOUT,
    )
    .await
    {
        Some(stdout) => parse_video_codec_names(&stdout),
        None => HashSet::new(),
    };

    let software_encoders: Vec<String> = KNOWN_SOFTWARE_ENCODERS
        .iter()
        .filter(|&&enc| compiled_encoders.contains(enc))
        .map(|&enc| enc.to_string())
        .collect();

    let dri_devices = tokio::task::spawn_blocking(discover_accessible_dri_devices)
        .await
        .unwrap_or_default();

    let candidates: Vec<(usize, HwBackend, &'static str)> = KNOWN_HARDWARE_ENCODERS
        .iter()
        .enumerate()
        .filter(|(_, (backend, enc))| {
            compiled_encoders.contains(*enc) && backend_likely_present(*backend, &dri_devices)
        })
        .map(|(idx, &(backend, enc))| (idx, backend, enc))
        .collect();

    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_PROBES));
    let mut join_set = JoinSet::new();

    for (idx, backend, encoder) in candidates {
        let permit_sem = Arc::clone(&semaphore);
        let ffmpeg = ffmpeg_path.to_string();
        let dri = dri_devices.clone();
        join_set.spawn(async move {
            let Ok(_permit) = permit_sem.acquire_owned().await else {
                return (idx, backend, encoder, false);
            };
            let ok = probe_hardware_encoder(&ffmpeg, backend, encoder, &dri).await;
            (idx, backend, encoder, ok)
        });
    }

    let mut verified: Vec<(usize, HwBackend, &'static str)> = Vec::new();
    while let Some(result) = join_set.join_next().await {
        if let Ok((idx, backend, encoder, true)) = result {
            verified.push((idx, backend, encoder));
        }
    }
    verified.sort_by_key(|(idx, _, _)| *idx);

    let mut hardware_accelerators = Vec::new();
    let mut hardware_encoders = Vec::with_capacity(verified.len());
    for (_, backend, encoder) in verified {
        let hw = backend.hwaccel_name();
        if !hardware_accelerators.iter().any(|existing| existing == hw) {
            hardware_accelerators.push(hw.to_string());
        }
        hardware_encoders.push(encoder.to_string());
    }

    debug!(
        ffmpeg = ffmpeg_path,
        version = ?version,
        software_count = software_encoders.len(),
        hardware_accelerators = ?hardware_accelerators,
        hardware_encoders = ?hardware_encoders,
        dri_devices = ?dri_devices,
        "Probed FFmpeg encoding capabilities"
    );

    FfmpegCapabilities {
        ffmpeg_path: ffmpeg_path.to_string(),
        available: true,
        version,
        software_encoders,
        hardware_accelerators,
        hardware_encoders,
        dri_devices,
    }
}

/// What an FFmpeg binary contains for converting HEVC to H.264.
pub(crate) struct HevcToH264Support {
    pub version: Option<String>,
    /// Whether FFmpeg's own HEVC decoder is compiled in. The vendor decoders
    /// (`hevc_qsv`, `hevc_cuvid`, ...) do not count: they depend on the GPU.
    pub hevc_decoder: bool,
    pub libx264: bool,
    /// Hardware encoders worth trying, in canonical order.
    pub hardware: Vec<H264HardwareCandidate>,
}

/// A hardware H.264 encoder that is compiled in and whose GPU stack seems to
/// be present. Only a trial encode shows whether it works.
pub(crate) struct H264HardwareCandidate {
    pub encoder: &'static str,
    /// Decode acceleration that runs on the same device.
    pub hwaccel: &'static str,
    /// Devices to try in order; `None` leaves the choice to FFmpeg.
    pub devices: Vec<Option<String>>,
}

/// List what the FFmpeg at `ffmpeg_path` contains for converting HEVC to
/// H.264, or `None` when it cannot be run.
pub(crate) async fn list_hevc_to_h264_support(ffmpeg_path: &str) -> Option<HevcToH264Support> {
    let version = run_capture_stdout(
        ffmpeg_path,
        &["-hide_banner", "-version"],
        METADATA_PROBE_TIMEOUT,
    )
    .await?;
    let (encoders, decoders) = tokio::join!(
        run_capture_stdout(
            ffmpeg_path,
            &["-hide_banner", "-encoders"],
            METADATA_PROBE_TIMEOUT,
        ),
        run_capture_stdout(
            ffmpeg_path,
            &["-hide_banner", "-decoders"],
            METADATA_PROBE_TIMEOUT,
        ),
    );
    let encoders = encoders.map_or_else(HashSet::new, |out| parse_video_codec_names(&out));
    let decoders = decoders.map_or_else(HashSet::new, |out| parse_video_codec_names(&out));
    let dri_devices = tokio::task::spawn_blocking(discover_accessible_dri_devices)
        .await
        .unwrap_or_default();

    let hardware = KNOWN_HARDWARE_ENCODERS
        .iter()
        .filter(|(backend, encoder)| {
            encoder.starts_with("h264_")
                && encoders.contains(*encoder)
                && backend_likely_present(*backend, &dri_devices)
        })
        .map(|&(backend, encoder)| H264HardwareCandidate {
            encoder,
            hwaccel: match backend {
                // `-hwaccel qsv` replaces FFmpeg's HEVC decoder with
                // `hevc_qsv`, which fails on streams the GPU cannot decode.
                // These go through the native decoder, which continues in
                // software.
                HwBackend::Qsv if cfg!(windows) => "d3d11va",
                HwBackend::Qsv => "vaapi",
                backend => backend.hwaccel_name(),
            },
            devices: match backend {
                HwBackend::Vaapi | HwBackend::Qsv if !dri_devices.is_empty() => {
                    dri_devices.iter().cloned().map(Some).collect()
                }
                _ => vec![None],
            },
        })
        .collect();

    Some(HevcToH264Support {
        version: parse_ffmpeg_version(&version),
        hevc_decoder: decoders.contains("hevc"),
        libx264: encoders.contains("libx264"),
        hardware,
    })
}

async fn run_capture_stdout(ffmpeg_path: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = process_utils::tokio_command(ffmpeg_path);
    srec_core::utils::configure_ffmpeg_locale(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let output = tokio::time::timeout(timeout, cmd.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

async fn probe_hardware_encoder(
    ffmpeg_path: &str,
    backend: HwBackend,
    encoder: &str,
    dri_devices: &[String],
) -> bool {
    // On Linux with multiple DRI render nodes (e.g. Intel iGPU + AMD dGPU),
    // try each accessible node until one succeeds for VA-API / QSV.
    if cfg!(target_os = "linux")
        && matches!(backend, HwBackend::Vaapi | HwBackend::Qsv)
        && !dri_devices.is_empty()
    {
        for device in dri_devices {
            let args = build_encoder_probe_args(backend, encoder, Some(device));
            if run_probe_command(ffmpeg_path, &args).await {
                return true;
            }
        }
        return false;
    }

    let args = build_encoder_probe_args(backend, encoder, None);
    run_probe_command(ffmpeg_path, &args).await
}

async fn run_probe_command(ffmpeg_path: &str, args: &[String]) -> bool {
    let mut cmd = process_utils::tokio_command(ffmpeg_path);
    srec_core::utils::configure_ffmpeg_locale(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    matches!(
        tokio::time::timeout(ENCODER_PROBE_TIMEOUT, cmd.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

fn push_args<'a>(args: &mut Vec<String>, items: impl IntoIterator<Item = &'a str>) {
    args.extend(items.into_iter().map(str::to_owned));
}

/// Build a minimal 1-frame null-muxer FFmpeg command to verify that `encoder`
/// initializes and encodes a frame on this host.
///
/// Uses `640x360` + `nv12` rather than a tiny frame such as `256x256` because
/// encoders like AMD `hevc_amf` / `av1_amf` reject smaller dimensions or
/// non-NV12 pixel formats during initialization.
fn build_encoder_probe_args(
    backend: HwBackend,
    encoder: &str,
    dri_device: Option<&str>,
) -> Vec<String> {
    let mut args = Vec::with_capacity(20);
    push_args(&mut args, ["-hide_banner", "-loglevel", "error"]);

    match backend {
        HwBackend::Vaapi => {
            let dev = dri_device.unwrap_or(DEFAULT_VAAPI_DEVICE);
            args.push("-init_hw_device".to_string());
            args.push(format!("vaapi=va:{dev}"));
            push_args(&mut args, ["-filter_hw_device", "va"]);
        }
        HwBackend::Qsv => {
            if let Some(dev) = dri_device {
                push_args(&mut args, ["-qsv_device", dev]);
            }
        }
        HwBackend::Vulkan => {
            push_args(
                &mut args,
                ["-init_hw_device", "vulkan=vk", "-filter_hw_device", "vk"],
            );
        }
        HwBackend::Cuda | HwBackend::VideoToolbox | HwBackend::Amf => {}
    }

    push_args(
        &mut args,
        [
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=640x360:d=0.04",
            "-frames:v",
            "1",
        ],
    );

    match backend {
        HwBackend::Vaapi | HwBackend::Vulkan => {
            push_args(&mut args, ["-vf", "format=nv12,hwupload"]);
        }
        HwBackend::Cuda | HwBackend::Qsv | HwBackend::VideoToolbox | HwBackend::Amf => {
            push_args(&mut args, ["-pix_fmt", "nv12"]);
        }
    }

    push_args(&mut args, ["-c:v", encoder, "-f", "null", "-"]);
    args
}

/// Fast platform/device pre-filter so absent GPU stacks do not spawn probe
/// processes unnecessarily.
fn backend_likely_present(backend: HwBackend, dri_devices: &[String]) -> bool {
    match backend {
        HwBackend::Cuda => {
            if cfg!(target_os = "macos") {
                false
            } else if cfg!(windows) {
                windows_system_dll_exists("nvcuda.dll")
                    || srec_core::utils::tools::is_runnable("nvidia-smi")
            } else {
                Path::new("/dev/nvidiactl").exists()
                    || srec_core::utils::tools::is_runnable("nvidia-smi")
            }
        }
        HwBackend::Qsv => {
            if cfg!(target_os = "linux") {
                !dri_devices.is_empty()
            } else {
                cfg!(windows)
            }
        }
        HwBackend::Vaapi => cfg!(target_os = "linux") && !dri_devices.is_empty(),
        HwBackend::VideoToolbox => cfg!(target_os = "macos"),
        HwBackend::Amf => {
            if cfg!(windows) {
                windows_system_dll_exists("amfrt64.dll")
            } else if cfg!(target_os = "linux") {
                !dri_devices.is_empty()
                    && [
                        "/usr/lib/libamfrt64.so.1",
                        "/usr/lib64/libamfrt64.so.1",
                        "/usr/lib/x86_64-linux-gnu/libamfrt64.so.1",
                    ]
                    .iter()
                    .any(|path| Path::new(path).exists())
            } else {
                false
            }
        }
        HwBackend::Vulkan => {
            if cfg!(target_os = "linux") {
                !dri_devices.is_empty() || Path::new("/dev/nvidiactl").exists()
            } else if cfg!(windows) {
                windows_system_dll_exists("vulkan-1.dll")
            } else {
                false
            }
        }
    }
}

/// Parse the version token from the first line of `ffmpeg -hide_banner -version`.
pub(crate) fn parse_ffmpeg_version(stdout: &str) -> Option<String> {
    let first_line = stdout.lines().next()?.trim();
    let rest = first_line
        .strip_prefix("ffmpeg version ")
        .or_else(|| first_line.strip_prefix("FFmpeg version "))?;
    let token = rest.split_whitespace().next()?.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// Parse compiled video codec names from `ffmpeg -hide_banner -encoders` or
/// `-decoders`, which share one table format.
pub(crate) fn parse_video_codec_names(stdout: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut past_header = false;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if !past_header {
            if trimmed.starts_with("------") {
                past_header = true;
            }
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(flags) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        if flags.len() >= 6 && flags.starts_with('V') {
            names.insert(name.to_ascii_lowercase());
        }
    }
    names
}

#[cfg(target_os = "linux")]
fn discover_accessible_dri_devices() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir("/dev/dri") else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            name.starts_with("renderD").then_some(name)
        })
        .collect();
    names.sort();

    names
        .into_iter()
        .map(|name| Path::new("/dev/dri").join(name))
        .filter(|path| {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .is_ok()
        })
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn discover_accessible_dri_devices() -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
fn windows_system_dll_exists(dll_name: &str) -> bool {
    let system_root =
        std::env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
    Path::new(&system_root)
        .join("System32")
        .join(dll_name)
        .is_file()
}

#[cfg(not(windows))]
fn windows_system_dll_exists(_dll_name: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ffmpeg_version_extracts_version_token() {
        let sample = "ffmpeg version N-122015-g6a14a93af5-20251207 Copyright (c) 2000-2025 the FFmpeg developers\nbuilt with gcc 15.2.0\n";
        assert_eq!(
            parse_ffmpeg_version(sample).as_deref(),
            Some("N-122015-g6a14a93af5-20251207")
        );
        assert_eq!(parse_ffmpeg_version("unrelated output"), None);
    }

    #[test]
    fn parse_video_codec_names_collects_only_video_entries_after_separator() {
        let sample = "\
Encoders:
 V..... = Video
 A..... = Audio
 ------
 V....D libx264              libx264 H.264 / AVC
 V....D h264_nvenc           NVIDIA NVENC H.264 encoder
 V.S..D h264_vaapi           H.264/AVC (VAAPI)
 A....D aac                  AAC (Advanced Audio Coding)
 S..... ass                  ASS (Advanced SubStation Alpha) subtitle
";
        let parsed = parse_video_codec_names(sample);
        assert!(parsed.contains("libx264"));
        assert!(parsed.contains("h264_nvenc"));
        assert!(parsed.contains("h264_vaapi"));
        assert!(!parsed.contains("aac"));
        assert!(!parsed.contains("ass"));
        assert!(!parsed.contains("="));
    }

    #[test]
    fn build_encoder_probe_args_uses_640x360_nv12_and_device_init_for_vaapi_vulkan() {
        let vaapi =
            build_encoder_probe_args(HwBackend::Vaapi, "h264_vaapi", Some("/dev/dri/renderD129"));
        assert!(
            vaapi
                .windows(2)
                .any(|w| w == ["-init_hw_device", "vaapi=va:/dev/dri/renderD129"])
        );
        assert!(
            vaapi
                .windows(2)
                .any(|w| w == ["-vf", "format=nv12,hwupload"])
        );
        assert!(vaapi.contains(&"color=c=black:s=640x360:d=0.04".to_string()));

        let qsv_linux =
            build_encoder_probe_args(HwBackend::Qsv, "h264_qsv", Some("/dev/dri/renderD128"));
        assert!(
            qsv_linux
                .windows(2)
                .any(|w| w == ["-qsv_device", "/dev/dri/renderD128"])
        );
        assert!(qsv_linux.windows(2).any(|w| w == ["-pix_fmt", "nv12"]));

        let vulkan = build_encoder_probe_args(HwBackend::Vulkan, "hevc_vulkan", None);
        assert!(
            vulkan
                .windows(2)
                .any(|w| w == ["-init_hw_device", "vulkan=vk"])
        );
        assert!(
            vulkan
                .windows(2)
                .any(|w| w == ["-vf", "format=nv12,hwupload"])
        );
    }
}
