use flv::{
    audio::{AudioCodec, AudioFourCC, SoundFormat},
    header::FlvHeader,
    resolution::Resolution,
    tag::FlvTag,
    video::{VideoCodec, VideoCodecId},
};

use std::fmt;
use tracing::{debug, trace};

use crate::operators::MIN_INTERVAL_BETWEEN_KEYFRAMES_MS;
use crate::utils::{FLV_HEADER_SIZE, FLV_PREVIOUS_TAG_SIZE};

const MAX_VIDEO_FRAME_STEP_MS: u32 = 250;
const MAX_AUDIO_FRAME_STEP_MS: u32 = 200;
const INITIAL_VIDEO_PTS_WINDOW: u32 = 16;
/// Maximum plausible video composition time offset `|pts - dts|` (ms).
/// Legitimate B-frame reordering and Open-GOP RASL offsets stay well under a
/// few seconds; larger outliers (such as SI24-clamped `-8_388_608 ms`) are
/// corrupt upstream timestamps and must not skew segment duration metadata.
const MAX_PLAUSIBLE_CTS_MS: u32 = 10_000;

/// Fixed-capacity ring buffer of recent valid inter-frame timestamp steps (ms).
#[derive(Debug, Clone, Default)]
struct RecentFrameSteps {
    samples: [u32; 8],
    len: u8,
    cursor: u8,
}

impl RecentFrameSteps {
    fn record(&mut self, delta_ms: u32, max_step_ms: u32) {
        if delta_ms == 0 || delta_ms > max_step_ms {
            return;
        }
        let idx = self.cursor as usize;
        self.samples[idx] = delta_ms;
        self.cursor = (self.cursor + 1) % (self.samples.len() as u8);
        if (self.len as usize) < self.samples.len() {
            self.len += 1;
        }
    }

    fn average_ms(&self) -> Option<f64> {
        if self.len == 0 {
            return None;
        }
        let sum: u64 = self.samples[..self.len as usize]
            .iter()
            .map(|&v| u64::from(v))
            .sum();
        Some(sum as f64 / f64::from(self.len))
    }
}

/// Per-media-frame timing state tracked by [`FlvAnalyzer`] (excluding sequence
/// headers and end-of-sequence markers) so segment durations include the final
/// frame's span and align with demuxer `start_time` baselines.
#[derive(Debug, Clone, Default)]
struct MediaTiming {
    video_media_frames: u32,
    first_media_video_dts: Option<u32>,
    last_media_video_dts: Option<u32>,
    min_initial_video_pts: Option<i64>,
    max_video_pts: Option<i64>,
    has_positive_cts: bool,
    video_steps: RecentFrameSteps,

    audio_media_frames: u32,
    first_media_audio_dts: Option<u32>,
    last_media_audio_dts: Option<u32>,
    audio_steps: RecentFrameSteps,
}

/// Error type for FLV analysis operations
#[derive(Debug, thiserror::Error)]
pub enum AnalyzerError {
    #[error("Header already analyzed")]
    HeaderAlreadyAnalyzed,
    #[error("Header not analyzed")]
    HeaderNotAnalyzed,
    #[error("Unsupported FLV version: {0}")]
    UnsupportedVersion(u8),
    #[error("Unknown tag type: {0}")]
    UnknownTagType(u8),
    #[error("Invalid audio configuration")]
    InvalidAudioConfig,
    #[error("Invalid video configuration")]
    InvalidVideoConfig,
}

// Stats structure to hold all the metrics
#[derive(Debug, Clone)]
pub struct Keyframe {
    pub timestamp_s: f64,
    pub file_position: u64,
}

#[derive(Debug, Clone, Default)]
pub struct VideoStats {
    pub video_codec: Option<VideoCodec>,
    pub video_tag_count: u32,
    pub video_tags_size: u64,
    pub video_data_size: u64,
    pub video_frame_rate: f32,
    pub video_data_rate: f32,
    pub last_video_timestamp: u32,
    pub first_video_timestamp: Option<u32>,
    pub first_keyframe_timestamp: Option<u32>,
    pub resolution: Option<Resolution>,
    pub last_keyframe_timestamp: u32,
    pub last_keyframe_position: u64,
    pub keyframes: Vec<Keyframe>,
}

impl VideoStats {
    pub fn calculate_frame_rate(&self) -> f32 {
        self.calculate_rate(
            self.video_tag_count as f32 * 1000.0,
            self.last_video_timestamp,
            self.first_video_timestamp,
        )
    }

    pub fn calculate_video_bitrate(&self) -> f32 {
        self.calculate_rate(
            (self.video_data_size * 8) as f32,
            self.last_video_timestamp,
            self.first_video_timestamp,
        )
    }

    fn calculate_rate(&self, value: f32, last_timestamp: u32, first_timestamp: Option<u32>) -> f32 {
        if value == 0.0 {
            return 0.0;
        }

        let duration_in_ms = last_timestamp.saturating_sub(first_timestamp.unwrap_or(0));
        if duration_in_ms == 0 {
            return 0.0;
        }

        value / duration_in_ms as f32
    }
}
#[derive(Debug, Clone)]
pub struct FlvStats {
    pub file_size: u64,
    /// Media duration in seconds with millisecond precision; see
    /// [`FlvStats::calculate_duration`].
    pub duration: f64,
    pub has_video: bool,
    pub has_audio: bool,
    pub video_stats: Option<VideoStats>,
    pub audio_codec: Option<AudioCodec>,

    pub tag_count: u32,
    pub audio_tag_count: u32,
    pub script_tag_count: u32,

    pub tags_size: u64,
    pub audio_tags_size: u64,

    pub audio_data_size: u64,

    pub audio_data_rate: f32,
    pub audio_stereo: bool,
    pub audio_sample_rate: f32,
    pub audio_sample_size: u32,

    pub last_timestamp: u32,
    pub last_audio_timestamp: u32,

    pub first_audio_timestamp: Option<u32>,
}

impl Default for FlvStats {
    fn default() -> Self {
        Self {
            file_size: 0,
            duration: 0.0,
            has_video: false,
            has_audio: false,
            video_stats: None,
            audio_codec: None,
            tag_count: 0,
            audio_tag_count: 0,
            script_tag_count: 0,
            tags_size: 0,
            audio_tags_size: 0,
            audio_data_size: 0,
            last_timestamp: 0,
            last_audio_timestamp: 0,
            audio_stereo: true,
            audio_sample_rate: 0.0,
            audio_sample_size: 0,
            first_audio_timestamp: None,
            audio_data_rate: 0.0,
        }
    }
}

impl FlvStats {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn calculate_audio_bitrate(&self) -> f32 {
        self.calculate_rate(
            (self.audio_data_size * 8) as f32,
            self.last_audio_timestamp,
            self.first_audio_timestamp,
        )
    }

    fn calculate_rate(&self, value: f32, last_timestamp: u32, first_timestamp: Option<u32>) -> f32 {
        if value == 0.0 {
            return 0.0;
        }

        let duration_in_ms = last_timestamp.saturating_sub(first_timestamp.unwrap_or(0));
        if duration_in_ms == 0 {
            return 0.0;
        }

        value / duration_in_ms as f32
    }

    /// Calculates the raw tag-timestamp span of the FLV file in seconds.
    ///
    /// Prefer [`FlvAnalyzer::calculate_duration`] when analyzer frame-cadence
    /// state is available so the final frame's span and positive-CTS
    /// `start_time` baseline are included.
    ///
    /// Returns the duration in seconds, keeping the millisecond precision of the
    /// FLV timestamps (an 8323 ms span is 8.323).
    pub fn calculate_duration(&self) -> f64 {
        let first_video_timestamp = self
            .video_stats
            .as_ref()
            .and_then(|vs| vs.first_video_timestamp);

        // Determine the earliest timestamp from available media streams
        let first_timestamp = match (first_video_timestamp, self.first_audio_timestamp) {
            (Some(video), Some(audio)) => video.min(audio), // Both available: use earliest
            (Some(video), None) => video,                   // Only video available
            (None, Some(audio)) => audio,                   // Only audio available
            (None, None) => 0,                              // No media timestamps available
        };

        // Determine the latest timestamp based on which media types are present
        let last_video_timestamp = self.video_stats.as_ref().map(|vs| vs.last_video_timestamp);
        let last_timestamp = match (self.has_video, self.has_audio) {
            (true, true) => last_video_timestamp.map_or(self.last_audio_timestamp, |video| {
                video.max(self.last_audio_timestamp)
            }), // Both: use latest
            (true, false) => last_video_timestamp.unwrap_or(self.last_timestamp), // Video only
            (false, true) => self.last_audio_timestamp,                           // Audio only
            (false, false) => self.last_timestamp, // Fallback to general timestamp
        };

        // Timestamps are in milliseconds; every u32 is exact in an f64.
        f64::from(last_timestamp.saturating_sub(first_timestamp)) / 1000.0
    }

    pub fn is_valid(&self) -> bool {
        self.file_size > 0 && (self.has_video || self.has_audio)
    }

    pub fn has_consistent_timestamps(&self) -> bool {
        let video_consistent = if let Some(video_stats) = self
            .video_stats
            .as_ref()
            .and_then(|vs| vs.first_keyframe_timestamp)
        {
            self.video_stats
                .as_ref()
                .is_none_or(|vs| vs.last_video_timestamp >= video_stats)
        } else {
            true // No video or no keyframes
        };

        let audio_consistent = if let Some(first) = self.first_audio_timestamp {
            self.last_audio_timestamp >= first
        } else {
            true // No audio
        };

        video_consistent && audio_consistent
    }
}

impl fmt::Display for FlvStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "FLV Statistics:")?;
        self.fmt_file_info(f)?;
        self.fmt_media_info(f)?;
        self.fmt_tag_info(f)?;
        self.fmt_size_info(f)?;
        self.fmt_timestamp_info(f)?;
        self.fmt_keyframe_info(f)?;
        Ok(())
    }
}

impl FlvStats {
    fn fmt_file_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "  File size: {} bytes", self.file_size)?;
        writeln!(f, "  Duration: {}s", self.duration)
    }

    fn fmt_media_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "  Media:")?;
        writeln!(f, "    Has video: {}", self.has_video)?;
        if let Some(video_stats) = &self.video_stats {
            writeln!(
                f,
                "    Video codec: {:?}",
                video_stats
                    .video_codec
                    .unwrap_or(VideoCodec::Legacy(VideoCodecId::Avc))
            )?;
            if let Some(resolution) = &video_stats.resolution {
                writeln!(
                    f,
                    "    Resolution: {}x{}",
                    resolution.width, resolution.height
                )?;
            }
            writeln!(f, "    Frame rate: {:.2} fps", video_stats.video_frame_rate)?;
            writeln!(
                f,
                "    Video data rate: {:.2} kbps",
                video_stats.video_data_rate
            )?;
        }

        writeln!(f, "    Has audio: {}", self.has_audio)?;
        if self.has_audio {
            writeln!(
                f,
                "    Audio codec: {:?}",
                self.audio_codec
                    .unwrap_or(AudioCodec::Legacy(SoundFormat::Aac))
            )?;
            if self.audio_sample_rate.is_finite() && self.audio_sample_rate > 0.0 {
                writeln!(f, "    Sample rate: {:.0} Hz", self.audio_sample_rate)?;
            } else {
                writeln!(f, "    Sample rate: unknown")?;
            }
            if self.audio_sample_size > 0 {
                writeln!(f, "    Sample size: {} bits", self.audio_sample_size)?;
            } else {
                writeln!(f, "    Sample size: unknown")?;
            }
            writeln!(f, "    Stereo: {}", self.audio_stereo)?;
            writeln!(f, "    Audio data rate: {:.2} kbps", self.audio_data_rate)?;
        }
        Ok(())
    }

    fn fmt_tag_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "  Tags:")?;
        writeln!(f, "    Total tags: {}", self.tag_count)?;
        writeln!(f, "    Audio tags: {}", self.audio_tag_count)?;
        if let Some(video_stats) = &self.video_stats {
            writeln!(f, "    Video tags: {}", video_stats.video_tag_count)?;
        }
        writeln!(f, "    Script tags: {}", self.script_tag_count)?;
        Ok(())
    }

    fn fmt_size_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "  Sizes:")?;
        writeln!(f, "    Tags size: {} bytes", self.tags_size)?;
        writeln!(f, "    Audio tags size: {} bytes", self.audio_tags_size)?;
        if let Some(video_stats) = &self.video_stats {
            writeln!(
                f,
                "    Video tags size: {} bytes",
                video_stats.video_tags_size
            )?;
        }
        writeln!(f, "    Audio data size: {} bytes", self.audio_data_size)?;
        if let Some(video_stats) = &self.video_stats {
            writeln!(
                f,
                "    Video data size: {} bytes",
                video_stats.video_data_size
            )?;
        }
        Ok(())
    }

    fn fmt_timestamp_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "  Timestamps:")?;
        writeln!(f, "    Last timestamp: {}ms", self.last_timestamp)?;
        writeln!(
            f,
            "    Last audio timestamp: {}ms",
            self.last_audio_timestamp
        )?;
        if let Some(video_stats) = &self.video_stats {
            writeln!(
                f,
                "    Last video timestamp: {}ms",
                video_stats.last_video_timestamp
            )?;
        }
        Ok(())
    }

    fn fmt_keyframe_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(video_stats) = &self.video_stats {
            // Compress keyframes information
            let keyframe_count = video_stats.keyframes.len();
            if keyframe_count > 0 {
                writeln!(f, "  Keyframes: {keyframe_count}")?;

                // Show first keyframe
                if keyframe_count > 0 {
                    let first = &video_stats.keyframes[0];
                    writeln!(
                        f,
                        "    First: {:.2}s @ position {}",
                        first.timestamp_s, first.file_position
                    )?;
                }

                // Show last keyframe
                if keyframe_count > 1 {
                    let last = &video_stats.keyframes[keyframe_count - 1];
                    writeln!(
                        f,
                        "    Last: {:.2}s @ position {}",
                        last.timestamp_s, last.file_position
                    )?;
                }

                // Show distribution info if there are many keyframes
                if keyframe_count > 5 {
                    // Calculate average keyframe interval
                    let mut intervals = Vec::with_capacity(keyframe_count - 1);
                    for i in 1..keyframe_count {
                        intervals.push(
                            video_stats.keyframes[i].timestamp_s
                                - video_stats.keyframes[i - 1].timestamp_s,
                        );
                    }

                    // Calculate statistics
                    let avg_interval = intervals.iter().sum::<f64>() / intervals.len() as f64;

                    // Find min and max intervals
                    let mut min_interval = f64::MAX;
                    let mut max_interval = f64::MIN;

                    for interval in &intervals {
                        min_interval = min_interval.min(*interval);
                        max_interval = max_interval.max(*interval);
                    }

                    writeln!(
                        f,
                        "    Keyframe intervals: {avg_interval:.2}s avg, {min_interval:.2}s min, {max_interval:.2}s max"
                    )?;
                } else if keyframe_count > 2 {
                    // For a small number of keyframes, show them all
                    writeln!(f, "    All keyframes (time in seconds @ position):")?;
                    for (i, keyframe) in video_stats.keyframes.iter().enumerate() {
                        write!(
                            f,
                            "      {i}: {:.2}s @ {}",
                            keyframe.timestamp_s, keyframe.file_position
                        )?;
                        if i < keyframe_count - 1 {
                            writeln!(f)?;
                        }
                    }
                }
            } else {
                writeln!(f, "  No keyframes found")?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct FlvAnalyzer {
    pub stats: FlvStats,

    pub header_analyzed: bool,
    pub has_video_sequence_header: bool,
    pub has_audio_sequence_header: bool,

    timing: MediaTiming,
}

impl FlvAnalyzer {
    pub fn reset(&mut self) {
        self.stats.reset();
        self.header_analyzed = false;
        self.has_video_sequence_header = false;
        self.has_audio_sequence_header = false;
        self.timing = MediaTiming::default();
    }

    fn audio_frame_step_ms(&self) -> Option<f64> {
        let observed = self.timing.audio_steps.average_ms();
        let is_aac = matches!(
            self.stats.audio_codec,
            Some(AudioCodec::Legacy(SoundFormat::Aac) | AudioCodec::Enhanced(AudioFourCC::Aac))
        );
        if is_aac && self.stats.audio_sample_rate > 0.0 {
            let aac_1024 = 1_024_000.0 / f64::from(self.stats.audio_sample_rate);
            match observed {
                Some(obs) if (obs - aac_1024).abs() <= aac_1024 * 0.25 => return Some(aac_1024),
                None if self.timing.audio_media_frames == 1 => return Some(aac_1024),
                _ => {}
            }
        }
        observed
    }

    /// Calculates the segment duration in seconds with millisecond precision.
    ///
    /// For real media streams (at least one track with normal inter-frame
    /// spacing), includes the final frame's span and aligns the baseline to
    /// the segment's earliest presentation time (`min(video_start_pts,
    /// audio_start_pts)`). This matches the `start_time` that demuxers such as
    /// FFmpeg's `concat` subtract when joining consecutive segments, preventing
    /// timestamp overlap when video carries a positive composition time offset.
    ///
    /// For sparse/synthetic tag sequences without normal frame spacing, falls
    /// back to [`FlvStats::calculate_duration`].
    pub fn calculate_duration(&self) -> f64 {
        let v_step = self.timing.video_steps.average_ms();
        let a_step = self.audio_frame_step_ms();

        if v_step.is_none() && a_step.is_none() {
            return self.stats.calculate_duration();
        }

        let v_start_pts = self
            .timing
            .min_initial_video_pts
            .or_else(|| self.timing.first_media_video_dts.map(i64::from));
        let a_start_pts = self.timing.first_media_audio_dts.map(i64::from);
        let effective_start_ms = match (v_start_pts, a_start_pts) {
            (Some(v), Some(a)) => v.min(a),
            (Some(v), None) => v,
            (None, Some(a)) => a,
            (None, None) => 0,
        } as f64;

        let v_dts_end = self
            .timing
            .last_media_video_dts
            .map(|ts| f64::from(ts) + v_step.unwrap_or(0.0));
        let v_pts_end = self
            .timing
            .max_video_pts
            .map(|pts| pts as f64 + v_step.unwrap_or(0.0));
        let a_end = self
            .timing
            .last_media_audio_dts
            .map(|ts| f64::from(ts) + a_step.unwrap_or(0.0));

        let effective_end_ms = match (v_dts_end, a_end) {
            (Some(v_dts_end), Some(a_end)) => {
                let last_audio = self.timing.last_media_audio_dts.map_or(0.0, f64::from);
                if last_audio >= v_dts_end {
                    a_end
                } else if self.timing.has_positive_cts {
                    let capped_a_end = v_pts_end
                        .filter(|&pts_end| pts_end >= v_dts_end)
                        .map_or(a_end, |pts_end| a_end.min(pts_end));
                    v_dts_end.max(capped_a_end)
                } else {
                    v_dts_end
                }
            }
            (Some(v_dts_end), None) => v_pts_end.unwrap_or(v_dts_end),
            (None, Some(a_end)) => a_end,
            (None, None) => effective_start_ms,
        };

        (effective_end_ms - effective_start_ms).max(0.0).round() / 1000.0
    }

    pub fn analyze_header(&mut self, header: &FlvHeader) -> Result<(), AnalyzerError> {
        debug!("Analyzing FLV header: {:?}", header);
        if self.header_analyzed {
            return Err(AnalyzerError::HeaderAlreadyAnalyzed);
        }
        let version = header.version;
        if version != 1 {
            return Err(AnalyzerError::UnsupportedVersion(version));
        }

        // delay those stats to be set when a sequence header is found
        // self.stats.has_audio = header.has_audio;
        // self.stats.has_video = header.has_video;
        self.stats.file_size = (FLV_HEADER_SIZE + FLV_PREVIOUS_TAG_SIZE) as u64; // 9 bytes for header + 4 bytes for previous tag size
        self.header_analyzed = true;

        Ok(())
    }

    fn analyze_audio_tag(&mut self, tag: &FlvTag) {
        // Mark audio present as soon as we see any audio tag (sequence headers are not guaranteed).
        self.stats.has_audio = true;

        if tag.is_audio_sequence_header() {
            self.has_audio_sequence_header = true;

            if self.stats.audio_codec.is_none() {
                // AAC's legacy SoundRate/SoundType bits are placeholders; the
                // actual properties come from AudioSpecificConfig (FLV E.4.2.1).
                if let Ok(audio) = tag.decode_audio() {
                    self.stats.audio_sample_rate = audio.body.sample_rate();
                    self.stats.audio_sample_size = audio.body.sample_size();
                    self.stats.audio_stereo = audio.body.is_stereo();
                }
                // `get_audio_codec` resolves enhanced (ExHeader) tags to their
                // FourCC; `AudioTagUtils::sound_format` alone would record the
                // `SoundFormat::ExHeader` marker instead of the codec.
                self.stats.audio_codec = tag.get_audio_codec();
            }
        }

        // Record the first audio timestamp we encounter
        if self.stats.first_audio_timestamp.is_none() {
            self.stats.first_audio_timestamp = Some(tag.timestamp_ms);
        }

        if tag.classification().media {
            if self.timing.first_media_audio_dts.is_none() {
                self.timing.first_media_audio_dts = Some(tag.timestamp_ms);
            }
            if let Some(prev) = self.timing.last_media_audio_dts
                && tag.timestamp_ms > prev
            {
                self.timing
                    .audio_steps
                    .record(tag.timestamp_ms - prev, MAX_AUDIO_FRAME_STEP_MS);
            }
            self.timing.last_media_audio_dts = Some(tag.timestamp_ms);
            self.timing.audio_media_frames = self.timing.audio_media_frames.saturating_add(1);
        }

        let data_size = tag.data().len() as u64;
        self.stats.audio_tag_count += 1;
        self.stats.audio_tags_size +=
            data_size + flv::framing::TAG_HEADER_SIZE as u64 + FLV_PREVIOUS_TAG_SIZE as u64; // Tag header + PreviousTagSize
        self.stats.audio_data_size += data_size;
        self.stats.last_audio_timestamp = tag.timestamp_ms;
    }

    fn analyze_video_tag(&mut self, tag: &FlvTag) {
        // Mark video present as soon as we see any video tag (sequence headers are not guaranteed).
        self.stats.has_video = true;

        let timestamp = tag.timestamp_ms;
        let video_stats = self
            .stats
            .video_stats
            .get_or_insert_with(VideoStats::default);

        if video_stats.first_video_timestamp.is_none() {
            video_stats.first_video_timestamp = Some(timestamp);
        }

        if tag.is_video_sequence_header() {
            if video_stats.resolution.is_none() {
                if let Some(resolution) = tag.get_video_resolution() {
                    video_stats.resolution = Some(resolution);
                } else {
                    debug!(
                        ts_ms = tag.timestamp_ms,
                        len = tag.data().len(),
                        "Video sequence header present but resolution could not be parsed"
                    );
                }
            }

            if video_stats.video_codec.is_none() {
                if let Some(codec) = tag.get_video_codec() {
                    video_stats.video_codec = Some(codec);
                } else {
                    debug!(
                        ts_ms = tag.timestamp_ms,
                        len = tag.data().len(),
                        "Video sequence header present but codec id could not be parsed"
                    );
                }
            }

            self.has_video_sequence_header = true;
        } else if tag.is_key_frame_nalu() {
            let position = self.stats.file_size;

            // Respect the minimum interval between keyframes
            let add_keyframe = video_stats.keyframes.is_empty()
                || (timestamp.saturating_sub(video_stats.last_keyframe_timestamp)
                    >= MIN_INTERVAL_BETWEEN_KEYFRAMES_MS);
            trace!(
                "Analyzer: Checking keyframe. Current timestamp: {}, Last keyframe timestamp: {}, Condition: {}",
                timestamp,
                video_stats.last_keyframe_timestamp,
                timestamp.saturating_sub(video_stats.last_keyframe_timestamp)
                    >= MIN_INTERVAL_BETWEEN_KEYFRAMES_MS
            );
            if add_keyframe {
                // Store the position and timestamp for this keyframe
                video_stats.keyframes.push(Keyframe {
                    timestamp_s: timestamp as f64 / 1000.0,
                    file_position: position,
                });
                trace!(
                    "Analyzer: Adding keyframe. New count: {}",
                    video_stats.keyframes.len()
                );
                video_stats.last_keyframe_timestamp = timestamp;
                video_stats.last_keyframe_position = position;

                // Set first keyframe timestamp if not already set
                if video_stats.first_keyframe_timestamp.is_none() {
                    video_stats.first_keyframe_timestamp = Some(timestamp);
                }
            }
        }

        if tag.classification().media {
            if self.timing.first_media_video_dts.is_none() {
                self.timing.first_media_video_dts = Some(timestamp);
            }
            if let Some(prev) = self.timing.last_media_video_dts
                && timestamp > prev
            {
                self.timing
                    .video_steps
                    .record(timestamp - prev, MAX_VIDEO_FRAME_STEP_MS);
            }
            self.timing.last_media_video_dts = Some(timestamp);

            let cts = tag
                .video_composition_time_ms()
                .filter(|cts| cts.unsigned_abs() <= MAX_PLAUSIBLE_CTS_MS)
                .unwrap_or(0);
            if cts > 0 {
                self.timing.has_positive_cts = true;
            }
            let pts = i64::from(timestamp) + i64::from(cts);
            if self.timing.video_media_frames < INITIAL_VIDEO_PTS_WINDOW {
                self.timing.min_initial_video_pts = Some(
                    self.timing
                        .min_initial_video_pts
                        .map_or(pts, |min| min.min(pts)),
                );
            }
            self.timing.max_video_pts =
                Some(self.timing.max_video_pts.map_or(pts, |max| max.max(pts)));
            self.timing.video_media_frames = self.timing.video_media_frames.saturating_add(1);
        }

        let data_size = tag.data().len() as u64;
        video_stats.video_tag_count += 1;
        video_stats.video_tags_size +=
            data_size + flv::framing::TAG_HEADER_SIZE as u64 + FLV_PREVIOUS_TAG_SIZE as u64; // Tag header + PreviousTagSize
        video_stats.video_data_size += data_size;
        video_stats.last_video_timestamp = timestamp;
    }

    pub fn analyze_tag(&mut self, tag: &FlvTag) -> Result<(), AnalyzerError> {
        if tag.is_audio_tag() {
            self.analyze_audio_tag(tag);
        } else if tag.is_video_tag() {
            self.analyze_video_tag(tag);
        } else if tag.is_script_tag() {
            self.stats.script_tag_count += 1;
        } else {
            return Err(AnalyzerError::UnknownTagType(tag.tag_type().into()));
        }

        let data_size = tag.data().len() as u64;

        self.stats.tag_count += 1;
        self.stats.tags_size += data_size;
        // Tag header + tag body + previous tag size
        self.stats.file_size +=
            data_size + flv::framing::TAG_HEADER_SIZE as u64 + FLV_PREVIOUS_TAG_SIZE as u64;

        self.stats.last_timestamp = tag.timestamp_ms;

        Ok(())
    }

    pub fn build_stats(&mut self) -> Result<&FlvStats, AnalyzerError> {
        if !self.header_analyzed {
            return Err(AnalyzerError::HeaderNotAnalyzed);
        }

        if let Some(video_stats) = self.stats.video_stats.as_mut() {
            video_stats.video_data_rate = video_stats.calculate_video_bitrate();
            video_stats.video_frame_rate = video_stats.calculate_frame_rate();
        }

        if self.stats.has_audio {
            self.stats.audio_data_rate = self.stats.calculate_audio_bitrate();
        }

        // Use the more accurate duration calculation method
        self.stats.duration = self.calculate_duration();

        Ok(&self.stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use flv::header::FlvHeader;
    use flv::tag::FlvTagType;
    use flv::video::VideoFourCC;

    #[test]
    fn aac_properties_come_from_config_instead_of_legacy_header_bits() {
        let mut analyzer = FlvAnalyzer::default();
        analyzer
            .analyze_header(&FlvHeader::new(true, false))
            .unwrap();
        let tag = FlvTag::new(
            0,
            0,
            FlvTagType::Audio,
            false,
            Bytes::from_static(b"\xaf\0\x11\x88"),
        );
        analyzer.analyze_tag(&tag).unwrap();
        assert_eq!(analyzer.stats.audio_sample_rate, 48000.0);
        assert_eq!(analyzer.stats.audio_sample_size, 16);
        assert!(!analyzer.stats.audio_stereo);
        let display = analyzer.stats.to_string();
        assert!(display.contains("Sample rate: 48000 Hz"));
        assert!(display.contains("Sample size: 16 bits"));
    }

    #[test]
    fn detects_enhanced_av1_codec() {
        let mut analyzer = FlvAnalyzer::default();
        analyzer
            .analyze_header(&FlvHeader::new(false, true))
            .unwrap();
        let tag = FlvTag::new(
            0,
            0,
            FlvTagType::Video,
            false,
            Bytes::from_static(b"\x90av01\x81\r\x0c\0"),
        );

        analyzer.analyze_tag(&tag).unwrap();

        assert_eq!(
            analyzer
                .build_stats()
                .unwrap()
                .video_stats
                .as_ref()
                .and_then(|stats| stats.video_codec),
            Some(VideoCodec::Enhanced(VideoFourCC::Av01))
        );
    }

    #[test]
    fn detects_enhanced_opus_codec() {
        use flv::audio::AudioFourCC;

        let mut analyzer = FlvAnalyzer::default();
        analyzer
            .analyze_header(&FlvHeader::new(true, false))
            .unwrap();
        // ExHeader + SequenceStart with the Opus FourCC.
        let tag = FlvTag::new(
            0,
            0,
            FlvTagType::Audio,
            false,
            Bytes::from_static(b"\x90Opus\x01"),
        );

        analyzer.analyze_tag(&tag).unwrap();

        assert_eq!(
            analyzer.build_stats().unwrap().audio_codec,
            Some(AudioCodec::Enhanced(AudioFourCC::Opus))
        );
        let display = analyzer.stats.to_string();
        assert!(display.contains("Sample rate: unknown"));
        assert!(display.contains("Sample size: unknown"));
    }

    #[test]
    fn detects_multitrack_av1_codec() {
        let mut analyzer = FlvAnalyzer::default();
        analyzer
            .analyze_header(&FlvHeader::new(false, true))
            .unwrap();
        // Multitrack wrapper: 0x96 = ExHeader + KeyFrame + Multitrack, then
        // OneTrack + SequenceStart, the FourCC, track id, and the av1C record.
        let tag = FlvTag::new(
            0,
            0,
            FlvTagType::Video,
            false,
            Bytes::from_static(b"\x96\0av01\0\x81\r\x0c\0"),
        );

        analyzer.analyze_tag(&tag).unwrap();

        assert_eq!(
            analyzer
                .build_stats()
                .unwrap()
                .video_stats
                .as_ref()
                .and_then(|stats| stats.video_codec),
            Some(VideoCodec::Enhanced(VideoFourCC::Av01))
        );
    }

    #[test]
    fn keyframes_within_min_interval_after_zero_timestamp_keyframe_are_throttled() {
        let mut analyzer = FlvAnalyzer::default();
        analyzer
            .analyze_header(&FlvHeader::new(false, true))
            .unwrap();

        for ts in [0, 500, 1_000, 1_899, 1_900, 2_500, 3_800] {
            let flv::FlvData::Tag(tag) = crate::test_utils::create_video_tag(ts, true) else {
                unreachable!();
            };
            analyzer.analyze_tag(&tag).unwrap();
        }

        let stats = analyzer.build_stats().unwrap();
        let times: Vec<f64> = stats
            .video_stats
            .as_ref()
            .unwrap()
            .keyframes
            .iter()
            .map(|kf| kf.timestamp_s)
            .collect();
        assert_eq!(times, vec![0.0, 1.9, 3.8]);
    }

    fn hevc_coded_frame(ts: u32, keyframe: bool, cts: i32) -> FlvTag {
        let first_byte = if keyframe { 0x91 } else { 0xa1 };
        let cts_bytes = cts.to_be_bytes();
        FlvTag::new(
            ts,
            0,
            FlvTagType::Video,
            false,
            Bytes::from(vec![
                first_byte,
                b'h',
                b'v',
                b'c',
                b'1',
                cts_bytes[1],
                cts_bytes[2],
                cts_bytes[3],
                0x00,
            ]),
        )
    }

    fn aac_frame(ts: u32) -> FlvTag {
        FlvTag::new(
            ts,
            0,
            FlvTagType::Audio,
            false,
            Bytes::from_static(b"\xaf\x01\x21\x10\x04"),
        )
    }

    #[test]
    fn calculate_duration_handles_tail_frame_cts_and_audio_presence() {
        // 96 frames at 24fps (DTS 0..3958ms, true span 4000ms) with optional
        // 22050Hz AAC frames starting at `audio_start_ms`.
        let cases: [(&str, i32, Option<f64>, f64); 3] = [
            // Positive CTS (+84ms) with audio starting at 20ms: start_time is
            // 20ms and last audio ends at ~4013ms -> duration ~3.993s (a 20ms
            // difference from a broken 0ms baseline).
            ("positive_cts_av", 84, Some(20.0), 3.993),
            // Zero CTS with audio starting at 20ms: video sets start_time=0
            // and duration tracks video DTS end (4.000s) without audio padding.
            ("zero_cts_av", 0, Some(20.0), 4.000),
            // Video-only positive CTS (+83ms): span is (max_pts + step) - min_pts.
            ("positive_cts_video_only", 83, None, 4.000),
        ];

        for (name, video_cts, audio_start_ms, expected_secs) in cases {
            let mut analyzer = FlvAnalyzer::default();
            analyzer
                .analyze_header(&FlvHeader::new(audio_start_ms.is_some(), true))
                .unwrap();
            if audio_start_ms.is_some() {
                // 22050Hz mono AAC-LC AudioSpecificConfig: 0x13 0x88.
                analyzer
                    .analyze_tag(&FlvTag::new(
                        0,
                        0,
                        FlvTagType::Audio,
                        false,
                        Bytes::from_static(b"\xaf\x00\x13\x88"),
                    ))
                    .unwrap();
                // Non-media control tags at ts=0 must not overwrite start_time.
                analyzer
                    .analyze_tag(&FlvTag::new(
                        0,
                        0,
                        FlvTagType::Audio,
                        false,
                        Bytes::from_static(b"\x94mp4a\x00"),
                    ))
                    .unwrap();
            }
            analyzer
                .analyze_tag(&FlvTag::new(
                    0,
                    0,
                    FlvTagType::Video,
                    false,
                    Bytes::from_static(b"\x94hvc1\x00"),
                ))
                .unwrap();
            for i in 0..96u32 {
                let dts = (i * 1000) / 24;
                analyzer
                    .analyze_tag(&hevc_coded_frame(dts, i % 48 == 0, video_cts))
                    .unwrap();
            }
            if let Some(mut a_ts) = audio_start_ms {
                while a_ts < 4000.0 {
                    analyzer
                        .analyze_tag(&aac_frame(a_ts.round() as u32))
                        .unwrap();
                    a_ts += 1_024_000.0 / 22050.0;
                }
            }
            let stats = analyzer.build_stats().unwrap();
            assert!(
                (stats.duration - expected_secs).abs() <= 0.002,
                "case {name}: expected ~{expected_secs}s, got {}s",
                stats.duration
            );
        }

        // Corrupt SI24-clamped negative CTS (-8_388_608 ms) on an opening frame
        // must be ignored rather than inflating duration by +8388.6 seconds.
        let mut analyzer = FlvAnalyzer::default();
        analyzer
            .analyze_header(&FlvHeader::new(false, true))
            .unwrap();
        for i in 0..96u32 {
            let dts = (i * 1000) / 24;
            let cts = if i == 0 { -(1 << 23) } else { 0 };
            analyzer
                .analyze_tag(&hevc_coded_frame(dts, i % 48 == 0, cts))
                .unwrap();
        }
        let stats = analyzer.build_stats().unwrap();
        assert!(
            (stats.duration - 4.0).abs() <= 0.002,
            "corrupt negative CTS should not inflate duration, got {}s",
            stats.duration
        );
    }

    #[test]
    fn avc_end_of_sequence_is_not_indexed_as_a_keyframe() {
        let mut analyzer = FlvAnalyzer::default();
        analyzer
            .analyze_header(&FlvHeader::new(false, true))
            .unwrap();
        // AVC sequence header (0x17 0x00)
        analyzer
            .analyze_tag(&FlvTag::new(
                0,
                0,
                FlvTagType::Video,
                false,
                Bytes::from_static(&[0x17, 0x00, 0x00, 0x00, 0x00]),
            ))
            .unwrap();
        // AVC keyframe NALU (0x17 0x01) at t = 0 ms
        analyzer
            .analyze_tag(&FlvTag::new(
                0,
                0,
                FlvTagType::Video,
                false,
                Bytes::from_static(&[0x17, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x65]),
            ))
            .unwrap();
        // AVC EndOfSequence (0x17 0x02) well past MIN_INTERVAL_BETWEEN_KEYFRAMES_MS
        analyzer
            .analyze_tag(&FlvTag::new(
                2_000,
                0,
                FlvTagType::Video,
                false,
                Bytes::from_static(&[0x17, 0x02, 0x00, 0x00, 0x00]),
            ))
            .unwrap();

        let stats = analyzer.build_stats().unwrap();
        let keyframes = &stats.video_stats.as_ref().unwrap().keyframes;
        assert_eq!(keyframes.len(), 1);
        assert_eq!(keyframes[0].timestamp_s, 0.0);
    }
}
