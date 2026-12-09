//! Per-segment video resolution probing, canvas calculation, and MsgBox adaptation
//! for [`super::DanmakuFactoryProcessor`].

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use media_types::{Rotation, SampleAspectRatio, VideoGeometry};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use super::super::paths::{CasePolicy, lexical_absolute, spelling_equal};
use super::super::traits::ProcessorContext;
use super::super::utils::{get_extension, is_video};
use crate::tool_support::CaptureError;
use srec_core::CoreResult as Result;
use srec_core::domain::processor::{JobLogEntry, PipelineInputManifest};

const FFPROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Recording-priority extension order when probing a same-stem sibling video on disk.
const SIBLING_VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "flv", "ts", "mkv", "m4s", "webm", "mov", "m4v", "mts", "m2ts", "avi", "wmv", "3gp",
    "ogv",
];

/// Suffixes added by 1-to-1 per-segment video processors (`remux`, `metadata`, `ass_burnin`)
/// when writing a sibling output in the same container format.
const DERIVATIVE_VIDEO_SUFFIXES: &[&str] = &["_remux", "_meta", "_burnin"];

/// How the ASS canvas resolution (`PlayResX` × `PlayResY`) is chosen for each XML input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DanmakuResolutionMode {
    /// Probe the paired segment video and match its display aspect ratio while keeping
    /// the short edge aligned to the configured baseline (default `1080`, so `1280×720`
    /// maps to `1920×1080` and `720×1280` maps to `1080×1920`).
    #[default]
    MatchAspect,
    /// Probe the paired segment video and apply its exact display pixel dimensions
    /// (accounting for SAR and rotation metadata).
    MatchVideo,
    /// Always use the static `width` × `height` (default `1920×1080`) without probing video.
    Fixed,
}

impl DanmakuResolutionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MatchAspect => "match_aspect",
            Self::MatchVideo => "match_video",
            Self::Fixed => "fixed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct VideoDimensions {
    pub(super) width: u32,
    pub(super) height: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ResolutionFlagSpec {
    pub(super) sets_x: bool,
    pub(super) sets_y: bool,
}

impl ResolutionFlagSpec {
    pub(super) fn sets_any(self) -> bool {
        self.sets_x || self.sets_y
    }

    pub(super) fn sets_both(self) -> bool {
        self.sets_x && self.sets_y
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct MsgBoxFlagSpec {
    pub(super) sets_geometry: bool,
    pub(super) sets_font_size: bool,
}

#[derive(Debug)]
enum ProbeError {
    BinaryUnavailable(String),
    Cancelled,
    Failed(String),
}

#[derive(Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeVideoStream>,
}

#[derive(Deserialize)]
struct FfprobeVideoStream {
    width: Option<u32>,
    height: Option<u32>,
    sample_aspect_ratio: Option<String>,
    #[serde(default)]
    tags: HashMap<String, String>,
    #[serde(default)]
    side_data_list: Vec<FfprobeSideData>,
}

#[derive(Deserialize)]
struct FfprobeSideData {
    rotation: Option<serde_json::Value>,
}

struct IndexedVideo {
    path: String,
    abs_path: String,
    stem_key: Option<String>,
    base_stem_key: Option<String>,
    exists: Option<bool>,
}

impl IndexedVideo {
    fn new(path: String) -> Self {
        let abs_path = lexical_absolute(&path);
        let stem_key = stem_key(&path);
        let base_stem_key = stem_key
            .as_deref()
            .map(|s| strip_derivative_video_suffixes(s).to_owned());
        Self {
            path,
            abs_path,
            stem_key,
            base_stem_key,
            exists: None,
        }
    }

    async fn ensure_exists(&mut self) -> Result<bool> {
        if let Some(exists) = self.exists {
            return Ok(exists);
        }
        let exists = super::super::utils::try_exists(Path::new(&self.path)).await?;
        self.exists = Some(exists);
        Ok(exists)
    }
}

pub(super) fn stem_key(path: &str) -> Option<String> {
    Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
}

pub(super) fn strip_danmaku_suffix_case_insensitive(stem: &str) -> Option<&str> {
    const SUFFIX: &str = "_danmaku";
    if stem.len() <= SUFFIX.len() {
        return None;
    }
    let split_at = stem.len() - SUFFIX.len();
    if !stem.is_char_boundary(split_at) {
        return None;
    }
    stem[split_at..]
        .eq_ignore_ascii_case(SUFFIX)
        .then_some(&stem[..split_at])
}

pub(super) fn normalized_danmu_stem_key(path: &str) -> Option<String> {
    let stem = stem_key(path)?;
    Some(
        strip_danmaku_suffix_case_insensitive(&stem)
            .unwrap_or(&stem)
            .to_owned(),
    )
}

fn strip_derivative_video_suffixes(mut stem: &str) -> &str {
    loop {
        let mut changed = false;
        for suffix in DERIVATIVE_VIDEO_SUFFIXES {
            if let Some(stripped) = stem.strip_suffix(suffix)
                && !stripped.is_empty()
            {
                stem = stripped;
                changed = true;
                break;
            }
        }
        if !changed {
            return stem;
        }
    }
}

fn normalized_path_key(path: &str) -> String {
    let abs = lexical_absolute(path);
    if cfg!(windows) {
        abs.to_lowercase()
    } else {
        abs
    }
}

pub(super) fn inspect_resolution_flags(args: &[String]) -> ResolutionFlagSpec {
    let mut spec = ResolutionFlagSpec::default();
    for token in args {
        let flag = token.split('=').next().unwrap_or(token.as_str());
        match flag {
            "-r" | "--resolution" => {
                spec.sets_x = true;
                spec.sets_y = true;
            }
            "-x" | "--resx" => spec.sets_x = true,
            "-y" | "--resy" => spec.sets_y = true,
            _ => {}
        }
    }
    spec
}

pub(super) fn inspect_msgbox_flags(args: &[String]) -> MsgBoxFlagSpec {
    let mut spec = MsgBoxFlagSpec::default();
    for token in args {
        let flag = token.split('=').next().unwrap_or(token.as_str());
        match flag {
            "--msgboxsize" | "--msgbox-size" | "--msgboxpos" | "--msgbox-pos" => {
                spec.sets_geometry = true;
            }
            "--msgboxfontsize" | "--msgbox-fontsize" => {
                spec.sets_font_size = true;
            }
            _ => {}
        }
    }
    spec
}

fn parse_ratio(spec: &str) -> Option<SampleAspectRatio> {
    let (num, den) = spec.trim().split_once(':')?;
    let num = num.trim().parse::<u32>().ok()?;
    let den = den.trim().parse::<u32>().ok()?;
    SampleAspectRatio::new(num, den)
}

/// Probes video display geometry natively in pure Rust for FLV, ISOBMFF
/// (MP4/MOV/M4V/fMP4), and MPEG-TS/M2TS containers using magic-byte sniffing.
///
/// Returns `Ok(None)` when the file is another container (for example MKV,
/// WebM, or AVI) or carries no natively parseable video codec header so the
/// caller can fall back to `ffprobe`.
fn probe_video_geometry_native_sync(path: &Path) -> io::Result<Option<VideoGeometry>> {
    let mut file = File::open(path)?;
    let mut prefix = [0u8; 16];
    let mut read_len = 0usize;
    while read_len < prefix.len() {
        match file.read(&mut prefix[read_len..]) {
            Ok(0) => break,
            Ok(n) => read_len += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    if read_len < 4 {
        return Ok(None);
    }
    let lead = &prefix[..read_len];
    file.seek(SeekFrom::Start(0))?;

    if flv::probe::looks_like_flv_header(lead) {
        let mut reader = BufReader::new(file);
        return flv::probe::probe_video_geometry_from_reader(&mut reader);
    }
    if mp4::probe::looks_like_isobmff_header(lead) {
        return mp4::probe::probe_video_geometry_from_reader(&mut file);
    }
    ts::probe::probe_video_geometry_from_reader(&mut file)
}

async fn probe_video_dimensions_native(
    video_path: &str,
    cancel: &CancellationToken,
) -> std::result::Result<Option<VideoDimensions>, ProbeError> {
    if cancel.is_cancelled() {
        return Err(ProbeError::Cancelled);
    }
    let path = PathBuf::from(video_path);
    let result = tokio::task::spawn_blocking(move || probe_video_geometry_native_sync(&path))
        .await
        .map_err(|err| ProbeError::Failed(format!("native video probe task failed: {err}")))?;
    if cancel.is_cancelled() {
        return Err(ProbeError::Cancelled);
    }
    match result {
        Ok(Some(geometry)) => Ok(geometry.display_resolution().map(|res| VideoDimensions {
            width: res.width,
            height: res.height,
        })),
        Ok(None) => Ok(None),
        Err(err) => Err(ProbeError::Failed(format!(
            "failed to read video file for native probe: {err}"
        ))),
    }
}

pub(super) fn parse_ffprobe_video_dimensions(
    stdout: &str,
) -> std::result::Result<VideoDimensions, String> {
    let parsed: FfprobeOutput = serde_json::from_str(stdout)
        .map_err(|err| format!("failed to parse ffprobe JSON output: {err}"))?;
    let stream = parsed
        .streams
        .into_iter()
        .next()
        .ok_or_else(|| "ffprobe reported no video stream".to_string())?;
    let raw_w = stream
        .width
        .filter(|&w| w > 0)
        .ok_or_else(|| "ffprobe reported missing or zero video width".to_string())?;
    let raw_h = stream
        .height
        .filter(|&h| h > 0)
        .ok_or_else(|| "ffprobe reported missing or zero video height".to_string())?;

    let sar = stream.sample_aspect_ratio.as_deref().and_then(parse_ratio);

    let side_rotation = stream.side_data_list.iter().find_map(|entry| {
        let val = entry.rotation.as_ref()?;
        val.as_f64()
            .or_else(|| val.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
    });
    let tag_rotation = stream.tags.iter().find_map(|(key, val)| {
        key.eq_ignore_ascii_case("rotate")
            .then(|| val.trim().parse::<f64>().ok())
            .flatten()
    });
    let rotation = side_rotation
        .or(tag_rotation)
        .and_then(Rotation::from_degrees_approx)
        .unwrap_or(Rotation::Deg0);

    let display = VideoGeometry::new(raw_w, raw_h)
        .with_sar(sar)
        .with_rotation(rotation)
        .display_resolution()
        .ok_or_else(|| "ffprobe reported invalid display dimensions".to_string())?;

    Ok(VideoDimensions {
        width: display.width,
        height: display.height,
    })
}

async fn probe_video_dimensions_ffprobe(
    ffprobe_path: &str,
    video_path: &str,
    cancel: &CancellationToken,
) -> std::result::Result<VideoDimensions, ProbeError> {
    let mut cmd = process_utils::tokio_command(ffprobe_path);
    cmd.args([
        "-v",
        "error",
        "-threads",
        "1",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height,sample_aspect_ratio:stream_tags=rotate:stream_side_data=rotation",
        "-of",
        "json",
        "-i",
        video_path,
    ]);
    let output = crate::tool_support::run_contained_capture_typed(
        cmd,
        None,
        FFPROBE_TIMEOUT,
        "ffprobe",
        Some(cancel),
        |err| warn!(%err, "ffprobe cleanup could not be confirmed"),
    )
    .await
    .map_err(|err| match err {
        CaptureError::BinaryNotFound(msg) => ProbeError::BinaryUnavailable(msg),
        CaptureError::Cancelled => ProbeError::Cancelled,
        CaptureError::Failed(err) => ProbeError::Failed(err.to_string()),
    })?;
    if !output.status.success() {
        let stderr = output.stderr.trim();
        return Err(ProbeError::Failed(if stderr.is_empty() {
            format!("ffprobe exited with status {}", output.status)
        } else {
            format!("ffprobe exited with status {}: {stderr}", output.status)
        }));
    }
    parse_ffprobe_video_dimensions(&output.stdout).map_err(ProbeError::Failed)
}

pub(super) fn resolve_canvas_dimensions(
    mode: DanmakuResolutionMode,
    video: VideoDimensions,
    fallback_width: Option<u32>,
    fallback_height: Option<u32>,
) -> danmaku::Resolution {
    let max_dim = danmaku::MAX_CANVAS_DIM;
    let default_res = danmaku::Resolution::default();
    match mode {
        DanmakuResolutionMode::Fixed => danmaku::Resolution::new(
            fallback_width
                .unwrap_or(default_res.width)
                .clamp(1, max_dim),
            fallback_height
                .unwrap_or(default_res.height)
                .clamp(1, max_dim),
        ),
        DanmakuResolutionMode::MatchVideo => danmaku::Resolution::new(
            video.width.clamp(1, max_dim),
            video.height.clamp(1, max_dim),
        ),
        DanmakuResolutionMode::MatchAspect => {
            let baseline_short = match (fallback_width, fallback_height) {
                (Some(w), Some(h)) => w.min(h),
                (None, Some(h)) => h,
                (Some(w), None) => w.min(default_res.height),
                (None, None) => default_res.height,
            }
            .clamp(1, max_dim);
            if video.width >= video.height {
                let h = baseline_short;
                let scaled_w =
                    (f64::from(h) * f64::from(video.width) / f64::from(video.height)).round();
                if scaled_w > f64::from(max_dim) {
                    let clamped_h = (f64::from(max_dim) * f64::from(video.height)
                        / f64::from(video.width))
                    .round()
                    .clamp(1.0, f64::from(max_dim)) as u32;
                    danmaku::Resolution::new(max_dim, clamped_h)
                } else {
                    danmaku::Resolution::new(scaled_w.clamp(1.0, f64::from(max_dim)) as u32, h)
                }
            } else {
                let w = baseline_short;
                let scaled_h =
                    (f64::from(w) * f64::from(video.height) / f64::from(video.width)).round();
                if scaled_h > f64::from(max_dim) {
                    let clamped_w = (f64::from(max_dim) * f64::from(video.width)
                        / f64::from(video.height))
                    .round()
                    .clamp(1.0, f64::from(max_dim)) as u32;
                    danmaku::Resolution::new(clamped_w, max_dim)
                } else {
                    danmaku::Resolution::new(w, scaled_h.clamp(1.0, f64::from(max_dim)) as u32)
                }
            }
        }
    }
}

/// Adapt the default `MsgBox` geometry to `config.canvas.resolution` so cards stay
/// bottom-anchored and within horizontal slide-in bounds on portrait or non-1080p
/// canvases without touching explicit user `--msgboxsize`/`--msgboxpos` overrides.
pub(super) fn adapt_default_msgbox_for_canvas(
    config: &mut danmaku::Config,
    user_set_msgbox_font_size: bool,
) {
    let default_msgbox = danmaku::MsgBoxConfig::default();
    let canvas = config.canvas.resolution;
    if canvas == danmaku::Resolution::default() {
        config.msgbox.pos = default_msgbox.pos;
        config.msgbox.size = default_msgbox.size;
        return;
    }
    let bx = (f64::from(canvas.width) * (20.0 / 1080.0))
        .round()
        .clamp(0.0, 20.0) as i32;
    // Landscape preserves the 1920p ratio (~26% of width); portrait uses up to ~42%
    // so wrapped SuperChat lines stay readable while keeping `bx + width < width / 2`
    // for horizontal left-edge slide-in animation.
    let width_ratio = if canvas.width >= canvas.height {
        500.0 / 1920.0
    } else {
        0.42
    };
    let target_w = (f64::from(canvas.width) * width_ratio).round() as u32;
    let max_slide_w = (canvas.width / 2)
        .saturating_sub(bx as u32)
        .saturating_sub(1);
    let chosen_w = if max_slide_w > 0 {
        target_w.min(max_slide_w)
    } else {
        target_w
    };
    let chosen_h = canvas.height;
    if !user_set_msgbox_font_size {
        let min_dim = chosen_w.min(chosen_h);
        if config.msgbox.font_size >= min_dim && min_dim > 1 {
            config.msgbox.font_size = (min_dim - 1).max(1);
        }
    }
    let min_valid = config.msgbox.font_size.saturating_add(1);
    config.msgbox.pos = danmaku::Point::new(bx, 0);
    config.msgbox.size = danmaku::Resolution::new(
        chosen_w.max(min_valid).min(danmaku::MAX_CANVAS_DIM),
        chosen_h.max(min_valid).min(danmaku::MAX_CANVAS_DIM),
    );
}

/// Probe a single `(parent, stem)` family for sibling videos (exact stem, case-insensitive
/// `_danmaku`-stripped stem, and 1-to-1 derivative stems such as `_remux`/`_meta`/`_burnin`)
/// inside a single `spawn_blocking` call.
async fn find_sibling_video_on_disk(
    parent: PathBuf,
    stem: String,
    allow_danmaku_strip: bool,
) -> Result<Option<String>> {
    tokio::task::spawn_blocking(move || -> Result<Option<String>> {
        let mut base_stems = vec![stem.clone()];
        if allow_danmaku_strip && let Some(stripped) = strip_danmaku_suffix_case_insensitive(&stem)
        {
            base_stems.push(stripped.to_owned());
        }
        // Check exact stems first across every video extension, then derivative stems.
        for candidate_stem in &base_stems {
            for ext in SIBLING_VIDEO_EXTENSIONS {
                let candidate = parent.join(format!("{candidate_stem}.{ext}"));
                if candidate.try_exists().map_err(|err| {
                    srec_core::CoreError::io_path("inspect processor path", &candidate, err)
                })? {
                    return Ok(Some(candidate.to_string_lossy().into_owned()));
                }
            }
        }
        for candidate_stem in &base_stems {
            for suffix in DERIVATIVE_VIDEO_SUFFIXES {
                for ext in SIBLING_VIDEO_EXTENSIONS {
                    let candidate = parent.join(format!("{candidate_stem}{suffix}.{ext}"));
                    if candidate.try_exists().map_err(|err| {
                        srec_core::CoreError::io_path("inspect processor path", &candidate, err)
                    })? {
                        return Ok(Some(candidate.to_string_lossy().into_owned()));
                    }
                }
            }
        }
        Ok(None)
    })
    .await
    .map_err(|err| {
        srec_core::CoreError::PipelineError(format!("Sibling video probe task failed: {err}"))
    })?
}

/// Per-job state for resolving paired segment videos and caching video dimension probes.
///
/// Prefers built-in pure-Rust container probing (`flv`, `mp4`, `ts`) and falls
/// back to `ffprobe` only for unsupported containers (such as MKV/WebM/AVI) or
/// streams whose headers cannot be parsed natively.
pub(super) struct VideoResolutionResolver<'a> {
    ffprobe_binary: &'a str,
    mode: DanmakuResolutionMode,
    fallback_width: Option<u32>,
    fallback_height: Option<u32>,
    manifest: Option<&'a PipelineInputManifest>,
    prefer_manifest: bool,
    xml_count: usize,
    indexed_videos: Vec<IndexedVideo>,
    probe_cache: HashMap<String, Option<VideoDimensions>>,
    ffprobe_unavailable: bool,
}

impl<'a> VideoResolutionResolver<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        ffprobe_binary: &'a str,
        mode: DanmakuResolutionMode,
        fallback_width: Option<u32>,
        fallback_height: Option<u32>,
        inputs: &[String],
        manifest: Option<&'a PipelineInputManifest>,
        prefer_manifest: bool,
        xml_count: usize,
    ) -> Self {
        let indexed_videos = if mode == DanmakuResolutionMode::Fixed {
            Vec::new()
        } else {
            inputs
                .iter()
                .filter(|p| get_extension(p).is_some_and(|ext| is_video(&ext)))
                .cloned()
                .map(IndexedVideo::new)
                .collect()
        };
        Self {
            ffprobe_binary,
            mode,
            fallback_width,
            fallback_height,
            manifest,
            prefer_manifest,
            xml_count,
            indexed_videos,
            probe_cache: HashMap::new(),
            ffprobe_unavailable: false,
        }
    }

    pub(super) fn mode(&self) -> DanmakuResolutionMode {
        self.mode
    }

    /// Resolve and probe the canvas resolution for `xml_path`, returning `Ok(None)` when
    /// running in `Fixed` mode, when no paired video exists, or when probing falls back.
    pub(super) async fn resolve_for_xml(
        &mut self,
        xml_path: &str,
        ctx: &ProcessorContext,
        logs: &mut Vec<JobLogEntry>,
    ) -> Result<Option<danmaku::Resolution>> {
        if self.mode == DanmakuResolutionMode::Fixed {
            return Ok(None);
        }

        let Some(video_path) = self.resolve_video_for_xml(xml_path).await? else {
            debug!(
                xml = %xml_path,
                mode = self.mode.as_str(),
                "No paired video found for auto-resolution; using fallback canvas dimensions"
            );
            return Ok(None);
        };

        let cache_key = normalized_path_key(&video_path);
        let dims = if let Some(cached) = self.probe_cache.get(&cache_key) {
            *cached
        } else {
            let probe_result =
                match probe_video_dimensions_native(&video_path, &ctx.cancellation_token).await {
                    Ok(Some(dims)) => {
                        debug!(
                            video = %video_path,
                            width = dims.width,
                            height = dims.height,
                            "Probed video display dimensions natively"
                        );
                        Ok(dims)
                    }
                    Ok(None) => {
                        if self.ffprobe_unavailable {
                            self.probe_cache.insert(cache_key, None);
                            return Ok(None);
                        }
                        probe_video_dimensions_ffprobe(
                            self.ffprobe_binary,
                            &video_path,
                            &ctx.cancellation_token,
                        )
                        .await
                    }
                    Err(err) => Err(err),
                };

            match probe_result {
                Ok(dims) => {
                    self.probe_cache.insert(cache_key, Some(dims));
                    Some(dims)
                }
                Err(ProbeError::Cancelled) => {
                    return Err(srec_core::CoreError::PipelineError(
                        "DanmakuFactory cancelled while probing video resolution".to_string(),
                    ));
                }
                Err(ProbeError::BinaryUnavailable(err)) => {
                    self.ffprobe_unavailable = true;
                    let fallback_w = self.fallback_width.unwrap_or(1920);
                    let fallback_h = self.fallback_height.unwrap_or(1080);
                    let msg = format!(
                        "FFprobe binary `{}` is unavailable ({}); native probing still handles FLV/MP4/MOV/TS, while unsupported containers fall back to {}x{} (install ffprobe, set FFPROBE_PATH, or use resolution_mode=\"fixed\")",
                        self.ffprobe_binary, err, fallback_w, fallback_h
                    );
                    warn!("{}", msg);
                    let warn_entry = JobLogEntry::warn(msg);
                    ctx.log_sink.try_send(warn_entry.clone());
                    logs.push(warn_entry);
                    self.probe_cache.insert(cache_key, None);
                    return Ok(None);
                }
                Err(ProbeError::Failed(err)) => {
                    let fallback_w = self.fallback_width.unwrap_or(1920);
                    let fallback_h = self.fallback_height.unwrap_or(1080);
                    let msg = format!(
                        "Failed to probe video resolution from {} ({}); falling back to {}x{}",
                        video_path, err, fallback_w, fallback_h
                    );
                    warn!("{}", msg);
                    let warn_entry = JobLogEntry::warn(msg);
                    ctx.log_sink.try_send(warn_entry.clone());
                    logs.push(warn_entry);
                    self.probe_cache.insert(cache_key, None);
                    None
                }
            }
        };

        let Some(dims) = dims else {
            return Ok(None);
        };

        let canvas =
            resolve_canvas_dimensions(self.mode, dims, self.fallback_width, self.fallback_height);
        let msg = format!(
            "Resolved canvas resolution {}x{} for {} from {} (video {}x{}, mode={})",
            canvas.width,
            canvas.height,
            xml_path,
            video_path,
            dims.width,
            dims.height,
            self.mode.as_str()
        );
        info!("{}", msg);
        let info_entry = JobLogEntry::info(msg);
        ctx.log_sink.try_send(info_entry.clone());
        logs.push(info_entry);
        Ok(Some(canvas))
    }

    async fn probe_sibling_once(
        path: &str,
        allow_danmaku_strip: bool,
        visited: &mut HashSet<(PathBuf, String)>,
    ) -> Result<Option<String>> {
        let path_obj = Path::new(path);
        let Some(stem) = path_obj
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
        else {
            return Ok(None);
        };
        let parent = path_obj.parent().unwrap_or(Path::new(".")).to_path_buf();
        let dedup_stem = if allow_danmaku_strip {
            strip_danmaku_suffix_case_insensitive(&stem)
                .unwrap_or(&stem)
                .to_lowercase()
        } else {
            stem.to_lowercase()
        };
        if !visited.insert((parent.clone(), dedup_stem)) {
            return Ok(None);
        }
        find_sibling_video_on_disk(parent, stem, allow_danmaku_strip).await
    }

    async fn find_indexed_by_stem(&mut self, target_stems: &[&str]) -> Result<Option<String>> {
        // Exact stem match first, then derivative-stem match (`_remux`, `_meta`, `_burnin`).
        for idx in 0..self.indexed_videos.len() {
            if self.indexed_videos[idx]
                .stem_key
                .as_deref()
                .is_some_and(|stem| target_stems.contains(&stem))
                && self.indexed_videos[idx].ensure_exists().await?
            {
                return Ok(Some(self.indexed_videos[idx].path.clone()));
            }
        }
        for idx in 0..self.indexed_videos.len() {
            if self.indexed_videos[idx]
                .base_stem_key
                .as_deref()
                .is_some_and(|stem| target_stems.contains(&stem))
                && self.indexed_videos[idx].ensure_exists().await?
            {
                return Ok(Some(self.indexed_videos[idx].path.clone()));
            }
        }
        Ok(None)
    }

    async fn resolve_video_for_xml(&mut self, xml_path: &str) -> Result<Option<String>> {
        let mut checked_siblings = HashSet::<(PathBuf, String)>::new();

        if self.prefer_manifest
            && let Some(manifest) = self.manifest
        {
            let candidates = manifest.video_for_danmu(xml_path);

            // 1. Exact path match among job video inputs.
            for candidate in candidates {
                let candidate_abs = lexical_absolute(candidate);
                for idx in 0..self.indexed_videos.len() {
                    if spelling_equal(
                        &self.indexed_videos[idx].abs_path,
                        &candidate_abs,
                        CasePolicy::Windows,
                    ) && self.indexed_videos[idx].ensure_exists().await?
                    {
                        return Ok(Some(self.indexed_videos[idx].path.clone()));
                    }
                }
            }

            // 2. Exact or derivative stem match among job video inputs (e.g. remuxed `.mp4` or `_remux.mp4`).
            for candidate in candidates {
                if let Some(stem) = stem_key(candidate) {
                    let base = strip_derivative_video_suffixes(&stem);
                    let stems = if base != stem {
                        vec![stem.as_str(), base]
                    } else {
                        vec![stem.as_str()]
                    };
                    if let Some(found) = self.find_indexed_by_stem(&stems).await? {
                        return Ok(Some(found));
                    }
                }
            }

            // 3. Recorded manifest path on disk, then same-stem sibling on disk.
            for candidate in candidates {
                if super::super::utils::try_exists(Path::new(candidate)).await? {
                    return Ok(Some(candidate.clone()));
                }
            }
            for candidate in candidates {
                if let Some(sibling) =
                    Self::probe_sibling_once(candidate, false, &mut checked_siblings).await?
                {
                    return Ok(Some(sibling));
                }
            }
        }

        // 4. Match job video inputs by the XML's own stem (exact, `_danmaku`-stripped, or derivative).
        let exact_stem = stem_key(xml_path);
        let normalized_stem = normalized_danmu_stem_key(xml_path);
        let mut xml_stems = Vec::new();
        if let Some(ref s) = exact_stem {
            xml_stems.push(s.as_str());
        }
        if let Some(ref s) = normalized_stem
            && exact_stem.as_deref() != Some(s.as_str())
        {
            xml_stems.push(s.as_str());
        }
        if !xml_stems.is_empty()
            && let Some(found) = self.find_indexed_by_stem(&xml_stems).await?
        {
            return Ok(Some(found));
        }

        // 5. Unambiguous single-video / single-XML pairing (also covers 1-segment paired pipelines
        //    where an upstream step renamed the video file).
        let single_segment_safe = !self.prefer_manifest
            || self
                .manifest
                .is_none_or(|manifest| manifest.segments.len() <= 1);
        if single_segment_safe
            && self.xml_count == 1
            && self.indexed_videos.len() == 1
            && self.indexed_videos[0].ensure_exists().await?
        {
            return Ok(Some(self.indexed_videos[0].path.clone()));
        }

        // 6. Same-stem sibling video on disk (supports segment-stage XML-only pipelines).
        Self::probe_sibling_once(xml_path, true, &mut checked_siblings).await
    }
}
