use std::sync::Arc;

use hls::{
    HlsData, M4sData, M4sInitSegmentData, ProgramInfo, Resolution, StreamEntry,
    StreamProfileOptions, TsAnalysis, TsSegmentData, TsStreamInfo,
};
use mp4::{
    isobmff::{InitSegmentInfo, ParseOptions, parse_init_segment_with_options},
    timing::{InitTiming, SegmentTiming, TrackTimeSpan},
};
use pipeline_common::{
    AudioCodecInfo, DiscontinuityChange, DiscontinuityDetails, PipelineError, Processor,
    SplitReason, StreamerContext, VideoCodecInfo, crc32,
};
use tracing::{debug, info, warn};

/// Maximum backward overlap tolerated when checking media timestamp continuity
/// across a discontinuity (covers slight A/V interleave offsets at splices).
const FMP4_BACKWARD_TOLERANCE_MS: i64 = -500;
/// Maximum forward jitter tolerated for lossless fMP4 format-change promotion
/// (covers GOP alignment / encoder re-sync jitter without hiding multi-second
/// CDN frame drops).
const FMP4_FORWARD_TOLERANCE_MS: i64 = 1_500;
/// Secondary track skew tolerance when the primary track is strictly continuous.
const FMP4_COMPANION_MIN_MS: i64 = -1_000;
const FMP4_COMPANION_MAX_MS: i64 = 3_000;

/// TS PCR/PTS continuity bounds (wider backward bound accounts for B-frame CTS
/// offset and integer `#EXTINF` duration rounding when PCR is absent).
const TS_BACKWARD_TOLERANCE_MS: i64 = -1_000;
const TS_FORWARD_TOLERANCE_MS: i64 = 1_500;

/// Minimum pre-boundary end time (5 s) and maximum post-boundary start time
/// (2 s) required to classify a backward jump as a timestamp reset to zero.
const RESET_PREV_MIN_NS: u128 = 5_000_000_000;
const RESET_NEXT_MAX_NS: u128 = 2_000_000_000;
const RESET_PREV_MIN_SECS: f64 = 5.0;
const RESET_NEXT_MAX_SECS: f64 = 2.0;

/// 33-bit 90 kHz MPEG-TS PTS/PCR wraparound period (~26.5 hours).
const TS_WRAP_SECS: f64 = (1u64 << 33) as f64 / 90_000.0;
const TS_WRAP_MARGIN_SECS: f64 = 30.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimingComparison {
    Continuous,
    Discontinuous { delta_ms: i64, reset: bool },
    Unknown,
}

#[derive(Debug, Clone, Copy)]
struct TrackEval {
    delta_ms: i64,
    reset: bool,
    continuous: bool,
}

struct PendingInit {
    segment: M4sInitSegmentData,
    crc: u32,
    info: InitSegmentInfo,
    timing: Option<InitTiming>,
    diff: Option<SplitReason>,
}

struct PendingBoundary {
    reason: SplitReason,
    pending_init: Option<PendingInit>,
}

/// An operator that splits HLS segments when meaningful stream parameters change
/// and refines upstream discontinuity/structure boundaries using media format
/// and timestamp continuity inspection.
///
/// # Split Triggers (will cause a new output file)
///
/// - **MP4 init segment changes**: Codec, resolution, audio config, or structural changes
/// - **Video resolution changes**: Detected via fMP4 init or TS SPS parsing
/// - **Program number / Transport Stream ID changes**: Indicates a different broadcast program
/// - **Elementary stream codec changes**: e.g., H.264 → H.265 at PMT or `stsd` level
///
/// Missing PSI is tolerated without replacing the last known program layout.
/// When an upstream `Discontinuity` (HLS `#EXT-X-DISCONTINUITY`) or
/// `StreamStructureChange` (DASH epoch change) arrives after media, it is held
/// until the first post-boundary media segment arrives:
///
/// - If a video/audio codec or resolution change occurred **and** media
///   timestamps (`tfdt` for fMP4, `PCR`/`PTS` for TS) stayed continuous, the
///   boundary is promoted to `ResolutionChange` / `VideoCodecChange` /
///   `AudioCodecChange`.
/// - Otherwise, a `Discontinuity` stays a discontinuity and is enriched with
///   any observed timestamp jump/reset and accompanying format change via
///   [`SplitReason::DiscontinuityWithDetails`].
pub struct SegmentSplitOperator {
    context: Arc<StreamerContext>,
    last_init_segment_crc: Option<u32>,
    last_init_info: Option<InitSegmentInfo>,
    last_init_timing: Option<InitTiming>,
    last_init_segment: Option<M4sInitSegmentData>,
    last_ts_analysis: Option<Arc<TsAnalysis>>,
    last_resolution: Option<Resolution>,
    /// Whether the currently open output file has received at least one media item.
    has_media_in_file: bool,
    /// Decode-time span of the most recent fMP4 media segment.
    last_fmp4_timing: Option<SegmentTiming>,
    /// End timestamp (seconds, 90 kHz clock) of the most recent TS segment.
    last_ts_end_secs: Option<f64>,
    /// Upstream discontinuity/structure marker held for one media item so
    /// format and timestamp continuity can be inspected before sealing the split.
    pending_boundary: Option<PendingBoundary>,
    /// Post-boundary init segment committed when a pending boundary was flushed
    /// by another mid-stream `EndMarker` before media arrived. Emitted right
    /// before the next fMP4 media segment so downstream writers never pair
    /// post-boundary fragments with a stale `moov`, while still avoiding an
    /// orphaned init segment if the stream ends before media arrives.
    deferred_init: Option<M4sInitSegmentData>,
}

impl SegmentSplitOperator {
    /// Creates a new SegmentSplitOperator with the given context.
    pub fn new(context: Arc<StreamerContext>) -> Self {
        Self {
            context,
            last_init_segment_crc: None,
            last_init_info: None,
            last_init_timing: None,
            last_init_segment: None,
            last_ts_analysis: None,
            last_resolution: None,
            has_media_in_file: false,
            last_fmp4_timing: None,
            last_ts_end_secs: None,
            pending_boundary: None,
            deferred_init: None,
        }
    }

    // Calculate CRC32 for byte content (zlib CRC-32 for data fingerprinting, not MPEG-2 CRC-32).
    fn calculate_crc(data: &[u8]) -> u32 {
        crc32(data)
    }

    fn parse_init(data: &M4sInitSegmentData) -> (u32, InitSegmentInfo, Option<InitTiming>) {
        let crc = Self::calculate_crc(&data.data);
        let info = parse_init_segment_with_options(
            &data.data,
            ParseOptions {
                include_resolution: true,
            },
        );
        let timing = InitTiming::from_init(&data.data);
        (crc, info, timing)
    }

    /// Compare two fMP4 init segments and classify the highest-signal change.
    fn diff_init_segments(
        prev_crc: u32,
        prev: &InitSegmentInfo,
        next_crc: u32,
        next: &InitSegmentInfo,
    ) -> Option<SplitReason> {
        if prev_crc == next_crc {
            return None;
        }

        let prev_video =
            prev.video_codec_info(prev.video_config_bytes().map_or(0, Self::calculate_crc));
        let next_video =
            next.video_codec_info(next.video_config_bytes().map_or(0, Self::calculate_crc));

        if let (Some(from_v), Some(to_v)) = (prev_video, next_video) {
            if from_v.codec != to_v.codec {
                return Some(SplitReason::VideoCodecChange {
                    from: from_v,
                    to: to_v,
                });
            }
            if let (Some(fw), Some(fh), Some(tw), Some(th)) =
                (from_v.width, from_v.height, to_v.width, to_v.height)
                && (fw, fh) != (tw, th)
            {
                return Some(SplitReason::ResolutionChange {
                    from: (fw, fh),
                    to: (tw, th),
                });
            }
            if (from_v.profile, from_v.level) != (to_v.profile, to_v.level) {
                return Some(SplitReason::VideoCodecChange {
                    from: from_v,
                    to: to_v,
                });
            }
        }

        let prev_audio =
            prev.audio_codec_info(prev.audio_config_bytes().map_or(0, Self::calculate_crc));
        let next_audio =
            next.audio_codec_info(next.audio_config_bytes().map_or(0, Self::calculate_crc));
        if let (Some(from_a), Some(to_a)) = (prev_audio, next_audio)
            && (from_a.codec != to_a.codec
                || from_a.sample_rate != to_a.sample_rate
                || from_a.channels != to_a.channels)
        {
            return Some(SplitReason::AudioCodecChange {
                from: from_a,
                to: to_a,
            });
        }

        Some(SplitReason::StreamStructureChange {
            description: "init segment changed".to_string(),
        })
    }

    fn is_promotable_format_change(reason: &SplitReason) -> bool {
        matches!(
            reason,
            SplitReason::VideoCodecChange { .. }
                | SplitReason::AudioCodecChange { .. }
                | SplitReason::ResolutionChange { .. }
        )
    }

    fn eval_fmp4_track(prev: TrackTimeSpan, next: TrackTimeSpan) -> TrackEval {
        let delta_ns = next.start_ns as i128 - prev.end_ns as i128;
        let delta_ms = (delta_ns / 1_000_000).clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let reset = prev.end_ns > RESET_PREV_MIN_NS && next.start_ns < RESET_NEXT_MAX_NS;
        let continuous =
            !reset && (FMP4_BACKWARD_TOLERANCE_MS..=FMP4_FORWARD_TOLERANCE_MS).contains(&delta_ms);
        TrackEval {
            delta_ms,
            reset,
            continuous,
        }
    }

    fn compare_fmp4_timing(
        prev: Option<SegmentTiming>,
        next: Option<SegmentTiming>,
    ) -> TimingComparison {
        let (Some(prev), Some(next)) = (prev, next) else {
            return TimingComparison::Unknown;
        };
        let audio = prev
            .audio
            .zip(next.audio)
            .map(|(p, n)| Self::eval_fmp4_track(p, n));
        let video = prev
            .video
            .zip(next.video)
            .map(|(p, n)| Self::eval_fmp4_track(p, n));

        match (audio, video) {
            (Some(a), Some(v)) => {
                if a.reset || v.reset {
                    return TimingComparison::Discontinuous {
                        delta_ms: if v.reset { v.delta_ms } else { a.delta_ms },
                        reset: true,
                    };
                }
                if (a.continuous
                    && (FMP4_COMPANION_MIN_MS..=FMP4_COMPANION_MAX_MS).contains(&v.delta_ms))
                    || (v.continuous
                        && (FMP4_COMPANION_MIN_MS..=FMP4_COMPANION_MAX_MS).contains(&a.delta_ms))
                {
                    return TimingComparison::Continuous;
                }
                let delta_ms = if a.delta_ms.unsigned_abs() >= v.delta_ms.unsigned_abs() {
                    a.delta_ms
                } else {
                    v.delta_ms
                };
                TimingComparison::Discontinuous {
                    delta_ms,
                    reset: false,
                }
            }
            (Some(t), None) | (None, Some(t)) => {
                if t.continuous {
                    TimingComparison::Continuous
                } else {
                    TimingComparison::Discontinuous {
                        delta_ms: t.delta_ms,
                        reset: t.reset,
                    }
                }
            }
            (None, None) => TimingComparison::Unknown,
        }
    }

    fn extract_ts_timing(segment: &TsSegmentData, analysis: &TsAnalysis) -> Option<(f64, f64)> {
        let duration = if segment.segment.duration.is_finite() && segment.segment.duration > 0.0 {
            f64::from(segment.segment.duration)
        } else {
            0.0
        };

        if let Some(first_pcr) = analysis.stream_info.first_pcr {
            let last_pcr = analysis.stream_info.last_pcr.unwrap_or(first_pcr);
            let end = if (last_pcr - first_pcr).abs() > 1e-6 {
                last_pcr
            } else {
                (first_pcr + duration) % TS_WRAP_SECS
            };
            return Some((first_pcr, end));
        }

        let min_pts = analysis
            .stream_info
            .programs
            .iter()
            .flat_map(|p| {
                p.video_streams
                    .iter()
                    .chain(&p.audio_streams)
                    .filter_map(|s| s.first_pts)
            })
            .min()?;
        let start = min_pts as f64 / 90_000.0;
        let end = (start + duration) % TS_WRAP_SECS;
        Some((start, end))
    }

    fn compare_ts_timing(prev_end: Option<f64>, next_start: Option<f64>) -> TimingComparison {
        let (Some(prev_end), Some(next_start)) = (prev_end, next_start) else {
            return TimingComparison::Unknown;
        };
        let is_wrap =
            prev_end > TS_WRAP_SECS - TS_WRAP_MARGIN_SECS && next_start < TS_WRAP_MARGIN_SECS;
        let effective_delta = if is_wrap {
            next_start + TS_WRAP_SECS - prev_end
        } else {
            next_start - prev_end
        };
        let reset = !is_wrap && prev_end > RESET_PREV_MIN_SECS && next_start < RESET_NEXT_MAX_SECS;
        let delta_ms = (effective_delta * 1000.0).round() as i64;
        if !reset && (TS_BACKWARD_TOLERANCE_MS..=TS_FORWARD_TOLERANCE_MS).contains(&delta_ms) {
            TimingComparison::Continuous
        } else {
            TimingComparison::Discontinuous { delta_ms, reset }
        }
    }

    /// Resolve a held upstream boundary using the observed format diff and media
    /// timestamp continuity.
    fn resolve_boundary_reason(
        original: SplitReason,
        format_diff: Option<SplitReason>,
        timing: TimingComparison,
    ) -> SplitReason {
        let promotable = format_diff
            .as_ref()
            .is_some_and(Self::is_promotable_format_change);

        match original {
            SplitReason::Discontinuity => {
                if promotable
                    && timing == TimingComparison::Continuous
                    && let Some(reason) = format_diff
                {
                    return reason;
                }

                // Attach concrete codec/resolution or TS structural changes,
                // skipping opaque "init segment changed" noise when no codec
                // or resolution parameter actually differed.
                let format_change = format_diff.and_then(|diff| match &diff {
                    SplitReason::StreamStructureChange { description }
                        if description == "init segment changed" =>
                    {
                        None
                    }
                    _ => DiscontinuityChange::from_split_reason(diff),
                });

                let (timestamp_delta_ms, timestamp_reset) = match timing {
                    TimingComparison::Discontinuous { delta_ms, reset } => (Some(delta_ms), reset),
                    TimingComparison::Continuous | TimingComparison::Unknown => (None, false),
                };

                if format_change.is_some() || timestamp_reset || timestamp_delta_ms.is_some() {
                    SplitReason::DiscontinuityWithDetails(Box::new(DiscontinuityDetails {
                        timestamp_delta_ms,
                        timestamp_reset,
                        format_change,
                    }))
                } else {
                    SplitReason::Discontinuity
                }
            }
            SplitReason::StreamStructureChange { description } => {
                if promotable
                    && timing == TimingComparison::Continuous
                    && let Some(reason) = format_diff
                {
                    reason
                } else {
                    SplitReason::StreamStructureChange { description }
                }
            }
            other => other,
        }
    }

    // Handle MP4 init segment when no upstream boundary is pending.
    fn handle_init_segment(&mut self, data: &M4sInitSegmentData) -> Option<SplitReason> {
        let (crc, info, timing) = Self::parse_init(data);
        let mut split_reason = None;

        if let (Some(previous_crc), Some(previous_info)) =
            (self.last_init_segment_crc, self.last_init_info.as_ref())
        {
            if let Some(reason) = Self::diff_init_segments(previous_crc, previous_info, crc, &info)
            {
                info!(
                    stream = %self.context.name,
                    ?reason,
                    "Detected different init segment, splitting the stream"
                );
                split_reason = Some(reason);
            }
        } else {
            info!("{} First init segment encountered", self.context.name);
        }

        self.last_init_segment = Some(data.clone());
        self.last_init_segment_crc = Some(crc);
        self.last_init_info = Some(info);
        self.last_init_timing = timing;

        split_reason
    }

    // Handle TS segment. `across_boundary` relaxes the random-access-indicator
    // gate for resolution updates on the first segment after an explicit
    // upstream discontinuity so muxers that omit RAI still report PK switches.
    fn handle_ts_segment(
        &mut self,
        input: &TsSegmentData,
        across_boundary: bool,
    ) -> (Option<SplitReason>, Option<(f64, f64)>) {
        // The first SPS may arrive arbitrarily late. Ask for the full analysis
        // up front so the limiter can reuse it without parsing the TS again.
        let analysis = match input.analysis(StreamProfileOptions {
            include_resolution: true,
        }) {
            Ok(analysis) => analysis,
            Err(error) => {
                warn!(stream = %self.context.name, %error, "Failed to analyze TS segment");
                if across_boundary {
                    self.reset_ts_baselines();
                }
                return (None, None);
            }
        };

        let timing = Self::extract_ts_timing(input, &analysis);

        if !analysis.has_psi {
            debug!(
                "{} TS segment has no PSI tables, skipping analysis",
                self.context.name
            );
            if across_boundary {
                self.reset_ts_baselines();
            }
            return (None, timing);
        }

        // has_psi is set by a PAT alone; an empty programs list means the PMT was absent,
        // cut across the segment boundary, or failed CRC. Comparing an empty layout against
        // the previous layout would emit a spurious StreamStructureChange, so treat it like the
        // no-PSI case and retain the last complete analysis.
        if analysis.stream_info.programs.is_empty() {
            debug!(
                "{} TS segment has PAT but no parsed PMT, skipping structural comparison",
                self.context.name
            );
            if across_boundary {
                self.reset_ts_baselines();
            }
            return (None, timing);
        }

        let current_stream_info = &analysis.stream_info;
        // Once a baseline exists, only a random-access segment may move it
        // mid-stream; after an explicit boundary, also accept PSI-bearing
        // segments for muxers that omit random_access_indicator.
        let allow_resolution =
            self.last_resolution.is_none() || analysis.has_random_access || across_boundary;
        let resolution = analysis.resolution.filter(|_| allow_resolution);

        let mut split_reason = self.last_ts_analysis.as_ref().and_then(|previous| {
            Self::structure_change(
                &previous.stream_info,
                current_stream_info,
                self.last_resolution,
                resolution,
            )
        });
        if let Some(reason) = &split_reason {
            info!(stream = %self.context.name, ?reason, "TS program structure changed");
        }

        // Update the baseline even if a codec/program change already selected a
        // split. Otherwise the following unchanged segment would split again.
        if let Some(current_resolution) = resolution {
            if split_reason.is_none()
                && let Some(previous) = self.last_resolution
                && previous != current_resolution
            {
                info!(
                    stream = %self.context.name,
                    from = %previous,
                    to = %current_resolution,
                    "Video resolution changed"
                );
                split_reason = Some(SplitReason::ResolutionChange {
                    from: (previous.width, previous.height),
                    to: (current_resolution.width, current_resolution.height),
                });
            }
            self.last_resolution = Some(current_resolution);
        } else if across_boundary
            || matches!(
                split_reason,
                Some(
                    SplitReason::VideoCodecChange { .. }
                        | SplitReason::StreamStructureChange { .. }
                )
            )
        {
            // The first SPS after a video or program switch establishes the
            // new baseline. Comparing it with the old one would split twice.
            self.last_resolution = None;
        }
        // The analysis owns metadata only, not the segment bytes. Sharing it
        // avoids cloning every program, stream, language and splice event.
        self.last_ts_analysis = Some(analysis);

        (split_reason, timing)
    }

    /// Compares program layouts. PCR PID and stream-count changes are not
    /// structural: which PID carries timing, or which tracks a segment happens
    /// to include, does not change how the program decodes.
    fn structure_change(
        previous: &TsStreamInfo,
        current: &TsStreamInfo,
        previous_resolution: Option<Resolution>,
        current_resolution: Option<Resolution>,
    ) -> Option<SplitReason> {
        let structure =
            |description: String| Some(SplitReason::StreamStructureChange { description });
        if previous.transport_stream_id != current.transport_stream_id {
            return structure(format!(
                "transport stream ID changed: {} -> {}",
                previous.transport_stream_id, current.transport_stream_id
            ));
        }
        if previous.program_count != current.program_count {
            return structure(format!(
                "program count changed: {} -> {}",
                previous.program_count, current.program_count
            ));
        }
        if previous.programs.len() != current.programs.len() {
            return structure(format!(
                "number of programs changed: {} -> {}",
                previous.programs.len(),
                current.programs.len()
            ));
        }
        previous
            .programs
            .iter()
            .zip(&current.programs)
            .find_map(|(previous, current)| {
                Self::program_change(previous, current, previous_resolution, current_resolution)
            })
    }

    fn program_change(
        previous: &ProgramInfo,
        current: &ProgramInfo,
        previous_resolution: Option<Resolution>,
        current_resolution: Option<Resolution>,
    ) -> Option<SplitReason> {
        if previous.program_number != current.program_number {
            return Some(SplitReason::StreamStructureChange {
                description: format!(
                    "program number changed: {} -> {}",
                    previous.program_number, current.program_number
                ),
            });
        }
        let changed_codec = |previous: &[StreamEntry], current: &[StreamEntry]| {
            previous
                .iter()
                .zip(current)
                .find(|(previous, current)| previous.stream_type != current.stream_type)
                .map(|(previous, current)| {
                    (
                        format!("{:?}", previous.stream_type),
                        format!("{:?}", current.stream_type),
                    )
                })
        };
        if let Some((from, to)) = changed_codec(&previous.video_streams, &current.video_streams) {
            let codec = |codec, resolution: Option<Resolution>| VideoCodecInfo {
                codec,
                profile: None,
                level: None,
                width: resolution.map(|r| r.width),
                height: resolution.map(|r| r.height),
                signature: 0,
            };
            return Some(SplitReason::VideoCodecChange {
                from: codec(from, previous_resolution),
                to: codec(to, current_resolution),
            });
        }
        changed_codec(&previous.audio_streams, &current.audio_streams).map(|(from, to)| {
            let codec = |codec| AudioCodecInfo {
                codec,
                sample_rate: None,
                channels: None,
                signature: 0,
            };
            SplitReason::AudioCodecChange {
                from: codec(from),
                to: codec(to),
            }
        })
    }

    fn reset_ts_baselines(&mut self) {
        self.last_ts_analysis = None;
        self.last_resolution = None;
    }

    /// Flush any held upstream boundary unchanged. When `preserve_init` is true
    /// (a mid-stream `EndMarker`, rather than `finish()`), any captured
    /// post-boundary init segment is committed to the baseline and held in
    /// `deferred_init` for emission immediately before the next fMP4 media
    /// segment; on `finish()`, an orphaned init is dropped so no empty output
    /// file is opened.
    fn flush_pending_boundary(
        &mut self,
        preserve_init: bool,
        output: &mut dyn FnMut(HlsData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        if let Some(pending) = self.pending_boundary.take() {
            if preserve_init && let Some(pi) = pending.pending_init {
                self.last_init_segment = Some(pi.segment.clone());
                self.last_init_segment_crc = Some(pi.crc);
                self.last_init_info = Some(pi.info);
                self.last_init_timing = pi.timing;
                self.deferred_init = Some(pi.segment);
            }
            self.has_media_in_file = false;
            self.last_fmp4_timing = None;
            self.last_ts_end_secs = None;
            self.reset_ts_baselines();
            output(HlsData::end_marker_with_reason(pending.reason))?;
        }
        Ok(())
    }

    // Reset full operator state when the pipeline finishes.
    fn reset_all(&mut self) {
        self.last_init_segment_crc = None;
        self.last_init_info = None;
        self.last_init_timing = None;
        self.last_init_segment = None;
        self.reset_ts_baselines();
        self.has_media_in_file = false;
        self.last_fmp4_timing = None;
        self.last_ts_end_secs = None;
        self.pending_boundary = None;
        self.deferred_init = None;
    }
}

impl Processor<HlsData> for SegmentSplitOperator {
    fn process(
        &mut self,
        context: &Arc<StreamerContext>,
        input: HlsData,
        output: &mut dyn FnMut(HlsData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        if context.token.is_cancelled() {
            return Err(PipelineError::Cancelled);
        }

        match input {
            HlsData::EndMarker(reason) => {
                // Flush any previously held boundary before handling the new marker.
                self.flush_pending_boundary(true, output)?;

                if self.has_media_in_file
                    && let Some(
                        r
                        @ (SplitReason::Discontinuity | SplitReason::StreamStructureChange { .. }),
                    ) = reason
                {
                    self.pending_boundary = Some(PendingBoundary {
                        reason: r,
                        pending_init: None,
                    });
                    return Ok(());
                }

                // Keep the fMP4 init baseline across file boundaries because
                // mesio omits re-sending an unchanged `#EXT-X-MAP` across a
                // discontinuity, so a later map-only rotation still splits
                // before writing a new `moov`. Clear per-epoch timing and TS
                // baselines on every non-deferred boundary so stale state never
                // leaks across.
                self.has_media_in_file = false;
                self.last_fmp4_timing = None;
                self.last_ts_end_secs = None;
                self.reset_ts_baselines();
                output(HlsData::EndMarker(reason))?;
                Ok(())
            }
            HlsData::M4sData(M4sData::InitSegment(init)) => {
                debug!("Init segment received");
                if let Some(pending) = self.pending_boundary.as_mut() {
                    self.deferred_init = None;
                    let (crc, info, timing) = Self::parse_init(&init);
                    let diff = match (self.last_init_segment_crc, self.last_init_info.as_ref()) {
                        (Some(prev_crc), Some(prev_info)) => {
                            Self::diff_init_segments(prev_crc, prev_info, crc, &info)
                        }
                        _ => None,
                    };
                    pending.pending_init = Some(PendingInit {
                        segment: init,
                        crc,
                        info,
                        timing,
                        diff,
                    });
                    return Ok(());
                }

                let superseded_deferred = self.deferred_init.take().is_some();
                let split_reason = self.handle_init_segment(&init);
                if let Some(reason) = split_reason {
                    self.last_fmp4_timing = None;
                    self.last_ts_end_secs = None;
                    self.reset_ts_baselines();
                    if !superseded_deferred {
                        debug!(
                            stream = %self.context.name,
                            "Emitting end marker for segment split"
                        );
                        self.has_media_in_file = false;
                        output(HlsData::end_marker_with_reason(reason))?;
                    }
                }
                output(HlsData::M4sData(M4sData::InitSegment(init)))?;
                Ok(())
            }
            HlsData::M4sData(M4sData::Segment(segment)) => {
                self.reset_ts_baselines();
                if let Some(pending) = self.pending_boundary.take() {
                    let (format_diff, pending_init_data) = match pending.pending_init {
                        Some(pi) => {
                            self.last_init_segment = Some(pi.segment.clone());
                            self.last_init_segment_crc = Some(pi.crc);
                            self.last_init_info = Some(pi.info);
                            self.last_init_timing = pi.timing;
                            (pi.diff, Some(pi.segment))
                        }
                        None => (None, None),
                    };

                    let new_timing = self
                        .last_init_timing
                        .as_ref()
                        .map(|t| t.probe_segment(&segment.data))
                        .filter(|t| !t.is_empty());
                    let comparison = Self::compare_fmp4_timing(self.last_fmp4_timing, new_timing);
                    let resolved =
                        Self::resolve_boundary_reason(pending.reason, format_diff, comparison);
                    if !matches!(resolved, SplitReason::Discontinuity) {
                        info!(
                            stream = %self.context.name,
                            ?resolved,
                            "Resolved fMP4 boundary"
                        );
                    }

                    output(HlsData::end_marker_with_reason(resolved))?;
                    if let Some(init) = pending_init_data.or_else(|| self.deferred_init.take()) {
                        output(HlsData::M4sData(M4sData::InitSegment(init)))?;
                    }
                    self.last_fmp4_timing = new_timing;
                    self.last_ts_end_secs = None;
                    self.has_media_in_file = true;
                    output(HlsData::M4sData(M4sData::Segment(segment)))?;
                    return Ok(());
                }

                if let Some(init) = self.deferred_init.take() {
                    output(HlsData::M4sData(M4sData::InitSegment(init)))?;
                }
                let probed = self
                    .last_init_timing
                    .as_ref()
                    .map(|t| t.probe_segment(&segment.data))
                    .filter(|t| !t.is_empty());
                self.last_fmp4_timing = probed;
                self.last_ts_end_secs = None;
                self.has_media_in_file = true;
                output(HlsData::M4sData(M4sData::Segment(segment)))?;
                Ok(())
            }
            HlsData::TsData(segment) => {
                self.deferred_init = None;
                if let Some(pending) = self.pending_boundary.take() {
                    let (format_diff, ts_timing) = self.handle_ts_segment(&segment, true);
                    let comparison =
                        Self::compare_ts_timing(self.last_ts_end_secs, ts_timing.map(|(s, _)| s));
                    let resolved =
                        Self::resolve_boundary_reason(pending.reason, format_diff, comparison);
                    if !matches!(resolved, SplitReason::Discontinuity) {
                        info!(
                            stream = %self.context.name,
                            ?resolved,
                            "Resolved TS boundary"
                        );
                    }
                    output(HlsData::end_marker_with_reason(resolved))?;
                    self.last_ts_end_secs = ts_timing.map(|(_, end)| end);
                    self.last_fmp4_timing = None;
                    self.has_media_in_file = true;
                    output(HlsData::TsData(segment))?;
                    return Ok(());
                }

                let (split_reason, ts_timing) = self.handle_ts_segment(&segment, false);
                if let Some(reason) = split_reason {
                    debug!(
                        stream = %self.context.name,
                        "Emitting end marker for segment split"
                    );
                    output(HlsData::end_marker_with_reason(reason))?;
                }
                self.last_ts_end_secs = ts_timing.map(|(_, end)| end);
                self.last_fmp4_timing = None;
                self.has_media_in_file = true;
                output(HlsData::TsData(segment))?;
                Ok(())
            }
        }
    }

    fn finish(
        &mut self,
        _context: &Arc<StreamerContext>,
        output: &mut dyn FnMut(HlsData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        self.flush_pending_boundary(false, output)?;
        self.reset_all();
        Ok(())
    }

    fn name(&self) -> &'static str {
        "SegmentSplitter"
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use hls::MediaSegment;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::test_support::{INIT, MEDIA0, OTHER_INIT, OTHER_MEDIA, init, media};

    fn psi_packet(pid: u16, mut section: Vec<u8>) -> Vec<u8> {
        section.extend_from_slice(&ts::mpeg2_crc32(&section).to_be_bytes());
        let mut packet = vec![0xff; 188];
        packet[..5].copy_from_slice(&[0x47, 0x40 | (pid >> 8) as u8, pid as u8, 0x10, 0]);
        packet[5..5 + section.len()].copy_from_slice(&section);
        packet
    }

    // PSI-only inputs exercise metadata comparison without pretending to carry
    // decodable video. PMT, video and audio use distinct PIDs and valid CRCs.
    fn tables(video: u8, audio: u8, program: u16) -> Vec<u8> {
        let [hi, lo] = program.to_be_bytes();
        [
            psi_packet(0, vec![0, 0xb0, 13, 0, 1, 0xc1, 0, 0, hi, lo, 0xf0, 0]),
            psi_packet(
                0x1000,
                vec![
                    2, 0xb0, 23, hi, lo, 0xc1, 0, 0, 0xe1, 0, 0xf0, 0, video, 0xe1, 0, 0xf0, 0,
                    audio, 0xe1, 1, 0xf0, 0,
                ],
            ),
        ]
        .concat()
    }

    fn ts(data: Vec<u8>) -> HlsData {
        HlsData::TsData(
            hls::TsSegmentData::new(MediaSegment::empty(), data.into())
                .with_crc_validation(true)
                .with_strict_continuity(true),
        )
    }

    fn hevc(width: u32) -> HlsData {
        let bytes: &[u8] = match width {
            640 => include_bytes!("../../../hls/tests/fixtures/hevc-640x352.ts"),
            1280 => include_bytes!("../../../hls/tests/fixtures/hevc-1280x720.ts"),
            _ => panic!("unknown fixture"),
        };
        ts(bytes.to_vec())
    }

    fn video(width: u32, random_access: bool) -> HlsData {
        let bytes: &[u8] = match width {
            640 => include_bytes!("../../../hls/tests/fixtures/avc-640x352.ts"),
            1280 => include_bytes!("../../../hls/tests/fixtures/avc-1280x720.ts"),
            _ => panic!("unknown fixture"),
        };
        let mut data = bytes.to_vec();
        if !random_access {
            for packet in data.as_chunks_mut::<188>().0 {
                if packet[3] & 0x20 != 0 && packet[4] > 0 {
                    packet[5] &= !0x40;
                }
            }
        }
        ts(data)
    }

    /// Build a synthetic fMP4 media segment with a single video track (`track_id = 1`,
    /// matching `INIT`/`OTHER_INIT`) at an explicit `tfdt` (90 kHz or init's timescale).
    fn m4s_at_tfdt(track_id: u32, tfdt: u64, duration_ticks: u32) -> HlsData {
        use mp4::test_support::make_box;
        let fullbox = |ver: u8, flags: u32, payload: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(4 + payload.len());
            out.extend_from_slice(&((u32::from(ver) << 24) | (flags & 0x00ff_ffff)).to_be_bytes());
            out.extend_from_slice(payload);
            out
        };
        let tfhd = make_box(
            b"tfhd",
            &fullbox(
                0,
                0x000008,
                &[track_id.to_be_bytes(), duration_ticks.to_be_bytes()].concat(),
            ),
        );
        let tfdt_box = make_box(b"tfdt", &fullbox(1, 0, &tfdt.to_be_bytes()));
        let trun = make_box(b"trun", &fullbox(0, 0, &1u32.to_be_bytes()));
        let mut traf = tfhd;
        traf.extend(tfdt_box);
        traf.extend(trun);
        let mut moof = make_box(b"moof", &make_box(b"traf", &traf));
        moof.extend(make_box(b"mdat", &[1, 2, 3, 4]));
        HlsData::mp4_segment(MediaSegment::empty(), Bytes::from(moof))
    }

    fn process(items: Vec<HlsData>) -> Vec<HlsData> {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = SegmentSplitOperator::new(context.clone());
        let mut out = Vec::new();
        for item in items {
            operator
                .process(&context, item, &mut |item| {
                    out.push(item);
                    Ok(())
                })
                .unwrap();
        }
        operator
            .finish(&context, &mut |item| {
                out.push(item);
                Ok(())
            })
            .unwrap();
        out
    }

    #[test]
    fn codec_changes_report_the_changed_codec_and_preserve_media() {
        for (video, audio) in [(0x24, 0x0f), (0x1b, 0x81)] {
            let before = tables(0x1b, 0x0f, 1);
            let after = tables(video, audio, 1);
            let out = process(vec![ts(before.clone()), ts(after.clone())]);
            assert_eq!(out.len(), 3);
            assert_eq!(out[0].as_ref(), before);
            assert_eq!(out[2].as_ref(), after);
            match &out[1] {
                HlsData::EndMarker(Some(SplitReason::VideoCodecChange { from, to }))
                    if video == 0x24 =>
                {
                    assert_eq!((&*from.codec, &*to.codec), ("H264", "H265"));
                }
                HlsData::EndMarker(Some(SplitReason::AudioCodecChange { from, to }))
                    if audio == 0x81 =>
                {
                    assert_eq!((&*from.codec, &*to.codec), ("AdtsAac", "Ac3"));
                }
                other => panic!("unexpected boundary: {other:?}"),
            }
        }
    }

    #[test]
    fn program_change_splits_once() {
        let out = process(vec![
            ts(tables(0x1b, 0x0f, 1)),
            ts(tables(0x1b, 0x0f, 2)),
            ts(tables(0x1b, 0x0f, 2)),
        ]);
        assert_eq!(out.len(), 4);
        assert!(
            matches!(&out[1], HlsData::EndMarker(Some(SplitReason::StreamStructureChange { description })) if description == "program number changed: 1 -> 2")
        );
        assert!(out[2..].iter().all(HlsData::is_ts));
    }

    #[test]
    fn resolution_change_updates_the_baseline_without_an_extra_split() {
        // Include an intervening segment without RAI: it must not erase the
        // baseline, and repeated 720p segments must not create extra files.
        let inputs = vec![
            video(640, true),
            video(1280, true),
            video(1280, false),
            video(1280, true),
            video(640, true),
        ];
        let expected_media: Vec<Bytes> = inputs
            .iter()
            .map(|item| item.data().unwrap().clone())
            .collect();
        let out = process(inputs);
        let reasons: Vec<_> = out
            .iter()
            .filter_map(|item| match item {
                HlsData::EndMarker(Some(SplitReason::ResolutionChange { from, to })) => {
                    Some((*from, *to))
                }
                _ => None,
            })
            .collect();
        assert_eq!(out.len(), 7);
        assert_eq!(
            reasons,
            [((640, 352), (1280, 720)), ((1280, 720), (640, 352))]
        );
        assert_eq!(
            out.iter()
                .filter_map(HlsData::data)
                .cloned()
                .collect::<Vec<_>>(),
            expected_media
        );
    }

    #[test]
    fn late_sps_establishes_a_baseline_and_splits_once_on_change() {
        for (codec, first, next) in [
            (0x24, hevc(640), hevc(1280)),
            (0x1b, video(640, true), video(1280, true)),
        ] {
            // Exceed the former 50-segment budget. There is no discontinuity
            // to reset it before the first two SPS-bearing segments.
            let mut input: Vec<_> = (0..64).map(|_| ts(tables(codec, 0x0f, 1))).collect();
            let prefix_len = input.len();
            input.extend([first, next.clone(), next]);
            let out = process(input);
            assert_eq!(out.len(), prefix_len + 4, "stream type {codec:#x}");
            assert!(matches!(
                out[prefix_len + 1],
                HlsData::EndMarker(Some(SplitReason::ResolutionChange {
                    from: (640, 352),
                    to: (1280, 720)
                }))
            ));
        }
    }

    #[test]
    fn codec_switch_without_sps_does_not_split_again_when_resolution_arrives() {
        let out = process(vec![
            video(640, true),
            ts(tables(0x24, 0x0f, 1)),
            hevc(1280),
            hevc(640),
        ]);
        assert_eq!(out.len(), 6);
        assert!(matches!(
            out[1],
            HlsData::EndMarker(Some(SplitReason::VideoCodecChange { .. }))
        ));
        assert!(matches!(
            out[4],
            HlsData::EndMarker(Some(SplitReason::ResolutionChange {
                from: (1280, 720),
                to: (640, 352)
            }))
        ));
    }

    #[test]
    fn resolution_without_random_access_does_not_advance_the_baseline() {
        let out = process(vec![
            video(640, true),
            video(1280, false),
            video(1280, true),
        ]);
        assert_eq!(out.len(), 4);
        assert!(out[..2].iter().all(HlsData::is_ts));
        assert!(matches!(
            out[2],
            HlsData::EndMarker(Some(SplitReason::ResolutionChange {
                from: (640, 352),
                to: (1280, 720)
            }))
        ));
    }

    #[test]
    fn incomplete_psi_does_not_replace_the_last_program_layout() {
        let full = tables(0x1b, 0x0f, 1);
        let out = process(vec![ts(full.clone()), ts(full[..188].to_vec()), ts(full)]);
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(HlsData::is_ts));
    }

    #[test]
    fn init_changes_split_before_the_new_header() {
        let out = process(vec![
            init(INIT),
            init(INIT),
            init(OTHER_INIT),
            init(OTHER_INIT),
        ]);
        assert_eq!(out.len(), 5);
        assert!(matches!(
            &out[2],
            HlsData::EndMarker(Some(SplitReason::ResolutionChange { from, to })) if from != to
        ));
        assert_eq!(out[3].as_ref(), OTHER_INIT);
        assert_eq!(out[4].as_ref(), OTHER_INIT);
    }

    #[test]
    fn resolves_fmp4_boundaries_from_format_and_timing() {
        let timescale_of = |init_bytes: &'static [u8]| -> u128 {
            let timing = InitTiming::from_init(&Bytes::from_static(init_bytes)).unwrap();
            let probe = timing.probe_segment(m4s_at_tfdt(1, 1000, 1000).data().unwrap());
            1_000_000_000_000u128 / probe.video.expect("video track").start_ns
        };
        let init_timing = InitTiming::from_init(&Bytes::from_static(INIT)).unwrap();
        let seg0_end_ns = init_timing
            .probe_segment(&Bytes::from_static(MEDIA0))
            .video
            .expect("video timing")
            .end_ns;
        let ticks_per_sec = timescale_of(INIT);
        let other_ticks = timescale_of(OTHER_INIT);

        // 1. Continuous HLS discontinuity (+150 ms GOP offset) promotes to ResolutionChange.
        let cont_tfdt = ((seg0_end_ns + 150_000_000) * other_ticks / 1_000_000_000) as u64;
        let cont = process(vec![
            init(INIT),
            media(MEDIA0),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            init(OTHER_INIT),
            m4s_at_tfdt(1, cont_tfdt, other_ticks as u32),
        ]);
        assert_eq!(cont.len(), 5);
        assert!(matches!(
            &cont[2],
            HlsData::EndMarker(Some(SplitReason::ResolutionChange { from, to })) if from != to
        ));
        assert_eq!(cont[3].as_ref(), OTHER_INIT);

        // 2. Continuous DASH StreamStructureChange promotes to ResolutionChange.
        let exact_tfdt = (seg0_end_ns * other_ticks / 1_000_000_000) as u64;
        let dash = process(vec![
            init(INIT),
            media(MEDIA0),
            HlsData::end_marker_with_reason(SplitReason::StreamStructureChange {
                description: "DASH representation changed".to_string(),
            }),
            init(OTHER_INIT),
            m4s_at_tfdt(1, exact_tfdt, other_ticks as u32),
        ]);
        assert_eq!(dash.len(), 5);
        assert!(matches!(
            &dash[2],
            HlsData::EndMarker(Some(SplitReason::ResolutionChange { from, to })) if from != to
        ));

        // 3. Timestamp reset (60 s -> 0 s) keeps Discontinuity with reset + resolution details.
        let reset = process(vec![
            init(INIT),
            m4s_at_tfdt(1, (59 * ticks_per_sec) as u64, ticks_per_sec as u32),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            init(OTHER_INIT),
            media(OTHER_MEDIA),
        ]);
        assert_eq!(reset.len(), 5);
        match &reset[2] {
            HlsData::EndMarker(Some(SplitReason::DiscontinuityWithDetails(details))) => {
                assert!(details.timestamp_reset);
                assert!(details.timestamp_delta_ms.is_some_and(|d| d < -50_000));
                assert!(matches!(
                    details.format_change,
                    Some(DiscontinuityChange::Resolution { from, to }) if from != to
                ));
            }
            other => panic!("expected DiscontinuityWithDetails, got {other:?}"),
        }

        // 4. Forward CDN drop (20 s -> 24 s) keeps Discontinuity with +4000 ms delta + resolution.
        let drop = process(vec![
            init(INIT),
            m4s_at_tfdt(1, (19 * ticks_per_sec) as u64, ticks_per_sec as u32),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            init(OTHER_INIT),
            m4s_at_tfdt(1, (24 * other_ticks) as u64, other_ticks as u32),
        ]);
        assert_eq!(drop.len(), 5);
        match &drop[2] {
            HlsData::EndMarker(Some(SplitReason::DiscontinuityWithDetails(details))) => {
                assert!(!details.timestamp_reset);
                assert_eq!(details.timestamp_delta_ms, Some(4_000));
                assert!(matches!(
                    details.format_change,
                    Some(DiscontinuityChange::Resolution { .. })
                ));
            }
            other => panic!("expected DiscontinuityWithDetails, got {other:?}"),
        }

        // 5. Signature-only avcC PPS change (same codec, profile, level, and
        // resolution) must not promote a continuous discontinuity into a
        // VideoCodecChange.
        let mut pps_tweaked = INIT.to_vec();
        let avcc_pos = pps_tweaked
            .windows(4)
            .position(|w| w == b"avcC")
            .expect("avcC box in INIT");
        let avcc_size = u32::from_be_bytes(
            pps_tweaked[avcc_pos - 4..avcc_pos]
                .try_into()
                .expect("avcC size"),
        ) as usize;
        pps_tweaked[avcc_pos - 4 + avcc_size - 1] ^= 0x01;
        let same_scale_tfdt = (seg0_end_ns * ticks_per_sec / 1_000_000_000) as u64;
        let sig_only = process(vec![
            init(INIT),
            media(MEDIA0),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            HlsData::mp4_init(MediaSegment::empty(), Bytes::from(pps_tweaked)),
            m4s_at_tfdt(1, same_scale_tfdt, ticks_per_sec as u32),
        ]);
        assert_eq!(sig_only.len(), 5);
        assert!(matches!(
            &sig_only[2],
            HlsData::EndMarker(Some(SplitReason::Discontinuity))
        ));
    }

    #[test]
    fn same_map_discontinuity_preserves_init_baseline_for_later_map_rotation() {
        // Across a same-map discontinuity, mesio omits the unchanged init.
        // Keeping the init baseline ensures a subsequent map-only change still splits.
        let out = process(vec![
            init(INIT),
            media(MEDIA0),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            media(MEDIA0),
            init(OTHER_INIT),
            media(OTHER_MEDIA),
        ]);

        assert!(matches!(
            &out[2],
            HlsData::EndMarker(Some(
                SplitReason::Discontinuity | SplitReason::DiscontinuityWithDetails(_)
            ))
        ));
        assert!(matches!(
            &out[4],
            HlsData::EndMarker(Some(SplitReason::ResolutionChange { from, to })) if from != to
        ));
    }

    #[test]
    fn ts_discontinuity_with_resolution_change_preserves_baseline_and_reports_change() {
        // Both fixtures start near the same PTS, so the transition across an
        // explicit discontinuity is within TS continuity tolerance and promotes
        // to ResolutionChange (even when the post-discontinuity segment omits RAI).
        let out = process(vec![
            video(640, true),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            video(1280, false),
        ]);
        assert_eq!(out.len(), 3);
        assert!(matches!(
            &out[1],
            HlsData::EndMarker(Some(SplitReason::ResolutionChange {
                from: (640, 352),
                to: (1280, 720)
            }))
        ));
    }

    #[test]
    fn ts_discontinuity_with_uncomparable_first_segment_clears_stale_baselines() {
        let mut no_psi = vec![0xff; 188];
        no_psi[..4].copy_from_slice(&[0x47, 0x01, 0x00, 0x10]);

        // 1. First post-boundary segment has no PSI; the following 1280x720
        // segment must establish the new baseline instead of cutting a second
        // time against the stale pre-boundary 640x352 baseline.
        let out = process(vec![
            video(640, true),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            ts(no_psi),
            video(1280, true),
            video(640, true),
        ]);
        assert_eq!(out.len(), 6);
        assert!(matches!(
            &out[1],
            HlsData::EndMarker(Some(SplitReason::Discontinuity))
        ));
        assert!(out[2].is_ts());
        assert!(out[3].is_ts());
        assert!(matches!(
            &out[4],
            HlsData::EndMarker(Some(SplitReason::ResolutionChange {
                from: (1280, 720),
                to: (640, 352),
            }))
        ));

        // 2. First post-boundary segment has PSI/PMT but no SPS; clearing
        // last_resolution lets a non-RAI 1280x720 segment establish the new baseline instead of keeping the
        // stale 640x352 baseline.
        let psi_no_sps = process(vec![
            video(640, true),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            ts(tables(0x1b, 0x0f, 1)),
            video(1280, false),
            video(640, true),
        ]);
        assert_eq!(psi_no_sps.len(), 6);
        assert!(matches!(
            &psi_no_sps[1],
            HlsData::EndMarker(Some(SplitReason::Discontinuity))
        ));
        assert!(psi_no_sps[2].is_ts());
        assert!(psi_no_sps[3].is_ts());
        assert!(matches!(
            &psi_no_sps[4],
            HlsData::EndMarker(Some(SplitReason::ResolutionChange {
                from: (1280, 720),
                to: (640, 352),
            }))
        ));
    }

    #[test]
    fn deferred_post_boundary_init_handles_eof_media_and_superseding_init() {
        // 1. Stream ends before any post-boundary media: drop orphaned init.
        let eof = process(vec![
            init(INIT),
            media(MEDIA0),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            init(OTHER_INIT),
            HlsData::end_marker_with_reason(SplitReason::EndOfStream),
        ]);
        assert_eq!(eof.len(), 4);
        assert!(matches!(
            eof[2],
            HlsData::EndMarker(Some(SplitReason::Discontinuity))
        ));
        assert!(matches!(
            eof[3],
            HlsData::EndMarker(Some(SplitReason::EndOfStream))
        ));

        // 2. Back-to-back discontinuities followed by media emit the committed
        // post-boundary init right before its fragments.
        let out = process(vec![
            init(INIT),
            media(MEDIA0),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            init(OTHER_INIT),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            media(OTHER_MEDIA),
        ]);
        assert_eq!(out.len(), 6);
        assert!(matches!(
            out[2],
            HlsData::EndMarker(Some(SplitReason::Discontinuity))
        ));
        assert!(matches!(
            out[3],
            HlsData::EndMarker(Some(SplitReason::Discontinuity))
        ));
        assert_eq!(out[4].as_ref(), OTHER_INIT);
        assert_eq!(out[5].as_ref(), OTHER_MEDIA);

        // 3. A newer init arriving before media supersedes the deferred init
        // without emitting the unemitted header or a phantom split marker.
        let superseded = process(vec![
            init(INIT),
            media(MEDIA0),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            init(OTHER_INIT),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            init(INIT),
            media(MEDIA0),
        ]);
        assert_eq!(superseded.len(), 6);
        assert_eq!(superseded[4].as_ref(), INIT);
        assert_eq!(superseded[5].as_ref(), MEDIA0);
    }

    #[test]
    fn unprobed_intermediate_segments_clear_stale_timing_baselines() {
        // fMP4: an unprobed segment before a discontinuity clears the prior
        // 60s baseline so the boundary reports Unknown timing instead of a
        // stale delta or reset.
        let init_timing = InitTiming::from_init(&Bytes::from_static(INIT)).unwrap();
        let probe_1s = init_timing.probe_segment(m4s_at_tfdt(1, 1000, 1000).data().unwrap());
        let ticks_per_sec = 1_000_000_000_000u128 / probe_1s.video.expect("video").start_ns;

        let fmp4_out = process(vec![
            init(INIT),
            m4s_at_tfdt(1, (59 * ticks_per_sec) as u64, ticks_per_sec as u32),
            HlsData::mp4_segment(MediaSegment::empty(), Bytes::from_static(b"unprobed")),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            init(OTHER_INIT),
            media(OTHER_MEDIA),
        ]);
        match &fmp4_out[3] {
            HlsData::EndMarker(Some(SplitReason::DiscontinuityWithDetails(details))) => {
                assert_eq!(details.timestamp_delta_ms, None);
                assert!(!details.timestamp_reset);
                assert!(matches!(
                    details.format_change,
                    Some(DiscontinuityChange::Resolution { from, to }) if from != to
                ));
            }
            other => panic!("expected DiscontinuityWithDetails, got {other:?}"),
        }

        // TS: a continuation segment with no PSI/PCR/PTS clears the stale
        // baseline so a subsequent discontinuity cannot falsely promote based
        // on an earlier segment's timestamp.
        let mut no_psi = vec![0xff; 188];
        no_psi[..4].copy_from_slice(&[0x47, 0x01, 0x00, 0x10]);
        let ts_out = process(vec![
            video(640, true),
            ts(no_psi),
            HlsData::end_marker_with_reason(SplitReason::Discontinuity),
            video(1280, true),
        ]);
        match &ts_out[2] {
            HlsData::EndMarker(Some(SplitReason::DiscontinuityWithDetails(details))) => {
                assert_eq!(details.timestamp_delta_ms, None);
                assert!(!details.timestamp_reset);
                assert_eq!(
                    details.format_change,
                    Some(DiscontinuityChange::Resolution {
                        from: (640, 352),
                        to: (1280, 720),
                    })
                );
            }
            other => panic!("expected DiscontinuityWithDetails, got {other:?}"),
        }
    }

    #[test]
    fn extreme_tfdt_difference_does_not_panic_on_i64_min() {
        let huge_prev = TrackTimeSpan {
            start_ns: 0,
            end_ns: 10_000_000_000_000_000_000_000_000,
        };
        let modest_prev = TrackTimeSpan {
            start_ns: 0,
            end_ns: 10_000_000_000,
        };
        // Start >= RESET_NEXT_MAX_NS (2 s) so reset == false and delta_ms clamps to i64::MIN.
        let post_start = TrackTimeSpan {
            start_ns: 5_000_000_000,
            end_ns: 6_000_000_000,
        };
        let prev = SegmentTiming {
            video: Some(modest_prev),
            audio: Some(huge_prev),
        };
        let next = SegmentTiming {
            video: Some(post_start),
            audio: Some(post_start),
        };
        assert_eq!(
            SegmentSplitOperator::compare_fmp4_timing(Some(prev), Some(next)),
            TimingComparison::Discontinuous {
                delta_ms: i64::MIN,
                reset: false,
            }
        );
    }
}
