//! Shared processor contracts.
//!
//! Collects the storage-free types and traits exchanged between pipeline
//! orchestration, processors, and external upload tools:
//!
//! - [`LogLevel`], [`JobLogEntry`] — structured execution log entries.
//! - [`ManifestScope`], [`ManifestSegment`], [`FailedSegment`],
//!   [`PipelineInputManifest`] — per-segment video/danmu pairing manifest.
//! - [`ProgressKind`], [`JobPhase`], [`JobProgressSnapshot`],
//!   [`JobProgressUpdate`], [`ProgressReporter`] — job progress reporting.
//! - [`temp_path_for`], [`is_temp_path_for`], [`remove_leftover`],
//!   [`StagedOutputSink`], [`StagedOutputTracker`] — staged temporary file
//!   tracking decoupled from SQLite persistence.
//! - [`LoginMaterial`], [`BaiduPcsAuthenticator`] — stored BaiduPCS-Go
//!   authentication contract.
//! - [`FileKind`], [`Stage`], [`Needs`], [`Produces`], [`Tool`],
//!   [`ProcessorContract`] — what each processor accepts and hands on, so a
//!   pipeline can be checked against the stage it runs at.
//! - [`SkipReason`], [`SkippedInput`], [`JobOutcome`] — what a job skipped
//!   and whether it had anything to do.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use jiff::Timestamp;
use parking_lot::Mutex;
use regex::RegexSet;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tracing::warn;

pub use crate::domain::filename::expand_placeholders_at;
use crate::domain::proxy::ProxyTarget;

// ============================================================================
// Execution logs
// ============================================================================

/// Log level for job execution logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

impl LogLevel {
    /// Uppercase name stored in the `job_execution_logs.level` column and returned by the API.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

/// A single log entry for job execution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobLogEntry {
    /// Timestamp of the log entry.
    pub timestamp: Timestamp,
    /// Log level.
    pub level: LogLevel,
    /// Log message.
    pub message: String,
    // Shared by clones in streamed and returned logs; equality of timestamps or text does
    // not identify an occurrence. Owned by the entries so retained snapshots stay bounded
    // without a queue-wide history, even after their database rows have been trimmed.
    #[serde(skip)]
    pub persisted_for: Arc<Mutex<HashSet<Arc<str>>>>,
}

impl JobLogEntry {
    /// Create a new log entry with the current timestamp.
    pub fn new(level: LogLevel, message: impl Into<String>) -> Self {
        Self {
            timestamp: Timestamp::now(),
            level,
            message: message.into(),
            persisted_for: Arc::default(),
        }
    }

    pub fn mark_persisted(&self, job_id: Arc<str>) {
        self.persisted_for.lock().insert(job_id);
    }

    /// Create an info log entry.
    pub fn info(message: impl Into<String>) -> Self {
        Self::new(LogLevel::Info, message)
    }

    /// Create a warning log entry.
    pub fn warn(message: impl Into<String>) -> Self {
        Self::new(LogLevel::Warn, message)
    }

    /// Create an error log entry.
    pub fn error(message: impl Into<String>) -> Self {
        Self::new(LogLevel::Error, message)
    }

    /// Create a debug log entry.
    pub fn debug(message: impl Into<String>) -> Self {
        Self::new(LogLevel::Debug, message)
    }
}

// ============================================================================
// Pipeline input manifest
// ============================================================================

/// Which dispatch produced the manifest.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ManifestScope {
    /// Session-complete pipeline: every segment of the session.
    Session,
    /// Paired-segment pipeline for one segment.
    Segment { index: u32 },
}

/// Inputs one segment contributed, in the order the coordinator collected them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManifestSegment {
    pub segment_index: u32,
    pub video: Vec<String>,
    pub danmu: Vec<String>,
    /// Files the segment's paired-segment pipeline made, such as a video with
    /// the danmu burned in. Only a session-complete manifest lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paired: Vec<String>,
}

/// A workflow that runs for one segment before the session-complete pipeline.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SegmentWorkflow {
    /// The segment pipeline's run on the recorded video.
    Video,
    /// The segment pipeline's run on the recorded danmu.
    Danmu,
    /// The paired-segment pipeline's run on both.
    Paired,
}

/// A segment of which at least one workflow failed or was cancelled.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FailedSegment {
    pub segment_index: u32,
    pub workflows: Vec<SegmentWorkflow>,
}

/// The videos a merge joins, chosen by [`PipelineInputManifest::merge_parts`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeParts {
    /// In recording order.
    pub joined: Vec<String>,
    /// Other videos of a part that is already in `joined`.
    pub replaced: Vec<String>,
}

/// Which video stands for a segment that has both kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartVideo {
    /// The one its paired-segment pipeline made.
    Paired,
    /// Its own, from the recording.
    Recorded,
}

/// Per-segment pairing of the video and danmu inputs handed to a paired-segment
/// or session-complete pipeline.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PipelineInputManifest {
    /// Schema version of the stored JSON; readers reject nothing today.
    pub version: u32,
    pub session_id: String,
    pub streamer_id: String,
    pub scope: ManifestScope,
    /// Ascending by `segment_index`.
    pub segments: Vec<ManifestSegment>,
    /// Segments whose own workflows did not all succeed, so their files may be
    /// the only good copies. Only a session-complete manifest lists them.
    /// Stored manifests may lack the field, which reads as no failure.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_segments: Vec<FailedSegment>,
}

impl PipelineInputManifest {
    pub const VERSION: u32 = 1;

    /// Segments are sorted by index so flattened views follow recording order
    /// regardless of the order the caller collected them.
    pub fn new(
        session_id: impl Into<String>,
        streamer_id: impl Into<String>,
        scope: ManifestScope,
        mut segments: Vec<ManifestSegment>,
    ) -> Self {
        segments.sort_by_key(|segment| segment.segment_index);
        Self {
            version: Self::VERSION,
            session_id: session_id.into(),
            streamer_id: streamer_id.into(),
            scope,
            segments,
            failed_segments: Vec::new(),
        }
    }

    /// Every file of a segment in `failed_segments`, with the workflows that
    /// did not succeed.
    pub fn failed_segment_files(&self) -> impl Iterator<Item = (&str, &[SegmentWorkflow])> {
        self.failed_segments.iter().flat_map(|failed| {
            self.segments
                .iter()
                .filter(|segment| segment.segment_index == failed.segment_index)
                .flat_map(|segment| {
                    [&segment.video, &segment.danmu, &segment.paired]
                        .into_iter()
                        .flatten()
                })
                .map(|path| (path.as_str(), failed.workflows.as_slice()))
        })
    }

    /// Every video path in segment order.
    pub fn video_inputs(&self) -> impl Iterator<Item = &str> {
        self.segments
            .iter()
            .flat_map(|segment| segment.video.iter().map(String::as_str))
    }

    /// Every danmu path in segment order.
    pub fn danmu_inputs(&self) -> impl Iterator<Item = &str> {
        self.segments
            .iter()
            .flat_map(|segment| segment.danmu.iter().map(String::as_str))
    }

    /// Every file the paired-segment pipelines made, in segment order.
    pub fn paired_inputs(&self) -> impl Iterator<Item = &str> {
        self.segments
            .iter()
            .flat_map(|segment| segment.paired.iter().map(String::as_str))
    }

    /// Split `videos` into the ones a merge joins, in recording order, and the
    /// ones it leaves out.
    ///
    /// A segment with both a video its paired-segment pipeline made and its own
    /// is joined once, as the one `prefer` names: joining both would repeat the
    /// part. The first one listed wins when the pipeline made several.
    ///
    /// Several versions of one listed video, such as a remuxed one and the same
    /// with the danmu burned in, are joined once as well: as the one with the
    /// most suffixes, or with the fewest when `prefer` names the recording.
    ///
    /// A video is found by exact path first, then by file name, so a version an
    /// earlier step made of a listed video still counts as that video. A file
    /// name that several segments use only counts next to the listed video.
    /// Videos no segment lists follow in the given order.
    pub fn merge_parts(&self, videos: Vec<String>, prefer: PartVideo) -> MergeParts {
        let places = self.video_places();
        let mut placed = Vec::with_capacity(videos.len());
        let mut unlisted = Vec::new();
        for video in videos {
            match places.find(&video) {
                Some((place, distance)) => placed.push((place, distance, video)),
                None => unlisted.push(video),
            }
        }
        // Stable, so copies of one file keep their given order.
        let paired_first = prefer == PartVideo::Paired;
        placed.sort_by_key(|(place, distance, _)| {
            (
                place.segment,
                place.paired != paired_first,
                place.position,
                if paired_first { -distance } else { *distance },
            )
        });

        let mut parts = MergeParts::default();
        let mut last: Option<VideoPlace> = None;
        for (place, _, video) in placed {
            // A recording can have several videos of its own, each at another
            // position, but a paired one already covers the whole segment.
            let covered = last.is_some_and(|last| {
                last.segment == place.segment
                    && (last.paired || place.paired || last.position == place.position)
            });
            if covered {
                parts.replaced.push(video);
            } else {
                last = Some(place);
                parts.joined.push(video);
            }
        }
        parts.joined.extend(unlisted);
        parts
    }

    /// Which segment each listed video belongs to.
    fn video_places(&self) -> VideoPlaces<'_> {
        /// `None` marks a key that several segments use.
        fn claim<K: Eq + std::hash::Hash>(
            places: &mut HashMap<K, Option<VideoPlace>>,
            key: K,
            place: VideoPlace,
        ) {
            places
                .entry(key)
                .and_modify(|held| *held = held.filter(|held| held.segment == place.segment))
                .or_insert(Some(place));
        }

        let mut places = VideoPlaces::default();
        for (segment, listed) in self.segments.iter().enumerate() {
            for (paired, paths) in [(true, &listed.paired), (false, &listed.video)] {
                for (position, path) in paths.iter().enumerate() {
                    if paired && FileKind::of_path(path) != FileKind::Video {
                        continue;
                    }
                    let place = VideoPlace {
                        segment,
                        paired,
                        position,
                    };
                    places.by_path.entry(path.as_str()).or_insert(place);
                    if let Some(stem) = file_stem(path) {
                        let folder = Path::new(path).parent();
                        claim(&mut places.by_sibling, (folder, stem.clone()), place);
                        claim(&mut places.by_stem, stem, place);
                    }
                }
            }
        }
        places
    }

    /// Danmu paths recorded for the segment that produced `video`.
    ///
    /// The segment is found by exact path first (case-insensitive on Windows),
    /// then by file stem so a relocated or remuxed copy of the video still
    /// resolves. Returns an empty slice when no segment lists the video.
    pub fn danmu_for_video(&self, video: &str) -> &[String] {
        if let Some(segment) = self.segments.iter().find(|segment| {
            segment
                .video
                .iter()
                .any(|candidate| paths_match(candidate, video))
        }) {
            return &segment.danmu;
        }
        let Some(stem) = file_stem(video) else {
            return &[];
        };
        self.segments
            .iter()
            .find(|segment| {
                segment
                    .video
                    .iter()
                    .any(|candidate| file_stem(candidate).is_some_and(|other| other == stem))
            })
            .map(|segment| segment.danmu.as_slice())
            .unwrap_or(&[])
    }

    /// Where a file with the extension `ext` lies that was made from the danmu
    /// of `video`, next to that danmu and named like it.
    pub fn made_from_danmu_of(&self, video: &str, ext: &str) -> Vec<String> {
        self.danmu_for_video(video)
            .iter()
            .map(|danmu| {
                Path::new(danmu)
                    .with_extension(ext)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    /// Video paths recorded for the segment that produced `danmu`.
    ///
    /// The segment is found by exact path first (case-insensitive on Windows),
    /// then by exact file stem, and finally by stem with a trailing `_danmaku`
    /// suffix stripped so relocated or renamed danmu files still resolve.
    /// Returns an empty slice when no segment lists the danmu file.
    pub fn video_for_danmu(&self, danmu: &str) -> &[String] {
        self.segment_of_danmu(danmu)
            .map(|segment| self.segments[segment].video.as_slice())
            .unwrap_or(&[])
    }

    /// Position of the segment that `danmu` belongs to, found by the rules of
    /// [`Self::video_for_danmu`].
    fn segment_of_danmu(&self, danmu: &str) -> Option<usize> {
        let listing = |matches: &dyn Fn(&str) -> bool| {
            self.segments
                .iter()
                .position(|segment| segment.danmu.iter().any(|listed| matches(listed)))
        };
        if let Some(segment) = listing(&|listed| paths_match(listed, danmu)) {
            return Some(segment);
        }
        let stem = file_stem(danmu)?;
        if let Some(segment) = listing(&|listed| file_stem(listed).as_ref() == Some(&stem)) {
            return Some(segment);
        }
        let stripped = stem.strip_suffix("_danmaku").filter(|s| !s.is_empty())?;
        listing(&|listed| {
            file_stem(listed).is_some_and(|other| {
                other == stripped || other.strip_suffix("_danmaku") == Some(stripped)
            })
        })
    }

    pub fn is_empty(&self) -> bool {
        self.segments.iter().all(|segment| {
            segment.video.is_empty() && segment.danmu.is_empty() && segment.paired.is_empty()
        })
    }
}

/// The danmu files that go with the videos a merge joins: the positions in
/// `videos`, usually just one, of the part that each of `danmu` was recorded
/// with, or `None` when that part is not among them.
///
/// `manifest` settles it for the files it lists. Any other goes with the video
/// that is named like it or after it, unless several are.
pub fn parts_of_danmu(
    manifest: Option<&PipelineInputManifest>,
    videos: &[String],
    danmu: &[String],
) -> Vec<Option<Range<usize>>> {
    let segments: Vec<Option<usize>> = match manifest {
        Some(manifest) => {
            let places = manifest.video_places();
            let segment = |video: &String| places.find(video).map(|(place, _)| place.segment);
            videos.iter().map(segment).collect()
        }
        None => vec![None; videos.len()],
    };
    danmu
        .iter()
        .map(|danmu| {
            if let Some(segment) = manifest.and_then(|manifest| manifest.segment_of_danmu(danmu)) {
                let of_part = |other: &Option<usize>| *other == Some(segment);
                let first = segments.iter().position(of_part)?;
                let last = segments.iter().rposition(of_part)?;
                return Some(first..last + 1);
            }
            let stem = file_stem(danmu)?;
            let stem = stem.strip_suffix("_danmaku").unwrap_or(&stem);
            let folder = Path::new(danmu).parent();
            let mut closest = None;
            let mut shared = false;
            for (part, video) in videos.iter().enumerate() {
                let Some(name) = file_stem(video) else {
                    continue;
                };
                let Some(suffixes) = original_stems(&name).position(|name| name == stem) else {
                    continue;
                };
                let rank = (suffixes, Path::new(video).parent() != folder);
                match closest {
                    Some((_, best)) if rank > best => {}
                    Some((_, best)) if rank == best => shared = true,
                    _ => {
                        closest = Some((part, rank));
                        shared = false;
                    }
                }
            }
            closest.filter(|_| !shared).map(|(part, _)| part..part + 1)
        })
        .collect()
}

/// Where a manifest lists a video.
#[derive(Clone, Copy)]
struct VideoPlace {
    /// Position of the segment.
    segment: usize,
    paired: bool,
    /// Position among the videos of the segment.
    position: usize,
}

/// The listed videos by path, by folder and name, and by name alone.
#[derive(Default)]
struct VideoPlaces<'a> {
    by_path: HashMap<&'a str, VideoPlace>,
    by_sibling: HashMap<(Option<&'a Path>, String), Option<VideoPlace>>,
    by_stem: HashMap<String, Option<VideoPlace>>,
}

impl VideoPlaces<'_> {
    /// The listed video that `video` is or was made from, and how many suffixes
    /// `video` has more than that one, counting from 1 when only its name leads
    /// there.
    fn find(&self, video: &str) -> Option<(VideoPlace, isize)> {
        if let Some(&place) = self.by_path.get(video) {
            return Some((place, 0));
        }
        let folder = Path::new(video).parent();
        let stem = file_stem(video)?;
        original_stems(&stem)
            .zip(1_isize..)
            .find_map(|(stem, distance)| {
                let place = self
                    .by_sibling
                    .get(&(folder, stem.to_owned()))
                    .copied()
                    .flatten()
                    .or_else(|| self.by_stem.get(stem).copied().flatten())?;
                Some((place, distance))
            })
    }
}

fn paths_match(left: &str, right: &str) -> bool {
    #[cfg(windows)]
    {
        left.eq_ignore_ascii_case(right)
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn file_stem(path: &str) -> Option<String> {
    Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
}

/// `stem` itself, then the stems it may have been derived from, longest first.
/// Processors that keep their input name the new file after it, with a suffix
/// such as `_meta` or `_remux`, and several of them can run in turn.
fn original_stems(stem: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(stem), |stem| {
        stem.rsplit_once('_').map(|(original, _)| original)
    })
}

// ============================================================================
// Progress reporting
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProgressKind {
    Ffmpeg,
    Rclone,
    Rship,
    BaiduPcs,
    AliyunPan,
    CloudDrive2,
    Compression,
    Copy,
    Danmaku,
}

/// A stage of a job that is not plain work towards its percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobPhase {
    Finalizing,
    Retrying,
    Preparing,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobProgressSnapshot {
    pub kind: ProgressKind,
    pub updated_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_done: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_bytes_per_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_time_ms: Option<u64>,
    /// Media length in milliseconds that the FFmpeg run writes; the total for `out_time_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// FFmpeg processing speed as a multiple of real time, such as 2.3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_x: Option<f64>,
    /// Files finished so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_done: Option<u64>,
    /// Files the job counts towards its progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_total: Option<u64>,
    /// Absent while the job does plain work towards `percent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<JobPhase>,
    /// Name of the file in progress, without its directories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_file: Option<String>,
    /// The processor's own attempt within one job run, from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    /// Attempts the processor makes at most within this job run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
    #[serde(default)]
    pub raw: serde_json::Value,
}

impl JobProgressSnapshot {
    pub fn new(kind: ProgressKind) -> Self {
        Self {
            kind,
            updated_at: Timestamp::now(),
            percent: None,
            bytes_done: None,
            bytes_total: None,
            speed_bytes_per_sec: None,
            eta_secs: None,
            out_time_ms: None,
            duration_ms: None,
            speed_x: None,
            files_done: None,
            files_total: None,
            phase: None,
            current_file: None,
            attempt: None,
            max_attempts: None,
            raw: serde_json::Value::Null,
        }
    }
}

#[derive(Debug, Clone)]
pub struct JobProgressUpdate {
    pub job_id: String,
    pub snapshot: JobProgressSnapshot,
}

/// Name of the file at `path`, without its directories.
pub fn progress_file_name(path: impl AsRef<Path>) -> Option<String> {
    path.as_ref()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

#[derive(Default)]
struct ReporterState {
    batch_item: Option<(u64, u64)>,
    current_file: Option<String>,
    attempt: Option<(u32, u32)>,
}

#[derive(Clone)]
pub struct ProgressReporter {
    job_id: String,
    tx: mpsc::Sender<JobProgressUpdate>,
    state: Arc<Mutex<ReporterState>>,
}

impl ProgressReporter {
    pub fn new(job_id: impl Into<String>, tx: mpsc::Sender<JobProgressUpdate>) -> Self {
        Self {
            job_id: job_id.into(),
            tx,
            state: Arc::default(),
        }
    }

    pub fn noop(job_id: impl Into<String>) -> Self {
        let (tx, _rx) = mpsc::channel::<JobProgressUpdate>(1);
        Self::new(job_id, tx)
    }

    /// Marks later reports as coming from item `index` (zero-based) of a
    /// `total`-item batch, the file at `path`.
    pub fn set_batch_item(&self, index: usize, total: usize, path: impl AsRef<Path>) {
        let mut state = self.state.lock();
        state.batch_item = Some((index as u64, total as u64));
        state.current_file = progress_file_name(path);
    }

    /// Marks later reports as coming from attempt `attempt` (1-based) of at
    /// most `max_attempts` that the processor makes within this job run.
    pub fn set_attempt(&self, attempt: u32, max_attempts: u32) {
        self.state.lock().attempt = Some((attempt, max_attempts));
    }

    pub fn report(&self, mut snapshot: JobProgressSnapshot) {
        snapshot.updated_at = Timestamp::now();
        {
            let state = self.state.lock();
            if let Some((done, total)) = state.batch_item {
                snapshot.files_done = Some(done);
                snapshot.files_total = Some(total);
                snapshot.percent = snapshot
                    .percent
                    .map(|percent| (done as f32 * 100.0 + percent) / total as f32);
                if done + 1 < total {
                    snapshot.eta_secs = None;
                }
            }
            if snapshot.current_file.is_none() {
                snapshot.current_file.clone_from(&state.current_file);
            }
            if let Some((attempt, max_attempts)) = state.attempt {
                snapshot.attempt = Some(attempt);
                snapshot.max_attempts = Some(max_attempts);
            }
        }
        let _ = self.tx.try_send(JobProgressUpdate {
            job_id: self.job_id.clone(),
            snapshot,
        });
    }
}

// ============================================================================
// Staged temporary files contract
// ============================================================================

const TEMP_MARKER: &str = ".tmp-";

/// The temporary sibling a processor writes before publishing `output`.
pub fn temp_path_for(output: &Path) -> PathBuf {
    let mut name = output
        .file_stem()
        .map(std::ffi::OsString::from)
        .unwrap_or_default();
    name.push(format!("{TEMP_MARKER}{}", uuid::Uuid::new_v4()));
    if let Some(extension) = output.extension() {
        name.push(".");
        name.push(extension);
    }
    output.with_file_name(name)
}

/// Whether `path` has exactly the shape [`temp_path_for`] gives `output`.
pub fn is_temp_path_for(path: &Path, output: &Path) -> bool {
    if path.parent() != output.parent() {
        return false;
    }
    let (Some(name), Some(stem)) = (
        path.file_name().and_then(|name| name.to_str()),
        output.file_stem().and_then(|stem| stem.to_str()),
    ) else {
        return false;
    };
    let suffix = match output.extension() {
        Some(extension) => match extension.to_str() {
            Some(extension) => format!(".{extension}"),
            None => return false,
        },
        None => String::new(),
    };
    name.strip_prefix(stem)
        .and_then(|rest| rest.strip_prefix(TEMP_MARKER))
        .and_then(|rest| rest.strip_suffix(suffix.as_str()))
        .is_some_and(|id| id.len() == 36 && uuid::Uuid::try_parse(id).is_ok())
}

/// Delete a leftover temporary file. A file that is already gone counts as
/// deleted; anything other than a regular file is refused.
pub fn remove_leftover(path: &Path) -> std::io::Result<bool> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        #[cfg(windows)]
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied
                && metadata.permissions().readonly() =>
        {
            let mut permissions = metadata.permissions();
            #[allow(
                clippy::permissions_set_readonly_false,
                reason = "Windows-only attribute reset on a file that is about to be deleted"
            )]
            permissions.set_readonly(false);
            std::fs::set_permissions(path, permissions)?;
            std::fs::remove_file(path).map(|()| true)
        }
        Err(error) => Err(error),
    }
}

/// Storage-free sink for recording staged temporary outputs before creation
/// and forgetting them when an attempt finishes.
#[async_trait]
pub trait StagedOutputSink: Send + Sync {
    /// Record `temp` before the caller creates it.
    async fn record(&self, temp: &Path, output: &Path);

    /// Forget this attempt's staged paths once the worker finalizes it.
    async fn finish(&self);
}

/// Cloneable handle carried in processor contexts; defaults to a no-op sink.
#[derive(Clone, Default)]
pub struct StagedOutputTracker {
    sink: Option<Arc<dyn StagedOutputSink>>,
}

impl StagedOutputTracker {
    pub fn new(sink: Arc<dyn StagedOutputSink>) -> Self {
        Self { sink: Some(sink) }
    }

    pub async fn record(&self, temp: &Path, output: &Path) {
        if let Some(sink) = &self.sink {
            sink.record(temp, output).await;
        }
    }

    pub async fn finish(&self) {
        if let Some(sink) = &self.sink {
            sink.finish().await;
        }
    }
}

// ============================================================================
// BaiduPCS-Go authenticator contract
// ============================================================================

/// Login material in one of the two forms `BaiduPCS-Go login` accepts:
/// a full cookie string, or BDUSS with an optional STOKEN.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoginMaterial {
    pub cookies: Option<String>,
    pub bduss: Option<String>,
    pub stoken: Option<String>,
}

impl LoginMaterial {
    fn field(value: Option<&String>) -> Option<&str> {
        value.map(|v| v.trim()).filter(|v| !v.is_empty())
    }

    /// True when at least one accepted login form is present.
    pub fn is_usable(&self) -> bool {
        Self::field(self.cookies.as_ref()).is_some() || Self::field(self.bduss.as_ref()).is_some()
    }

    /// Command input for the supported no-argument REPL. Never pass this to process argv.
    pub fn login_input(&self) -> crate::CoreResult<Vec<u8>> {
        fn quoted(value: &str) -> crate::CoreResult<String> {
            if value.contains(['\r', '\n', '\0']) {
                return Err(crate::CoreError::validation(
                    "BaiduPCS-Go credentials must not contain line breaks or NUL",
                ));
            }
            Ok(format!(
                "\"{}\"",
                value.replace('\\', "\\\\").replace('\"', "\\\"")
            ))
        }
        let command = if let Some(cookies) = Self::field(self.cookies.as_ref()) {
            format!("login -cookies={}\nquit\n", quoted(cookies)?)
        } else {
            let bduss = Self::field(self.bduss.as_ref()).ok_or_else(|| {
                crate::CoreError::validation("No usable BaiduPCS-Go login material")
            })?;
            let mut command = format!("login -bduss={}", quoted(bduss)?);
            if let Some(stoken) = Self::field(self.stoken.as_ref()) {
                command.push_str(&format!(" -stoken={}", quoted(stoken)?));
            }
            command.push_str("\nquit\n");
            command
        };
        Ok(command.into_bytes())
    }

    /// Values that output scrubbing must mask out of any relayed CLI output.
    pub fn secrets(&self) -> Vec<&str> {
        [&self.cookies, &self.bduss, &self.stoken]
            .into_iter()
            .filter_map(|value| Self::field(value.as_ref()))
            .collect()
    }

    /// Parse a stored credential payload JSON blob. A malformed payload reads
    /// as "no usable material" rather than an error, so a hand-edited row only
    /// disables auto re-login.
    pub fn from_payload(payload: &str) -> Option<Self> {
        match serde_json::from_str::<Self>(payload) {
            Ok(material) if material.is_usable() => Some(material),
            Ok(_) => None,
            Err(e) => {
                warn!(error = %e, "Stored BaiduPCS-Go credential payload is not readable");
                None
            }
        }
    }
}

/// Stored-credential operations shared by API routes (save on remembered
/// login, delete on logout, `has_stored_credentials`) and `BaiduPcsProcessor`
/// (automatic re-login when a session is logged out or an upload failed).
#[async_trait]
pub trait BaiduPcsAuthenticator: Send + Sync {
    /// Usable stored material exists for this config dir. Lookup errors
    /// degrade to `false` so a DB hiccup only skips auto re-login instead
    /// of failing the caller.
    async fn has_credentials(&self, config_dir: Option<&str>) -> bool;

    /// Persist login material for this config dir, replacing any earlier row.
    async fn save_credentials(
        &self,
        config_dir: Option<&str>,
        material: &LoginMaterial,
    ) -> crate::CoreResult<()>;

    /// Forget the stored material for this config dir (no-op when absent).
    async fn delete_credentials(&self, config_dir: Option<&str>) -> crate::CoreResult<()>;

    /// Replay the stored material through `BaiduPCS-Go login`. Returns
    /// `Ok(false)` when nothing usable is stored or the CLI rejected the
    /// material.
    async fn relogin(
        &self,
        binary_path: &str,
        config_dir: Option<&str>,
        proxy: &ProxyTarget,
    ) -> crate::CoreResult<bool>;
}

// ============================================================================
// Processor contracts
// ============================================================================

/// Video file extensions that processors treat as video.
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "flv", "avi", "wmv", "m4v", "ts", "mts", "m2ts", "3gp", "ogv",
    "m4s",
];

/// Audio file extensions, every one `audio_extract` can write among them.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "aac", "m4a", "ogg", "opus", "flac", "wav", "ac3", "eac3", "mka",
];

/// Image file extensions, which media processors pass through untouched.
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "bmp", "webp", "tiff", "tif", "ico", "avif",
];

/// Archive file extensions; `compression` writes `zip` and `tar.gz`.
pub const ARCHIVE_EXTENSIONS: &[&str] =
    &["zip", "tar", "gz", "tgz", "7z", "rar", "xz", "bz2", "zst"];

/// What a file is to the pipeline, decided by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Video,
    Audio,
    /// Recorded danmu (`.xml`).
    Chat,
    /// Subtitles made from danmu (`.ass`).
    Subtitle,
    Image,
    Archive,
    Other,
}

impl FileKind {
    /// Every kind, in declaration order.
    pub const ALL: [FileKind; 7] = [
        FileKind::Video,
        FileKind::Audio,
        FileKind::Chat,
        FileKind::Subtitle,
        FileKind::Image,
        FileKind::Archive,
        FileKind::Other,
    ];

    /// The kind of a file with the lowercase extension `ext`.
    pub fn of_extension(ext: &str) -> Self {
        if VIDEO_EXTENSIONS.contains(&ext) {
            FileKind::Video
        } else if AUDIO_EXTENSIONS.contains(&ext) {
            FileKind::Audio
        } else if ext == "xml" {
            FileKind::Chat
        } else if ext == "ass" {
            FileKind::Subtitle
        } else if IMAGE_EXTENSIONS.contains(&ext) {
            FileKind::Image
        } else if ARCHIVE_EXTENSIONS.contains(&ext) {
            FileKind::Archive
        } else {
            FileKind::Other
        }
    }

    /// The kind of the file at `path`, from its extension in any case.
    pub fn of_path(path: &str) -> Self {
        Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .map_or(FileKind::Other, |ext| {
                Self::of_extension(&ext.to_ascii_lowercase())
            })
    }

    /// The serialised name, for log and API text.
    pub fn as_str(self) -> &'static str {
        match self {
            FileKind::Video => "video",
            FileKind::Audio => "audio",
            FileKind::Chat => "chat",
            FileKind::Subtitle => "subtitle",
            FileKind::Image => "image",
            FileKind::Archive => "archive",
            FileKind::Other => "other",
        }
    }
}

/// The trigger a pipeline slot runs at: `pipeline` (each recorded file),
/// `paired_segment_pipeline` (a segment's video once its danmu is ready) and
/// `session_complete_pipeline` (the session's files once it ends).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Segment,
    Paired,
    Session,
}

impl Stage {
    pub const ALL: [Stage; 3] = [Stage::Segment, Stage::Paired, Stage::Session];

    /// The kinds the root steps of a pipeline at this stage can receive. A
    /// segment pipeline gets one file at a time, a video or a danmu file; a
    /// paired one gets a video with its danmu; a session one gets whatever
    /// the session recorded and produced.
    pub fn arrival_kinds(self) -> &'static [FileKind] {
        match self {
            Stage::Segment => &[FileKind::Video, FileKind::Chat],
            Stage::Paired => &[FileKind::Video, FileKind::Chat],
            Stage::Session => &FileKind::ALL,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Segment => "segment",
            Stage::Paired => "paired",
            Stage::Session => "session",
        }
    }
}

/// How many related files a processor needs in one job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Needs {
    /// Each input on its own.
    Single,
    /// A video together with its chat or subtitle, which a segment pipeline
    /// never delivers because it gets one file at a time.
    VideoWithChat,
    /// All parts of the stream together, which only the session-complete
    /// pipeline delivers.
    AllParts,
}

/// What a processor hands to the steps after it. [`FileFlow`] holds it with the
/// step's config options applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Produces {
    /// A new file of the kind it read, such as a remuxed video.
    SameKind,
    /// New files of these kinds only.
    Kinds(&'static [FileKind]),
    /// The files it received, possibly at a new location.
    Passthrough,
    /// Nothing; the files are gone or remote.
    Nothing,
    /// Cannot be known ahead, as for a user command.
    Unknown,
}

/// An external program a processor runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Ffmpeg,
    Rclone,
    Rship,
    #[serde(rename = "baidupcs")]
    BaiduPcs,
    #[serde(rename = "aliyunpan")]
    AliyunPan,
    DanmakuFactory,
}

impl Tool {
    pub fn as_str(self) -> &'static str {
        match self {
            Tool::Ffmpeg => "ffmpeg",
            Tool::Rclone => "rclone",
            Tool::Rship => "rship",
            Tool::BaiduPcs => "baidupcs",
            Tool::AliyunPan => "aliyunpan",
            Tool::DanmakuFactory => "danmaku_factory",
        }
    }
}

/// What a processor accepts and hands on, so a pipeline can be checked
/// against the stage it runs at before any recording reaches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessorContract {
    /// Kinds the processor works on; empty means any.
    pub accepts: &'static [FileKind],
    pub needs: Needs,
    pub produces: Produces,
    /// Whether received files it does not accept still go downstream.
    pub passes_on_skipped: bool,
    pub tools: &'static [Tool],
    /// False when the processor's behaviour cannot be declared (a user
    /// command); such steps and everything after them are never warned about.
    pub checked: bool,
}

impl ProcessorContract {
    /// Whether a step with this contract can do its work at `stage`.
    pub fn fits(&self, stage: Stage) -> bool {
        match self.needs {
            Needs::Single => true,
            Needs::VideoWithChat => stage != Stage::Segment,
            Needs::AllParts => stage == Stage::Session,
        }
    }

    /// The stages this contract fits, in [`Stage::ALL`] order.
    pub fn stages(&self) -> Vec<Stage> {
        Stage::ALL
            .into_iter()
            .filter(|stage| self.fits(*stage))
            .collect()
    }

    /// Where to move a step that does not fit `stage`.
    pub fn suggested_stage(&self, stage: Stage) -> Option<Stage> {
        if self.fits(stage) {
            return None;
        }
        match self.needs {
            Needs::Single => None,
            Needs::VideoWithChat => Some(Stage::Paired),
            Needs::AllParts => Some(Stage::Session),
        }
    }

    /// Whether this contract can use a file of `kind`.
    pub fn accepts_kind(&self, kind: FileKind) -> bool {
        self.accepts.is_empty() || self.accepts.contains(&kind)
    }

    /// The kinds a segment pipeline delivers that this contract passes over,
    /// such as danmu files for `remux`; empty when it takes anything or does
    /// not fit the segment stage at all.
    pub fn skips_at_segment(&self) -> Vec<FileKind> {
        self.skips_at_segment_with(self.accepts)
    }

    /// [`Self::skips_at_segment`] for a step that works on `accepts` only.
    pub fn skips_at_segment_with(&self, accepts: &[FileKind]) -> Vec<FileKind> {
        if accepts.is_empty() || !self.fits(Stage::Segment) {
            return Vec::new();
        }
        Stage::Segment
            .arrival_kinds()
            .iter()
            .copied()
            .filter(|kind| !accepts.contains(kind))
            .collect()
    }
}

/// When a step deletes or moves away the files it receives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    Never,
    /// Removing them is what the step does, as for `delete` or a move.
    Always,
    /// The named config option deletes the sources once the step succeeded.
    OnSuccess(&'static str),
}

/// What one step does with the files it receives, with its config applied.
///
/// Validation, the dry-run preview and the scheduler all decide from this, so
/// each processor describes itself in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFlow {
    pub produces: Produces,
    /// Whether every file it received also goes downstream.
    pub passes_inputs: bool,
    /// The kind of received file it keeps back even when it passes its inputs
    /// on.
    pub withholds: Option<FileKind>,
    /// Whether received files it does not accept go downstream.
    pub passes_on_skipped: bool,
    pub removes: Removal,
    /// The kinds of received files `removes` is about; empty means every kind
    /// the step works on.
    pub removed_kinds: &'static [FileKind],
    /// Whether it leaves alone what [`Stage::Paired`] made.
    pub keeps_paired: bool,
}

impl FileFlow {
    /// The flow of a processor whose config changes nothing about it.
    pub fn of(contract: &ProcessorContract) -> Self {
        Self {
            produces: contract.produces,
            passes_inputs: false,
            withholds: None,
            passes_on_skipped: contract.passes_on_skipped,
            removes: if contract.produces == Produces::Nothing {
                Removal::Always
            } else {
                Removal::Never
            },
            removed_kinds: &[],
            keeps_paired: false,
        }
    }

    /// The flow of a processor that hands on what it receives, or, with
    /// `takes_away`, moves the files away and hands on nothing.
    pub fn transfer(contract: &ProcessorContract, takes_away: bool) -> Self {
        if takes_away {
            Self {
                produces: Produces::Nothing,
                removes: Removal::Always,
                ..Self::of(contract)
            }
        } else {
            Self::of(contract)
        }
    }

    /// This flow with the sources deleted after success when `option`, the
    /// config option of that name, is on.
    pub fn removing_sources(mut self, option: &'static str, enabled: bool) -> Self {
        if enabled {
            self.removes = Removal::OnSuccess(option);
        }
        self
    }

    /// Whether the step removes a received file of `kind`, one it works on or
    /// uses, once its work is done.
    pub fn removes_kind(&self, kind: FileKind) -> bool {
        self.removes != Removal::Never
            && (self.removed_kinds.is_empty() || self.removed_kinds.contains(&kind))
    }

    /// Whether a step that failed, but may fail without stopping the workflow,
    /// hands on the files it received.
    ///
    /// It does when it would have handed on a version of them, so the steps
    /// after it go on with the version it was given. A thumbnail or an upload
    /// hands on nothing: a later step must not take the video for a picture,
    /// nor delete a file because an upload that failed passed it on.
    pub fn hands_on_inputs_after_failure(&self) -> bool {
        self.passes_inputs || self.produces == Produces::SameKind
    }
}

/// How far a video is from the one that was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoRole {
    Original,
    Converted,
    Merged,
    /// With its chat burned in.
    Burned,
}

/// The second file a step needs for each file it works on, and uses for one of
/// them only.
///
/// It is the one made from the danmu recorded with the file, if the step
/// received it, or else the received file with the same name, with or without
/// `_danmaku` after it. Failing these, the first is taken from where it lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Partner {
    /// Its extension in lowercase.
    pub ext: &'static str,
    /// Whether the danmu recorded with the file counts, and not just its name.
    pub beside_danmu: bool,
    /// Whether the step fails for a file without one, instead of passing over
    /// it.
    pub required: bool,
}

/// What a step makes each of its files from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MadeFrom {
    /// One file from every file it works on.
    Each,
    /// One file from every file it works on, together with another that belongs
    /// to the same recording.
    EachWith(Partner),
    /// One file from the videos of all parts. A single part is handed on as it
    /// is.
    Parts,
    /// One file from everything it works on.
    All,
}

/// The files a step writes for the steps after it, with its config applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenFile {
    pub made_from: MadeFrom,
    /// Where it is written, with its placeholders; `None` for next to the
    /// (first) file it is made from, named like it.
    pub path: Option<String>,
    /// Its kind; `None` for the kind of the file it is made from.
    pub kind: Option<FileKind>,
    /// Its extension in lowercase, empty when it cannot be told in advance;
    /// `None` for that of the (first) file it is made from.
    pub ext: Option<String>,
    /// What its name has after the name of the (first) file it is made from.
    pub suffix: String,
    /// What its name has instead of `suffix` when it would otherwise be that of
    /// the file it is made from.
    pub suffix_in_place: &'static str,
    /// Whether one made from a single file that is no video keeps the ending of
    /// that file in its name, as in `part.xml.zip`. A part's chat file is named
    /// like its video, so the files made from the two would share a name.
    pub keeps_companion_ending: bool,
    /// The only extensions it can be made from; empty means any.
    pub from_exts: &'static [&'static str],
    /// What a video becomes.
    pub role: VideoRole,
    /// Whether the danmu files of the parts it joins are joined too, into a file
    /// that is named like it.
    pub joins_danmu: bool,
    /// Whether it takes the place of a file that has its name already. If not,
    /// the step fails.
    pub overwrites: bool,
    /// Whether the files it is made from are told apart by their names alone,
    /// so that the step fails when two of them have the same one.
    pub distinct_sources: bool,
}

impl WrittenFile {
    /// A file of `kind` with the extension `ext`, named like its source.
    pub fn new(made_from: MadeFrom, kind: FileKind, ext: impl Into<String>) -> Self {
        Self {
            made_from,
            path: None,
            kind: Some(kind),
            ext: Some(ext.into()),
            suffix: String::new(),
            suffix_in_place: "",
            keeps_companion_ending: false,
            from_exts: &[],
            role: VideoRole::Converted,
            joins_danmu: false,
            overwrites: true,
            distinct_sources: false,
        }
    }

    /// Another version of its source. Without `ext`, or with a blank one, it
    /// has the extension of the source.
    pub fn version(made_from: MadeFrom, role: VideoRole, ext: Option<&str>) -> Self {
        Self {
            kind: None,
            ext: ext
                .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|ext| !ext.is_empty()),
            role,
            ..Self::new(made_from, FileKind::Video, "")
        }
    }

    pub fn with_suffix(mut self, suffix: impl Into<String>) -> Self {
        self.suffix = suffix.into();
        self
    }

    /// Write it to the configured `path`, unless that is missing or blank.
    pub fn at(mut self, path: Option<&str>) -> Self {
        self.path = path
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(str::to_owned);
        self
    }

    pub fn overwriting(mut self, overwrites: bool) -> Self {
        self.overwrites = overwrites;
        self
    }
}

/// Where a step puts copies of the files it receives, with its config applied.
#[derive(Debug, Clone)]
pub struct StepDestination {
    /// Whether it is on another machine or service, rather than a folder.
    pub remote: bool,
    /// The path as configured, with its placeholders; `None` when missing.
    pub template: Option<String>,
    /// Whether the steps after it get the copies instead of the files it
    /// received.
    pub hands_on_copies: bool,
    /// Kinds it copies besides the ones it works on.
    pub companions: &'static [FileKind],
    /// Whether it passes over a file the destination already holds, and then
    /// leaves the source where it is.
    pub skips_present: bool,
    /// Whether a copy takes the place of a file of the same name. If not, the
    /// step fails for the files that would.
    pub overwrites: bool,
    /// Whether it sends nothing and fails when two files have the same name.
    pub distinct_names: bool,
    /// The files it leaves out, matched against the path and the name alike.
    pub excluded: Option<RegexSet>,
    /// Whether the path can hold the credentials of an rclone connection
    /// string.
    pub may_hold_credentials: bool,
}

impl StepDestination {
    pub fn remote(template: Option<&str>) -> Self {
        Self {
            remote: true,
            ..Self::folder(template)
        }
    }

    pub fn folder(template: Option<&str>) -> Self {
        Self {
            remote: false,
            template: template
                .map(str::trim)
                .filter(|template| !template.is_empty())
                .map(str::to_owned),
            hands_on_copies: false,
            companions: &[],
            skips_present: false,
            overwrites: true,
            distinct_names: false,
            excluded: None,
            may_hold_credentials: false,
        }
    }
}

// ============================================================================
// Skipped inputs and job outcomes
// ============================================================================

/// Why a processor left an input alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// The processor does not work on this kind of file; the detail names
    /// the kind it received.
    WrongKind,
    /// The processor works on this kind of file but not in this container
    /// or format, as for metadata on `.ts`; the detail names the extension.
    UnsupportedFormat,
    /// The input already is an image.
    AlreadyImage,
    /// The video has no frames to take a thumbnail from.
    NoVideoFrames,
    /// The input has no audio stream.
    NoAudioStream,
    /// No subtitle matched the video.
    NoMatchingSubtitle,
    /// The subtitle that matched the video is gone.
    SubtitleMissing,
    /// The matched subtitle was already burned into an earlier video.
    SubtitleAlreadyUsed,
    /// The tool ran but wrote nothing, as for danmu with no messages.
    NoOutputProduced,
    /// The step's exclude patterns matched the input.
    ExcludedByFilter,
    /// The remote already has the same file.
    UnchangedOnRemote,
    /// The file was already gone.
    FileNotFound,
    /// The step received no files from the steps before it.
    NoInputs,
    /// Only one video part was recorded, so there was nothing to merge.
    SingleInput,
    /// The video parts cannot be joined without re-encoding.
    TracksDiffer,
    /// The paired-segment pipeline made the file, and the step deletes only
    /// what was recorded.
    KeptPairedOutput,
    /// A workflow of the file's segment failed, so the step did not remove it.
    KeptFailedSegment,
    /// A video of the same name took the audio file's place.
    SameNameVideo,
}

/// An input a job skipped, and whether it still went to the next steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedInput {
    pub path: String,
    pub reason: SkipReason,
    /// More about the reason: the kind of file received for
    /// [`SkipReason::WrongKind`], the extension for
    /// [`SkipReason::UnsupportedFormat`].
    #[serde(default)]
    pub detail: Option<String>,
    /// Whether the input was handed on unchanged.
    #[serde(default)]
    pub passed_on: bool,
}

impl SkippedInput {
    /// `path` skipped for `reason`, with the received kind as the detail of
    /// [`SkipReason::WrongKind`] and the lowercase extension as the detail of
    /// [`SkipReason::UnsupportedFormat`].
    pub fn new(path: impl Into<String>, reason: SkipReason, passed_on: bool) -> Self {
        let path = path.into();
        let detail = match reason {
            SkipReason::WrongKind => Some(FileKind::of_path(&path).as_str().to_owned()),
            SkipReason::UnsupportedFormat => Path::new(&path)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase),
            _ => None,
        };
        Self {
            path,
            reason,
            detail,
            passed_on,
        }
    }

    /// Set the detail.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// What a completed job did with its inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobOutcome {
    /// It worked on its inputs. Jobs that ran before skipped inputs were
    /// recorded also read as processed.
    Processed,
    /// It skipped every input.
    NothingToDo,
    /// It skipped some inputs.
    PartiallySkipped,
}

impl JobOutcome {
    /// The outcome of a completed job given the inputs it actually processed
    /// (`succeeded`) and the inputs it skipped (`skipped`).
    ///
    /// Selective multi-input processors such as `ass_burnin` and
    /// `danmaku_factory` only work on a subset of the job's inputs (videos or
    /// chat XMLs) and never list companion files in either slice, while
    /// `delete` and `baidupcs` may include skipped paths in `succeeded`. A job
    /// with skipped inputs therefore did work only when at least one
    /// non-skipped path succeeded.
    pub fn of_execution(succeeded: &[String], skipped: &[SkippedInput]) -> Self {
        if skipped.is_empty() {
            return Self::Processed;
        }
        let skipped: HashSet<&str> = skipped.iter().map(|input| input.path.as_str()).collect();
        if succeeded
            .iter()
            .any(|path| !skipped.contains(path.as_str()))
        {
            Self::PartiallySkipped
        } else {
            Self::NothingToDo
        }
    }

    /// Fallback outcome for a completed job whose `execution_info` recorded
    /// `skipped_inputs` without a persisted `outcome`. Paths are counted
    /// rather than matched, because a processor may report an input under its
    /// absolute path.
    pub fn of_completed(inputs: &[String], skipped: &[SkippedInput]) -> Self {
        if skipped.is_empty() {
            return Self::Processed;
        }
        let skipped: HashSet<&str> = skipped.iter().map(|input| input.path.as_str()).collect();
        let inputs: HashSet<&str> = inputs.iter().map(String::as_str).collect();
        if skipped.len() >= inputs.len() {
            Self::NothingToDo
        } else {
            Self::PartiallySkipped
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Processed => "processed",
            Self::NothingToDo => "nothing_to_do",
            Self::PartiallySkipped => "partially_skipped",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "processed" => Some(Self::Processed),
            "nothing_to_do" => Some(Self::NothingToDo),
            "partially_skipped" => Some(Self::PartiallySkipped),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_has_nothing_to_do_only_when_it_skipped_as_many_inputs_as_it_had() {
        let inputs = ["a.flv".to_owned(), "b.xml".to_owned()];
        let skipped = |paths: &[&str]| -> Vec<SkippedInput> {
            paths
                .iter()
                .map(|path| SkippedInput::new(*path, SkipReason::WrongKind, true))
                .collect()
        };
        assert_eq!(
            JobOutcome::of_completed(&inputs, &[]),
            JobOutcome::Processed
        );
        assert_eq!(
            JobOutcome::of_completed(&inputs, &skipped(&["b.xml"])),
            JobOutcome::PartiallySkipped
        );
        // A path reported twice still counts once.
        assert_eq!(
            JobOutcome::of_completed(&inputs, &skipped(&["b.xml", "b.xml"])),
            JobOutcome::PartiallySkipped
        );
        // A processor may report the absolute path of a relative input.
        assert_eq!(
            JobOutcome::of_completed(&inputs, &skipped(&["/rec/a.flv", "/rec/b.xml"])),
            JobOutcome::NothingToDo
        );

        // Processors that echo skipped paths into `succeeded_inputs` (`delete`,
        // `baidupcs`) still classify by whether any non-skipped input succeeded.
        assert_eq!(
            JobOutcome::of_execution(&["a.flv".to_owned()], &skipped(&["a.flv"])),
            JobOutcome::NothingToDo
        );
        assert_eq!(
            JobOutcome::of_execution(
                &["a.flv".to_owned(), "b.xml".to_owned()],
                &skipped(&["b.xml"])
            ),
            JobOutcome::PartiallySkipped
        );
    }

    fn manifest() -> PipelineInputManifest {
        PipelineInputManifest::new(
            "session",
            "streamer",
            ManifestScope::Session,
            vec![
                ManifestSegment {
                    segment_index: 2,
                    video: vec!["/rec/part2.mp4".to_owned(), "/rec/part2b.mp4".to_owned()],
                    danmu: vec!["/rec/part2.xml".to_owned()],
                    paired: Vec::new(),
                },
                ManifestSegment {
                    segment_index: 0,
                    video: vec!["/rec/part0.mp4".to_owned()],
                    danmu: vec!["/rec/part0.xml".to_owned()],
                    paired: Vec::new(),
                },
                ManifestSegment {
                    segment_index: 1,
                    video: vec!["/rec/part1.mp4".to_owned()],
                    danmu: Vec::new(),
                    paired: Vec::new(),
                },
            ],
        )
    }

    #[test]
    fn serde_round_trip_keeps_scope_and_segment_order() {
        let manifest = manifest();
        assert_eq!(
            manifest
                .segments
                .iter()
                .map(|segment| segment.segment_index)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let json = serde_json::to_string(&manifest).unwrap();
        assert_eq!(
            serde_json::from_str::<PipelineInputManifest>(&json).unwrap(),
            manifest
        );
        // Jobs stored before failures were recorded, and scripts that read the
        // manifest, see the same JSON as long as no segment failed.
        assert!(!json.contains("failed_segments"), "{json}");

        let segment =
            PipelineInputManifest::new("s", "t", ManifestScope::Segment { index: 7 }, Vec::new());
        let value = serde_json::to_value(&segment).unwrap();
        assert_eq!(
            value["scope"],
            serde_json::json!({ "segment": { "index": 7 } })
        );
        assert_eq!(value["version"], PipelineInputManifest::VERSION);
        assert!(segment.is_empty());
        assert!(!manifest.is_empty());
    }

    #[test]
    fn danmu_for_video_matches_by_spelling_then_stem() {
        let manifest = manifest();
        assert_eq!(
            manifest.danmu_for_video("/rec/part2b.mp4"),
            &["/rec/part2.xml".to_owned()]
        );
        assert_eq!(
            manifest.danmu_for_video("/archive/PART0.flv"),
            &["/rec/part0.xml".to_owned()]
        );
        assert!(manifest.danmu_for_video("/rec/part1.mp4").is_empty());
        assert!(manifest.danmu_for_video("/rec/unknown.mp4").is_empty());

        assert_eq!(
            manifest.video_for_danmu("/rec/part2.xml"),
            &["/rec/part2.mp4".to_owned(), "/rec/part2b.mp4".to_owned()]
        );
        assert_eq!(
            manifest.video_for_danmu("/archive/PART0.xml"),
            &["/rec/part0.mp4".to_owned()]
        );
        assert_eq!(
            manifest.video_for_danmu("/archive/PART0_danmaku.xml"),
            &["/rec/part0.mp4".to_owned()]
        );
        assert!(manifest.video_for_danmu("/rec/unknown.xml").is_empty());

        #[cfg(windows)]
        {
            let same_stem = PipelineInputManifest::new(
                "session",
                "streamer",
                ManifestScope::Session,
                vec![
                    ManifestSegment {
                        segment_index: 0,
                        video: vec![r"D:\Rec\day1\001.mp4".to_owned()],
                        danmu: vec![r"D:\Rec\day1\001.xml".to_owned()],
                        paired: Vec::new(),
                    },
                    ManifestSegment {
                        segment_index: 1,
                        video: vec![r"D:\Rec\day2\001.mp4".to_owned()],
                        danmu: vec![r"D:\Rec\day2\001.xml".to_owned()],
                        paired: Vec::new(),
                    },
                ],
            );
            assert_eq!(
                same_stem.video_for_danmu(r"d:\rec\day2\001.xml"),
                &[r"D:\Rec\day2\001.mp4".to_owned()]
            );
        }
    }

    #[test]
    fn a_merge_joins_one_video_per_part_in_recording_order() {
        fn strings(paths: &[&str]) -> Vec<String> {
            paths.iter().map(|path| (*path).to_owned()).collect()
        }
        fn parts(joined: &[&str], replaced: &[&str]) -> MergeParts {
            MergeParts {
                joined: strings(joined),
                replaced: strings(replaced),
            }
        }
        let mut manifest = manifest();

        // Remuxed copies resolve by stem, and unlisted videos come last.
        assert_eq!(
            manifest.merge_parts(
                strings(&[
                    "/rec/extra.mp4",
                    "/rec/part2.mkv",
                    "/rec/part1.mp4",
                    "/rec/part0.mkv",
                ]),
                PartVideo::Paired
            ),
            parts(
                &[
                    "/rec/part0.mkv",
                    "/rec/part1.mp4",
                    "/rec/part2.mkv",
                    "/rec/extra.mp4",
                ],
                &[]
            )
        );

        // Part 0 was burned, part 1 had no danmu, and part 2 only got subtitles.
        manifest.segments[0].paired = strings(&[
            "/rec/part0.ass",
            "/rec/part0_burnin.mp4",
            "/rec/part0_small.mp4",
        ]);
        manifest.segments[2].paired = strings(&["/rec/part2.ass"]);
        let all = strings(&[
            "/rec/part0.mp4",
            "/rec/part1.mp4",
            "/rec/part2.mp4",
            "/rec/part2b.mp4",
            "/rec/part0_small.mp4",
            "/rec/part0_burnin.mp4",
        ]);
        assert_eq!(
            manifest.merge_parts(all.clone(), PartVideo::Paired),
            parts(
                &[
                    "/rec/part0_burnin.mp4",
                    "/rec/part1.mp4",
                    "/rec/part2.mp4",
                    "/rec/part2b.mp4",
                ],
                &["/rec/part0_small.mp4", "/rec/part0.mp4"]
            )
        );
        assert_eq!(
            manifest.merge_parts(all, PartVideo::Recorded),
            parts(
                &[
                    "/rec/part0.mp4",
                    "/rec/part1.mp4",
                    "/rec/part2.mp4",
                    "/rec/part2b.mp4",
                ],
                &["/rec/part0_burnin.mp4", "/rec/part0_small.mp4"]
            )
        );

        // Tagged versions stand for the videos they were made from.
        assert_eq!(
            manifest.merge_parts(
                strings(&[
                    "/rec/part0_meta.mp4",
                    "/rec/part1_meta.mp4",
                    "/rec/part2_meta.mp4",
                    "/rec/part0_burnin_meta.mp4",
                ]),
                PartVideo::Paired
            ),
            parts(
                &[
                    "/rec/part0_burnin_meta.mp4",
                    "/rec/part1_meta.mp4",
                    "/rec/part2_meta.mp4",
                ],
                &["/rec/part0_meta.mp4"]
            )
        );

        // The version most steps were applied to is joined, and the others are
        // left out, unless the recordings are asked for.
        manifest.segments[0].paired.clear();
        let versions = strings(&[
            "/rec/part0.mkv",
            "/rec/part1.mkv",
            "/rec/part0_burnin.mp4",
            "/rec/part1_burnin.mp4",
            "/rec/part0.mp4",
        ]);
        let burned = strings(&["/rec/part0_burnin.mp4", "/rec/part1_burnin.mp4"]);
        let paired = manifest.merge_parts(versions.clone(), PartVideo::Paired);
        assert_eq!(paired.joined, burned);
        assert_eq!(paired.replaced.len(), 3);
        let recorded = manifest.merge_parts(versions, PartVideo::Recorded);
        assert_eq!(
            recorded.joined,
            strings(&["/rec/part0.mp4", "/rec/part1.mkv"])
        );

        // Without the burned copy among the inputs the original is the part.
        assert_eq!(
            manifest.merge_parts(
                strings(&["/rec/part1.mp4", "/rec/part0.mp4"]),
                PartVideo::Paired
            ),
            parts(&["/rec/part0.mp4", "/rec/part1.mp4"], &[])
        );
    }

    #[test]
    fn a_merge_never_drops_a_part_whose_file_name_another_part_uses() {
        let segment = |segment_index, day: &str, paired: Vec<String>| ManifestSegment {
            segment_index,
            video: vec![format!("/rec/{day}/001.mp4")],
            danmu: Vec::new(),
            paired,
        };
        let manifest = PipelineInputManifest::new(
            "session",
            "streamer",
            ManifestScope::Session,
            vec![
                segment(0, "day1", vec!["/rec/day1/001_burnin.mp4".to_owned()]),
                segment(1, "day2", Vec::new()),
            ],
        );
        for (day2, day1) in [
            ("/rec/day2/001.mp4", "/rec/day1/001_burnin.mp4"),
            ("/rec/day2/001_meta.mp4", "/rec/day1/001_burnin_meta.mp4"),
            ("/archive/day2/001.mp4", "/archive/day1/001_burnin.mp4"),
        ] {
            assert_eq!(
                manifest.merge_parts(vec![day2.to_owned(), day1.to_owned()], PartVideo::Paired),
                MergeParts {
                    joined: vec![day1.to_owned(), day2.to_owned()],
                    replaced: Vec::new(),
                }
            );
        }
    }

    #[test]
    fn danmu_goes_with_the_part_it_was_recorded_with() {
        fn strings(paths: &[&str]) -> Vec<String> {
            paths.iter().map(|path| (*path).to_owned()).collect()
        }
        let segment = |segment_index, day: &str| ManifestSegment {
            segment_index,
            video: vec![format!("/rec/{day}/001.mp4")],
            danmu: vec![format!("/rec/{day}/001.xml")],
            paired: vec![format!("/rec/{day}/001_burnin.mp4")],
        };
        let manifest = PipelineInputManifest::new(
            "session",
            "streamer",
            ManifestScope::Session,
            vec![segment(0, "day1"), segment(1, "day2"), segment(2, "day3")],
        );
        // The second part is not joined, so its danmu has no place either.
        assert_eq!(
            parts_of_danmu(
                Some(&manifest),
                &strings(&["/rec/day1/001_burnin.mp4", "/rec/day3/001_meta.mp4"]),
                &strings(&[
                    "/rec/day3/001.xml",
                    "/rec/day2/001.xml",
                    "/rec/day1/001.xml"
                ]),
            ),
            [Some(1..2), None, Some(0..1)]
        );

        // An earlier step cut the first part in two.
        let mut cut = manifest.clone();
        cut.segments[0].video.push("/rec/day1/002.mp4".to_owned());
        assert_eq!(
            parts_of_danmu(
                Some(&cut),
                &strings(&[
                    "/rec/day1/001.mp4",
                    "/rec/day1/002.mp4",
                    "/rec/day2/001.mp4"
                ]),
                &strings(&["/rec/day1/001.xml", "/rec/day2/001.xml"]),
            ),
            [Some(0..2), Some(2..3)]
        );

        // Without a list the names decide, unless two videos fit equally well.
        let videos = strings(&["/rec/a.mp4", "/rec/a_1.mp4", "/rec/b_1.mp4", "/rec/b_2.mp4"]);
        assert_eq!(
            parts_of_danmu(
                None,
                &videos,
                &strings(&[
                    "/rec/a.xml",
                    "/rec/A_1_danmaku.xml",
                    "/rec/b.xml",
                    "/rec/c.xml"
                ]),
            ),
            [Some(0..1), Some(1..2), None, None]
        );
        assert_eq!(
            parts_of_danmu(
                None,
                &strings(&["/rec/day1/001.mp4", "/rec/day2/001.mp4"]),
                &strings(&["/rec/day2/001.xml", "/rec/day1/001.xml", "/other/001.xml"]),
            ),
            [Some(1..2), Some(0..1), None]
        );
    }

    #[test]
    fn batch_items_carry_their_position_and_a_job_wide_percent() {
        let (tx, mut rx) = mpsc::channel(4);
        let reporter = ProgressReporter::new("job", tx);
        let mut snapshot = JobProgressSnapshot::new(ProgressKind::Ffmpeg);
        snapshot.percent = Some(50.0);
        snapshot.eta_secs = Some(10.0);

        reporter.clone().set_batch_item(1, 4, "/rec/a/seg_002.flv");
        reporter.report(snapshot.clone());
        let batch = rx.try_recv().unwrap().snapshot;
        assert_eq!(
            (
                batch.files_done,
                batch.files_total,
                batch.percent,
                batch.eta_secs,
                batch.current_file.as_deref()
            ),
            (Some(1), Some(4), Some(37.5), None, Some("seg_002.flv"))
        );

        reporter.set_batch_item(3, 4, "/rec/a/seg_004.flv");
        reporter.report(snapshot);
        assert_eq!(rx.try_recv().unwrap().snapshot.eta_secs, Some(10.0));
    }

    #[test]
    fn temp_paths_match_only_their_own_output() {
        let output = Path::new("/videos/stream.part1.mp4");
        let temp = temp_path_for(output);
        assert!(is_temp_path_for(&temp, output));
        assert!(!is_temp_path_for(&temp, Path::new("/videos/other.mp4")));
        assert!(!is_temp_path_for(
            &temp,
            Path::new("/elsewhere/stream.part1.mp4")
        ));
        assert!(!is_temp_path_for(output, output));

        let bare = Path::new("/videos/stream");
        assert!(is_temp_path_for(&temp_path_for(bare), bare));

        for name in [
            "stream.part1.tmp-not-a-uuid.mp4",
            "stream.part1.tmp-6d1c3d5e-8a3b-4c41-9d2e-1f0a9b7c2e11.mkv",
            "stream.part1.tmp-6d1c3d5e8a3b4c419d2e1f0a9b7c2e11.mp4",
            "stream.part1.mp4",
        ] {
            assert!(
                !is_temp_path_for(&Path::new("/videos").join(name), output),
                "{name}"
            );
        }
        assert!(is_temp_path_for(
            &Path::new("/videos").join("stream.part1.tmp-6d1c3d5e-8a3b-4c41-9d2e-1f0a9b7c2e11.mp4"),
            output
        ));
    }

    #[cfg(windows)]
    #[test]
    fn removing_a_read_only_leftover_clears_the_attribute() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("a.tmp-x.mp4");
        std::fs::write(&file, b"partial").unwrap();
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions).unwrap();

        assert!(remove_leftover(&file).unwrap());
        assert!(!file.exists());
    }

    #[test]
    fn login_material_builds_quoted_repl_input_and_refuses_line_breaks() {
        let material = LoginMaterial {
            cookies: Some("BDUSS=a; STOKEN=B".to_string()),
            bduss: Some("ignored".to_string()),
            stoken: Some("ignored".to_string()),
        };
        assert!(material.is_usable());
        assert_eq!(
            String::from_utf8(material.login_input().unwrap()).unwrap(),
            "login -cookies=\"BDUSS=a; STOKEN=B\"\nquit\n"
        );

        let material = LoginMaterial {
            cookies: None,
            bduss: Some("bd".to_string()),
            stoken: Some("ST".to_string()),
        };
        assert_eq!(
            String::from_utf8(material.login_input().unwrap()).unwrap(),
            "login -bduss=\"bd\" -stoken=\"ST\"\nquit\n"
        );
        assert_eq!(material.secrets(), vec!["bd", "ST"]);

        let empty = LoginMaterial {
            cookies: Some("  ".to_string()),
            bduss: None,
            stoken: Some("orphan-stoken".to_string()),
        };
        assert!(!empty.is_usable());
        assert!(empty.login_input().is_err());

        // The input is a script for BaiduPCS-Go's REPL on stdin: quotes and
        // backslashes stay inside the quoted value, and a value that could end
        // the line and start another command is refused.
        let quoting = LoginMaterial {
            cookies: Some(r#"BDUSS="a\b"#.to_string()),
            ..LoginMaterial::default()
        };
        assert_eq!(
            String::from_utf8(quoting.login_input().unwrap()).unwrap(),
            "login -cookies=\"BDUSS=\\\"a\\\\b\"\nquit\n"
        );
        for material in [
            LoginMaterial {
                cookies: Some("BDUSS=a\nquit".to_string()),
                ..LoginMaterial::default()
            },
            LoginMaterial {
                bduss: Some("bd\rquit".to_string()),
                ..LoginMaterial::default()
            },
            LoginMaterial {
                bduss: Some("bd".to_string()),
                stoken: Some("ST\0quit".to_string()),
                ..LoginMaterial::default()
            },
        ] {
            assert!(material.login_input().is_err(), "{material:?}");
        }
    }
}
