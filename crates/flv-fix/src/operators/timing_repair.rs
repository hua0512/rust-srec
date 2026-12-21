//! # TimingRepairOperator
//!
//! The `TimingRepairOperator` provides advanced timestamp correction for FLV streams.
//! It solves numerous timing issues that can affect playback quality, seeking, and player compatibility.
//!
//! ## Purpose
//!
//! Even after basic timestamp continuity is established, FLV streams can suffer from various
//! timing problems that affect playback. This operator provides comprehensive fixes for:
//!
//! 1. Timestamp rebounds (sudden backwards jumps in time)
//! 2. Timestamp discontinuities (unreasonable gaps)
//! 3. Inconsistent frame intervals (jittery playback)
//! 4. Audio/video synchronization issues (drift between streams)
//! 5. Metadata timing issues (incorrect durations/timestamps)
//! 6. Stream concatenation artifacts (glitches at boundaries)
//! 7. Player compatibility issues (timing patterns that break specific players)
//! 8. Recording and seeking problems (improper indexing due to bad timing)
//!
//! ## Operation
//!
//! The operator:
//! - Tracks audio and video streams separately
//! - Extracts frame rate and audio sample rate from metadata
//! - Calculates expected intervals between frames and audio samples
//! - Detects timestamps that violate expected patterns
//! - Applies carefully calculated corrections to maintain proper timing
//! - Maintains A/V sync while correcting individual streams
//!
//! ## Configuration
//!
//! The operator supports various configuration options:
//! - Repair strategies (strict vs. relaxed)
//! - Default frame rates when metadata is missing
//! - Tolerance thresholds for discontinuity detection
//! - Debug modes for timing issue diagnosis
//!
//! ## License
//!
//! MIT License
//!
//! ## Authors
//!
//! - hua0512
//!

use amf0::Amf0Value;
use flv::data::FlvData;
use flv::script::ScriptData;
use flv::tag::{FlvTag, FlvTagType};
use pipeline_common::{PipelineError, Processor, StreamerContext};
use std::cmp::max;
use std::sync::Arc;
use tracing::{debug, error, info, trace, warn};

/// The tolerance for timestamp correction due to floating point conversion errors
/// Since millisecond precision (1/1000 of a second) can't exactly represent many common frame rates
/// (e.g., 30fps = 33.33ms), we allow +/- 1ms tolerance to account for rounding
const TOLERANCE: u32 = 1;

/// Defines the strategy for timestamp repair
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum RepairStrategy {
    /// Strict mode enforces exact frame intervals and corrects any deviation
    Strict,

    /// Relaxed mode only fixes severe timing issues, allowing minor variations
    #[default]
    Relaxed,
}

/// Configuration options for the TimingRepairOperator
#[derive(Debug, Clone)]
pub struct TimingRepairConfig {
    /// Strategy to use for repairing timestamps
    pub strategy: RepairStrategy,

    /// Default video frame rate if not specified in metadata (fps)
    pub default_frame_rate: f64,

    /// Default audio sample rate if not specified in metadata (Hz)
    pub default_audio_rate: f64,

    /// Maximum allowed discontinuity in timestamps (ms)
    pub max_discontinuity: u32,
}

impl Default for TimingRepairConfig {
    fn default() -> Self {
        Self {
            strategy: RepairStrategy::default(),
            default_frame_rate: 30.0,
            default_audio_rate: 44100.0,
            max_discontinuity: 1000, // 1 second
        }
    }
}

/// Stream timing state for the repair operator
struct TimingState {
    /// Current accumulated offset per media track so a clock offset or jump on
    /// one track (e.g. audio far ahead of video after a split) does not corrupt
    /// the other track's timeline into rebound/discontinuity ping-pong.
    video_delta: i64,
    audio_delta: i64,
    other_delta: i64,

    /// Highest emitted media timestamp across all tracks, used to align a
    /// track's first tag or resync a broken track with the rest of the stream.
    last_timestamp_ms: Option<u32>,

    /// Timestamp of the last audio tag processed
    last_audio_timestamp_ms: Option<u32>,

    /// Timestamp of the last video tag processed
    last_video_timestamp_ms: Option<u32>,

    /// Video frame rate in frames per second
    frame_rate: f64,

    /// Audio sample rate in Hz
    audio_rate: f64,

    /// Whether `audio_rate` came from an authoritative AAC `AudioSpecificConfig`
    /// sequence header in this segment; when true, `onMetaData` does not overwrite it.
    audio_rate_from_config: bool,

    /// Expected interval between video frames in ms
    video_frame_interval: u32,

    /// Expected interval between audio samples in ms
    audio_sample_interval: u32,

    /// Count of corrections applied (for statistics)
    correction_count: u32,

    /// Number of timestamp rebounds detected
    rebound_count: u32,

    /// Number of discontinuities detected
    discontinuity_count: u32,

    /// Number of tags processed
    tag_count: u32,
    /// Whether the stream has video
    has_video: bool,
}

impl TimingState {
    fn new(config: &TimingRepairConfig) -> Self {
        let video_frame_interval = Self::calculate_video_frame_interval(config.default_frame_rate);
        let audio_sample_interval =
            Self::calculate_audio_sample_interval(config.default_audio_rate);

        Self {
            video_delta: 0,
            audio_delta: 0,
            other_delta: 0,
            last_timestamp_ms: None,
            last_audio_timestamp_ms: None,
            last_video_timestamp_ms: None,
            frame_rate: config.default_frame_rate,
            audio_rate: config.default_audio_rate,
            audio_rate_from_config: false,
            video_frame_interval,
            audio_sample_interval,
            correction_count: 0,
            rebound_count: 0,
            discontinuity_count: 0,
            tag_count: 0,
            has_video: false,
        }
    }

    fn delta_for(&self, tag: &FlvTag) -> i64 {
        match tag.tag_type() {
            FlvTagType::Video => self.video_delta,
            FlvTagType::Audio => self.audio_delta,
            _ => self.other_delta,
        }
    }

    fn set_delta_for(&mut self, tag: &FlvTag, delta: i64) {
        match tag.tag_type() {
            FlvTagType::Video => self.video_delta = delta,
            FlvTagType::Audio => self.audio_delta = delta,
            _ => self.other_delta = delta,
        }
    }

    fn track_interval(&self, tag: &FlvTag) -> u32 {
        match tag.tag_type() {
            FlvTagType::Video => self.video_frame_interval,
            FlvTagType::Audio => self.audio_sample_interval,
            _ if self.has_video => max(self.video_frame_interval, self.audio_sample_interval),
            _ => self.audio_sample_interval,
        }
    }

    fn apply_delta(timestamp_ms: u32, delta: i64) -> u32 {
        let expected = timestamp_ms as i128 + delta as i128;
        if expected <= 0 {
            0
        } else if expected >= u32::MAX as i128 {
            u32::MAX
        } else {
            expected as u32
        }
    }

    /// Reset the timing state
    fn reset(&mut self, config: &TimingRepairConfig) {
        self.video_delta = 0;
        self.audio_delta = 0;
        self.other_delta = 0;
        self.last_timestamp_ms = None;
        self.last_audio_timestamp_ms = None;
        self.last_video_timestamp_ms = None;
        self.frame_rate = config.default_frame_rate;
        self.video_frame_interval = Self::calculate_video_frame_interval(config.default_frame_rate);
        self.audio_rate = config.default_audio_rate;
        self.audio_rate_from_config = false;
        self.audio_sample_interval =
            Self::calculate_audio_sample_interval(config.default_audio_rate);
        self.has_video = false;
    }

    fn is_valid_frame_rate(fps: f64) -> bool {
        fps.is_finite() && (1.0..=1000.0).contains(&fps)
    }

    fn is_valid_audio_rate(rate_hz: f64) -> bool {
        rate_hz.is_finite() && (4000.0..=384_000.0).contains(&rate_hz)
    }

    /// Calculate the video frame interval in milliseconds based on frame rate
    fn calculate_video_frame_interval(fps: f64) -> u32 {
        if !Self::is_valid_frame_rate(fps) {
            return 33; // Default ~30fps
        }
        // Round up to millisecond granularity
        f64::ceil(1000.0 / fps) as u32
    }

    /// Calculate the AAC audio frame interval in milliseconds (`1024` samples/frame)
    fn calculate_audio_sample_interval(rate: f64) -> u32 {
        if !Self::is_valid_audio_rate(rate) {
            return 23; // Default for 44.1kHz AAC
        }
        (1_024_000.0 / rate).round().max(1.0) as u32
    }

    fn update_frame_rate(&mut self, fps: f64) {
        if Self::is_valid_frame_rate(fps) {
            self.frame_rate = fps;
            self.video_frame_interval = Self::calculate_video_frame_interval(fps);
        }
    }

    fn update_audio_rate(&mut self, rate_hz: f64) {
        if Self::is_valid_audio_rate(rate_hz) {
            self.audio_rate = rate_hz;
            self.audio_sample_interval = Self::calculate_audio_sample_interval(rate_hz);
        }
    }

    fn update_audio_rate_from_metadata(&mut self, rate_hz: f64) {
        if !self.audio_rate_from_config {
            self.update_audio_rate(rate_hz);
        }
    }

    /// Applies an authoritative sample rate parsed from an AAC sequence header.
    /// Returns `true` when the active audio rate or provenance changed.
    fn update_audio_rate_from_config(&mut self, rate_hz: f64) -> bool {
        if !Self::is_valid_audio_rate(rate_hz) {
            return false;
        }
        let changed =
            !self.audio_rate_from_config || (self.audio_rate - rate_hz).abs() > f64::EPSILON;
        self.audio_rate = rate_hz;
        self.audio_sample_interval = Self::calculate_audio_sample_interval(rate_hz);
        self.audio_rate_from_config = true;
        changed
    }

    fn amf_number(value: &Amf0Value<'_>) -> Option<f64> {
        value.as_number().or_else(|| value.as_str()?.parse().ok())
    }

    /// Update timing parameters based on onMetaData properties, without allocating.
    fn update_timing_params_from_metadata_props<'a, 'b>(
        &mut self,
        props: &'b [(std::borrow::Cow<'a, str>, Amf0Value<'a>)],
    ) {
        let mut fps_value: Option<&'b Amf0Value<'a>> = None;
        let mut framerate_value: Option<&'b Amf0Value<'a>> = None;
        let mut audio_rate_value: Option<&'b Amf0Value<'a>> = None;

        for (key, value) in props.iter() {
            match key.as_ref() {
                "fps" if fps_value.is_none() => fps_value = Some(value),
                "framerate" if framerate_value.is_none() => framerate_value = Some(value),
                "audiosamplerate" if audio_rate_value.is_none() => audio_rate_value = Some(value),
                _ => {}
            }
        }

        if let Some(value) = fps_value.or(framerate_value)
            && let Some(fps) = Self::amf_number(value)
        {
            self.update_frame_rate(fps);
        }

        if let Some(value) = audio_rate_value
            && let Some(rate_hz) = Self::amf_number(value)
        {
            self.update_audio_rate_from_metadata(rate_hz);
        }
    }

    /// Check if a timestamp has rebounded (gone backward in time)
    fn is_timestamp_rebounded(&self, tag: &FlvTag) -> bool {
        let current = tag.timestamp_ms;
        let expected = Self::apply_delta(current, self.delta_for(tag));

        if tag.is_audio_tag() {
            if let Some(last_ts) = self.last_audio_timestamp_ms {
                // Treat equal timestamps as valid: an audio tag sharing the previous
                // audio tag's timestamp is not a backwards jump, so only a strictly
                // smaller `expected` is a rebound.
                expected < last_ts
            } else {
                false
            }
        } else if tag.is_video_tag() {
            if let Some(last_ts) = self.last_video_timestamp_ms {
                // Treat equal timestamps as valid: an enhanced METADATA video packet
                // (tag type 9) legitimately shares its coded frame's timestamp, so only
                // a strictly smaller `expected` is a rebound.
                expected < last_ts
            } else {
                false
            }
        } else {
            false
        }
    }

    /// Check if there's a discontinuity in timestamps
    fn is_timestamp_discontinuous(&self, tag: &FlvTag, config: &TimingRepairConfig) -> bool {
        let current = tag.timestamp_ms;
        let expected = Self::apply_delta(current, self.delta_for(tag));

        // Determine threshold based on media type, considering rounding errors
        let threshold = self.track_interval(tag).saturating_add(TOLERANCE);

        match config.strategy {
            RepairStrategy::Strict => {
                if tag.is_video_tag() {
                    let Some(last_video_ts) = self.last_video_timestamp_ms else {
                        return false;
                    };
                    let video_diff = i64::from(expected) - i64::from(last_video_ts);
                    video_diff < 0 || video_diff > i64::from(threshold)
                } else if tag.is_audio_tag() {
                    let Some(last_audio_ts) = self.last_audio_timestamp_ms else {
                        return false;
                    };
                    let audio_diff = i64::from(expected) - i64::from(last_audio_ts);
                    audio_diff < 0 || audio_diff > i64::from(threshold) * 2
                } else {
                    let Some(last_ts) = self.last_timestamp_ms else {
                        return false;
                    };
                    let diff = i64::from(expected) - i64::from(last_ts);
                    diff > i64::from(threshold) * 2
                }
            }
            RepairStrategy::Relaxed => {
                // Compare against the monotonic stream clock rather than only the
                // track's own last tag so low-FPS/VFR video or a resumed track
                // stays aligned with continuous audio without false discontinuities.
                let Some(last_ts) = self.last_timestamp_ms else {
                    return false;
                };
                let diff = i64::from(expected) - i64::from(last_ts);
                diff > i64::from(config.max_discontinuity)
            }
        }
    }

    /// Calculate a new delta correction when a problem is detected
    fn calculate_delta_correction(&self, tag: &FlvTag) -> i64 {
        let current = tag.timestamp_ms;
        let interval = self.track_interval(tag);
        let track_last = match tag.tag_type() {
            FlvTagType::Video => self.last_video_timestamp_ms,
            FlvTagType::Audio => self.last_audio_timestamp_ms,
            _ => None,
        };
        let Some(base_ts) = track_last.or(self.last_timestamp_ms) else {
            return self.delta_for(tag);
        };
        // Saturating addition keeps the u32 timeline from wrapping near u32::MAX
        // after ~49.7 days accumulated in one segment.
        let mut target_ts = base_ts.saturating_add(interval);
        if let Some(last_ts) = self.last_timestamp_ms
            && last_ts != 0
            && target_ts <= last_ts
            && (tag.is_video_tag() || tag.is_audio_tag())
        {
            target_ts = last_ts.saturating_add(interval);
        }
        i64::from(target_ts) - i64::from(current)
    }

    fn update_last_tags(&mut self, tag: &FlvTag) {
        self.last_timestamp_ms = Some(
            self.last_timestamp_ms
                .map_or(tag.timestamp_ms, |last| last.max(tag.timestamp_ms)),
        );
        if tag.is_audio_tag() {
            self.last_audio_timestamp_ms = Some(tag.timestamp_ms);
        } else if tag.is_video_tag() {
            self.last_video_timestamp_ms = Some(tag.timestamp_ms);
        }
    }
}

/// Operator for comprehensive timing repair in FLV streams
pub struct TimingRepairOperator {
    context: Arc<StreamerContext>,
    config: TimingRepairConfig,
    state: TimingState,
}

impl TimingRepairOperator {
    /// Create a new TimingRepairOperator with the specified configuration
    pub fn new(context: Arc<StreamerContext>, config: TimingRepairConfig) -> Self {
        Self {
            context,
            state: TimingState::new(&config),
            config,
        }
    }

    /// Handle script tag (metadata), update timing params, and forward the tag.
    fn handle_script_tag(
        &mut self,
        tag: &mut FlvTag,
        output: &mut dyn FnMut(FlvData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        if tag.is_filtered() {
            return output(FlvData::Tag(tag.clone()));
        }

        let mut cursor = std::io::Cursor::new(tag.data().clone());
        if let Ok(amf_data) = ScriptData::demux(&mut cursor)
            && let Some(metadata) = crate::amf::on_metadata_value(&amf_data)
        {
            if let Some(props) = metadata.as_object_properties() {
                self.state.update_timing_params_from_metadata_props(props);

                debug!(
                    "{} TimingRepair: Updated timing params - video interval: {}ms, audio interval: {}ms",
                    self.context.name,
                    self.state.video_frame_interval,
                    self.state.audio_sample_interval
                );
            } else if let Some(items) = metadata.as_array() {
                debug!(
                    "{} TimingRepair: Received metadata as StrictArray with {} items",
                    self.context.name,
                    items.len()
                );

                let mut framerate_value: Option<f64> = None;
                let mut audio_rate_value: Option<f64> = None;
                for item in items.iter() {
                    if let Some(value) = item.as_number() {
                        if value > 10.0 && value < 500.0 && framerate_value.is_none() {
                            framerate_value = Some(value);

                            debug!(
                                "{} TimingRepair: Found potential framerate in StrictArray: {}",
                                self.context.name, value
                            );
                        } else if (value == 44100.0
                            || value == 48000.0
                            || value == 22050.0
                            || value == 11025.0
                            || value == 88200.0
                            || value == 96000.0)
                            && audio_rate_value.is_none()
                        {
                            audio_rate_value = Some(value);

                            debug!(
                                "{} TimingRepair: Found potential audio sample rate in StrictArray: {}",
                                self.context.name, value
                            );
                        }
                    }
                }
                if framerate_value.is_some() || audio_rate_value.is_some() {
                    if let Some(fps) = framerate_value {
                        self.state.update_frame_rate(fps);
                    }
                    if let Some(rate_hz) = audio_rate_value {
                        self.state.update_audio_rate_from_metadata(rate_hz);
                    }

                    debug!(
                        "{} TimingRepair: Updated timing params from StrictArray - video interval: {}ms, audio interval: {}ms",
                        self.context.name,
                        self.state.video_frame_interval,
                        self.state.audio_sample_interval
                    );
                }
            } else {
                error!(
                    "{} TimingRepair: Metadata format not supported: {:?}",
                    self.context.name,
                    metadata.marker()
                );
            }
        }
        // Forward script tag
        output(FlvData::Tag(tag.clone()))
    }
}

impl Processor<FlvData> for TimingRepairOperator {
    /// Process method that receives FLV data, corrects timing issues, and forwards the data
    fn process(
        &mut self,
        context: &Arc<StreamerContext>,
        input: FlvData,
        output: &mut dyn FnMut(FlvData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        if context.token.is_cancelled() {
            return Err(PipelineError::Cancelled);
        }
        match input {
            FlvData::Header(header) => {
                // Reset state when encountering a header
                self.state.reset(&self.config);
                self.state.has_video = header.has_video;

                debug!(
                    "{} TimingRepair: Processing new segment, has_video: {}",
                    self.context.name, self.state.has_video
                );

                // Forward the header unmodified
                output(FlvData::Header(header))
            }
            FlvData::Tag(mut tag) => {
                self.state.tag_count += 1;
                let original_timestamp = tag.timestamp_ms;

                // Handle script tags (metadata)
                if tag.is_script_tag() {
                    return self.handle_script_tag(&mut tag, output);
                }

                // Decoder initialization is not a media sample. Repeated sequence
                // headers use their track's current offset without changing the media clock.
                // When a track's first sequence header arrives after the other track has
                // already advanced (and possibly shifted via discontinuity repair), clamp
                // the unshifted timestamp to `last_timestamp_ms` so it never lands ahead of
                // the media frames it initializes.
                if tag.is_audio_sequence_header() || tag.is_video_sequence_header() {
                    if tag.is_audio_sequence_header() {
                        if let Some(rate_hz) =
                            tag.sequence_header().and_then(|hdr| hdr.aac_sample_rate())
                        {
                            if self.state.update_audio_rate_from_config(f64::from(rate_hz)) {
                                debug!(
                                    "{} TimingRepair: Updated audio interval from AAC sequence header: {}Hz ({}ms)",
                                    self.context.name, rate_hz, self.state.audio_sample_interval
                                );
                            }
                        } else if tag.classification().codec != Some(flv::tag::CodecKind::Aac) {
                            // Standalone switch to a non-AAC audio codec (e.g. Opus):
                            // release the AAC-config lock so later metadata applies.
                            self.state.audio_rate_from_config = false;
                        }
                    }
                    let mut corrected =
                        TimingState::apply_delta(tag.timestamp_ms, self.state.delta_for(&tag));
                    let track_last = if tag.is_audio_tag() {
                        self.state.last_audio_timestamp_ms
                    } else {
                        self.state.last_video_timestamp_ms
                    };
                    if track_last.is_none()
                        && let Some(last_ts) = self.state.last_timestamp_ms
                    {
                        corrected = corrected.min(last_ts);
                    }
                    tag.timestamp_ms = corrected;
                    return output(FlvData::Tag(tag));
                }

                // Check for timestamp issues
                let mut need_correction = false;

                // Check for timestamp rebounds
                if self.state.is_timestamp_rebounded(&tag) {
                    self.state.rebound_count += 1;
                    let new_delta = self.state.calculate_delta_correction(&tag);

                    debug!(
                        "{} TimingRepair: Timestamp rebound detected: {}ms, last ts: {}ms,  would go back in time - applying correction delta: {}ms",
                        self.context.name,
                        tag.timestamp_ms,
                        self.state.last_timestamp_ms.unwrap_or(0),
                        new_delta
                    );

                    self.state.set_delta_for(&tag, new_delta);
                    need_correction = true;
                }
                // Check for discontinuities
                else if self.state.is_timestamp_discontinuous(&tag, &self.config) {
                    self.state.discontinuity_count += 1;
                    let new_delta = self.state.calculate_delta_correction(&tag);

                    warn!(
                        "{} TimingRepair: Timestamp discontinuity detected: {}ms, last ts: {}ms, applying correction delta: {}ms",
                        self.context.name,
                        tag.timestamp_ms,
                        self.state.last_timestamp_ms.unwrap_or(0),
                        new_delta
                    );

                    self.state.set_delta_for(&tag, new_delta);
                    need_correction = true;
                }

                // Apply correction if needed
                let delta = self.state.delta_for(&tag);
                if delta != 0 || need_correction {
                    let expected = tag.timestamp_ms as i128 + delta as i128;
                    let corrected_timestamp = if expected < 0 {
                        warn!(
                            "{} TimingRepair: Negative timestamp detected, applying frame-rate aware correction",
                            self.context.name
                        );
                        if let Some(last_ts) = self.state.last_timestamp_ms {
                            last_ts.saturating_add(self.state.track_interval(&tag))
                        } else {
                            0
                        }
                    } else {
                        TimingState::apply_delta(tag.timestamp_ms, delta)
                    };

                    tag.timestamp_ms = corrected_timestamp;
                    self.state.correction_count += 1;

                    trace!(
                        "{} TimingRepair: Corrected timestamp: {}ms -> {}ms (delta: {}ms)",
                        self.context.name, original_timestamp, corrected_timestamp, delta
                    );
                }

                // Update state with this tag
                self.state.update_last_tags(&tag);

                // Forward the tag with corrected timestamp
                output(FlvData::Tag(tag))
            }
            // Forward other data types unmodified
            other => output(other),
        }
    }

    fn finish(
        &mut self,
        _context: &Arc<StreamerContext>,
        _output: &mut dyn FnMut(FlvData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        // Finalize processing and log statistics
        info!(
            "{} TimingRepair complete: Processed {} tags, applied {} corrections, detected {} rebounds and {} discontinuities",
            self.context.name,
            self.state.tag_count,
            self.state.correction_count,
            self.state.rebound_count,
            self.state.discontinuity_count
        );
        Ok(())
    }

    fn name(&self) -> &'static str {
        "TimingRepairOperator"
    }
}

#[cfg(test)]
mod tests {
    use pipeline_common::{CancellationToken, StreamerContext};

    use super::*;
    use crate::test_utils::{
        create_audio_sequence_header, create_audio_tag, create_test_header,
        create_video_sequence_header, create_video_tag, print_tags,
    };

    fn process_tags_through_operator(
        config: TimingRepairConfig,
        input_tags: Vec<FlvData>,
    ) -> Vec<FlvData> {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = TimingRepairOperator::new(context.clone(), config);

        // Collect results in a vector
        let mut results = Vec::new();

        // Process each tag through the operator with a closure to collect the output
        for tag in input_tags {
            let mut output_fn = |item: FlvData| -> Result<(), PipelineError> {
                results.push(item);
                Ok(())
            };

            // Process the tag
            operator.process(&context, tag, &mut output_fn).unwrap();
        }

        // Finish processing
        let mut finish_output = |item: FlvData| -> Result<(), PipelineError> {
            results.push(item);
            Ok(())
        };
        operator.finish(&context, &mut finish_output).unwrap();

        results
    }

    #[test]
    fn sequence_headers_use_the_current_offset_without_changing_media_timing() {
        use crate::test_utils::fixtures::{
            AAC_LC_CONFIG, AAC_LC_SILENCE, AV1_CODEC_CONFIG, AV1_KEYFRAME,
        };

        let av1_config = [&b"\x90av01"[..], AV1_CODEC_CONFIG].concat();
        for (kind, config, media, interval) in [
            (FlvTagType::Audio, AAC_LC_CONFIG, AAC_LC_SILENCE, 23),
            (FlvTagType::Video, &av1_config[..], AV1_KEYFRAME, 100),
        ] {
            let packet = |timestamp, data: &[u8]| {
                FlvData::Tag(FlvTag::new(
                    timestamp,
                    0,
                    kind,
                    false,
                    bytes::Bytes::copy_from_slice(data),
                ))
            };
            // (input timestamp, payload, expected output timestamp)
            let cases = [
                (0, media, 0),
                (interval, media, interval),
                // Forward jump: media is pulled back to the next interval.
                (5000, media, 2 * interval),
                // Headers take the current offset without moving media timing.
                (5000, config, 2 * interval),
                // The same offset would be negative here, so it clamps to 0.
                (0, config, 0),
                (5000 + interval, media, 3 * interval),
                // Rebound: media is pushed forward to the next interval.
                (0, media, 4 * interval),
                (0, config, 4 * interval),
                (interval, media, 5 * interval),
            ];
            let video = kind == FlvTagType::Video;
            let header = FlvData::Header(flv::FlvHeader::new(!video, video));
            let input = std::iter::once(header.clone())
                .chain(cases.iter().map(|&(ts, data, _)| packet(ts, data)))
                .collect();
            let expected: Vec<_> = std::iter::once(header)
                .chain(cases.iter().map(|&(_, data, ts)| packet(ts, data)))
                .collect();
            assert_eq!(
                process_tags_through_operator(
                    TimingRepairConfig {
                        strategy: RepairStrategy::Strict,
                        default_frame_rate: 10.0,
                        ..Default::default()
                    },
                    input,
                ),
                expected,
                "{kind:?}"
            );
        }
    }

    #[test]
    fn test_timestamp_rebound_correction() {
        // Create input tags
        let mut input_tags = Vec::new();
        input_tags.push(create_test_header());
        input_tags.push(create_video_sequence_header(0, 1));
        input_tags.push(create_audio_sequence_header(0, 1));

        // Regular tags with increasing timestamps
        for i in 1..5 {
            input_tags.push(create_video_tag(i * 33, true));
            input_tags.push(create_audio_tag(i * 33 + 5));
        }

        // Tag with timestamp rebound (going backwards)
        input_tags.push(create_video_tag(50, true));

        // More regular tags
        for i in 6..10 {
            input_tags.push(create_video_tag(i * 33, true));
            input_tags.push(create_audio_tag(i * 33 + 5));
        }

        let config = TimingRepairConfig {
            strategy: RepairStrategy::Strict,
            ..Default::default()
        };

        let results = process_tags_through_operator(config, input_tags);

        // Print results for analysis
        print_tags(&results);

        // The rebounded timestamp should be corrected to maintain forward progress
        // Find the tag at the rebound point and check if it has been properly corrected

        // Find where the video sequence tag is (should be tag 1)
        // Find where the rebounded tag is (should be tag 11)
        // Check that its timestamp was corrected to be after the previous video tag

        if let FlvData::Tag(tag1) = &results[10]
            && let FlvData::Tag(tag2) = &results[11]
            && tag2.tag_type() == FlvTagType::Video
        {
            assert!(
                tag2.timestamp_ms > tag1.timestamp_ms,
                "Rebounded timestamp should be corrected to maintain forward progress"
            );
        }
    }

    #[test]
    fn equal_timestamps_are_not_rebounds() {
        // Consecutive tags of the same type sharing a timestamp (e.g. an enhanced
        // METADATA video packet emitted alongside its coded frame) must pass through
        // is_timestamp_rebounded without triggering a delta correction.
        let input_tags = vec![
            create_test_header(),
            create_video_tag(1000, false),
            create_video_tag(1000, false),
            create_audio_tag(1005),
            create_audio_tag(1005),
        ];

        let results = process_tags_through_operator(TimingRepairConfig::default(), input_tags);

        let timestamps: Vec<u32> = results
            .iter()
            .filter_map(|item| match item {
                FlvData::Tag(tag) => Some(tag.timestamp_ms),
                _ => None,
            })
            .collect();
        assert_eq!(
            timestamps,
            vec![1000, 1000, 1005, 1005],
            "tags sharing their predecessor's timestamp must pass through unchanged"
        );
    }

    #[test]
    fn video_rebound_near_u32_max_saturates_instead_of_overflowing() {
        // calculate_delta_correction adds video_frame_interval to the previous video
        // timestamp; near u32::MAX that sum must saturate rather than wrap (or panic
        // in debug builds).
        let input_tags = vec![
            create_test_header(),
            create_video_tag(u32::MAX - 10, false),
            create_video_tag(1000, false),
        ];

        let results = process_tags_through_operator(TimingRepairConfig::default(), input_tags);

        let timestamps: Vec<u32> = results
            .iter()
            .filter_map(|item| match item {
                FlvData::Tag(tag) => Some(tag.timestamp_ms),
                _ => None,
            })
            .collect();
        assert_eq!(timestamps[0], u32::MAX - 10);
        assert!(
            timestamps[1] >= timestamps[0],
            "corrected rebound timestamp must not go backwards (got {})",
            timestamps[1]
        );
    }

    #[test]
    fn audio_rebound_near_u32_max_saturates_instead_of_overflowing() {
        // Same as the video case, but through the last_audio_tag branch of
        // calculate_delta_correction and audio_sample_interval.
        let input_tags = vec![
            create_test_header(),
            create_audio_tag(u32::MAX - 5),
            create_audio_tag(2000),
        ];

        let results = process_tags_through_operator(TimingRepairConfig::default(), input_tags);

        let timestamps: Vec<u32> = results
            .iter()
            .filter_map(|item| match item {
                FlvData::Tag(tag) => Some(tag.timestamp_ms),
                _ => None,
            })
            .collect();
        assert_eq!(timestamps[0], u32::MAX - 5);
        assert!(
            timestamps[1] >= timestamps[0],
            "corrected rebound timestamp must not go backwards (got {})",
            timestamps[1]
        );
    }

    #[test]
    fn filtered_script_payload_does_not_change_timing_parameters() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator =
            TimingRepairOperator::new(Arc::clone(&context), TimingRepairConfig::default());
        let initial_video_interval = operator.state.video_frame_interval;
        let (payload, _) = crate::amf::builder::OnMetaDataBuilder::new()
            .with_framerate(120.0)
            .build_bytes(0, false)
            .unwrap();
        let filtered_tag = FlvTag::new(
            0,
            0,
            FlvTagType::ScriptData,
            true,
            bytes::Bytes::from(payload),
        );
        let mut output = Vec::new();

        operator
            .process(&context, FlvData::Tag(filtered_tag), &mut |item| {
                output.push(item);
                Ok(())
            })
            .unwrap();

        assert_eq!(operator.state.video_frame_interval, initial_video_interval);
        assert!(matches!(&output[..], [FlvData::Tag(tag)] if tag.is_filtered()));
    }

    #[test]
    fn test_av_sync_maintenance() {
        // Create input tags
        let mut input_tags = Vec::new();
        input_tags.push(create_test_header());

        // Interleaved audio and video with audio slightly ahead
        for i in 1..10 {
            input_tags.push(create_video_tag(i * 33, true));
            input_tags.push(create_audio_tag(i * 33 + 5));
        }

        // Audio with major sync issue (far ahead of video)
        input_tags.push(create_audio_tag(800));

        // Continue with normal video
        for i in 10..15 {
            input_tags.push(create_video_tag(i * 33, true));
        }

        let config = TimingRepairConfig {
            strategy: RepairStrategy::Relaxed,
            ..Default::default()
        };

        // Collect results
        let results = process_tags_through_operator(config, input_tags);

        // Extract audio and video timestamps
        let mut audio_ts = Vec::new();
        let mut video_ts = Vec::new();

        for item in &results {
            if let FlvData::Tag(tag) = item {
                if tag.tag_type() == FlvTagType::Audio {
                    audio_ts.push(tag.timestamp_ms);
                } else if tag.tag_type() == FlvTagType::Video {
                    video_ts.push(tag.timestamp_ms);
                }
            }
        }

        // Print the timestamps for analysis
        println!("Audio timestamps: {audio_ts:?}");
        println!("Video timestamps: {video_ts:?}");

        // The out-of-sync audio should be corrected to maintain reasonable A/V sync
        // Check that the max difference between audio and video timestamps is not too large

        let mut max_diff = 0;
        for (i, v_ts) in video_ts.iter().enumerate() {
            if i < audio_ts.len() {
                let diff = audio_ts[i].abs_diff(*v_ts);
                max_diff = max(max_diff, diff);
            }
        }

        println!("Maximum A/V timestamp difference: {max_diff}ms");

        // In relaxed mode, we allow some difference but not too much
        assert!(
            max_diff < 500,
            "Audio and video should maintain reasonable sync"
        );
    }

    #[test]
    fn validates_metadata_rates_and_computes_aac_frame_intervals() {
        use std::borrow::Cow;

        // An AAC frame holds 1024 samples: 1024 / 16 kHz = 64 ms.
        assert_eq!(TimingState::calculate_audio_sample_interval(16_000.0), 64);

        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = TimingRepairOperator::new(
            Arc::clone(&context),
            TimingRepairConfig {
                strategy: RepairStrategy::Strict,
                ..Default::default()
            },
        );

        let mut set_df = Vec::new();
        amf0::Amf0Encoder::encode_string(&mut set_df, "@setDataFrame").unwrap();
        amf0::Amf0Encoder::encode_string(&mut set_df, "onMetaData").unwrap();
        amf0::Amf0Encoder::encode(
            &mut set_df,
            &Amf0Value::EcmaArray(Cow::Owned(vec![
                (Cow::Borrowed("framerate"), Amf0Value::Number(60.0)),
                (
                    Cow::Borrowed("audiosamplerate"),
                    Amf0Value::Number(48_000.0),
                ),
            ])),
        )
        .unwrap();
        operator
            .process(
                &context,
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::ScriptData,
                    false,
                    bytes::Bytes::from(set_df),
                )),
                &mut |_| Ok(()),
            )
            .unwrap();
        assert_eq!(operator.state.video_frame_interval, 17);
        assert_eq!(operator.state.audio_sample_interval, 21);

        // Bogus metadata rates must be ignored rather than corrupting or overflowing intervals.
        let mut bogus = Vec::new();
        amf0::Amf0Encoder::encode_string(&mut bogus, "onMetaData").unwrap();
        amf0::Amf0Encoder::encode(
            &mut bogus,
            &Amf0Value::Object(Cow::Owned(vec![
                (Cow::Borrowed("framerate"), Amf0Value::Number(0.000001)),
                (
                    Cow::Borrowed("audiosamplerate"),
                    Amf0Value::Number(f64::NAN),
                ),
            ])),
        )
        .unwrap();
        operator
            .process(
                &context,
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::ScriptData,
                    false,
                    bytes::Bytes::from(bogus),
                )),
                &mut |_| Ok(()),
            )
            .unwrap();
        assert_eq!(operator.state.video_frame_interval, 17);
        assert_eq!(operator.state.audio_sample_interval, 21);
    }

    #[test]
    fn strict_mode_compares_each_track_against_its_own_previous_timestamp() {
        // Audio slightly ahead of video in mux order (Audio @ 46ms before Video @ 33ms)
        // is normal muxer interleaving, not a video rebound or discontinuity.
        let input_tags = vec![
            create_test_header(),
            create_video_tag(0, true),
            create_audio_tag(0),
            create_audio_tag(23),
            create_audio_tag(46),
            create_video_tag(33, false),
            create_video_tag(66, false),
        ];

        let results = process_tags_through_operator(
            TimingRepairConfig {
                strategy: RepairStrategy::Strict,
                ..Default::default()
            },
            input_tags,
        );

        let timestamps: Vec<u32> = results
            .iter()
            .filter_map(|item| match item {
                FlvData::Tag(tag) => Some(tag.timestamp_ms),
                _ => None,
            })
            .collect();
        assert_eq!(timestamps, vec![0, 0, 23, 46, 33, 66]);
    }

    #[test]
    fn audio_ahead_of_video_after_split_repairs_once_without_ping_pong() {
        // Reproduces an interleaved segment whose audio starts ~30 s ahead of
        // video after a split reset. Per-track deltas align audio onto video
        // once without pulling subsequent video tags into negative timestamps
        // and triggering alternating rebound/discontinuity corrections.
        let mut input = vec![create_test_header()];
        for i in 0..5u32 {
            input.push(create_video_tag(i * 42, i == 0));
        }
        for i in 0..5u32 {
            input.push(create_audio_tag(30_000 + i * 46));
        }
        for i in 5..10u32 {
            input.push(create_video_tag(i * 42, false));
        }
        for i in 5..10u32 {
            input.push(create_audio_tag(30_000 + i * 46));
        }

        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator =
            TimingRepairOperator::new(Arc::clone(&context), TimingRepairConfig::default());
        let mut results = Vec::new();
        for item in input {
            operator
                .process(&context, item, &mut |out| {
                    results.push(out);
                    Ok(())
                })
                .unwrap();
        }
        operator.finish(&context, &mut |_| Ok(())).unwrap();

        assert_eq!(operator.state.rebound_count, 0);
        assert_eq!(operator.state.discontinuity_count, 1);

        let video_ts: Vec<u32> = results
            .iter()
            .filter_map(|item| match item {
                FlvData::Tag(tag) if tag.is_video_tag() => Some(tag.timestamp_ms),
                _ => None,
            })
            .collect();
        let audio_ts: Vec<u32> = results
            .iter()
            .filter_map(|item| match item {
                FlvData::Tag(tag) if tag.is_audio_tag() => Some(tag.timestamp_ms),
                _ => None,
            })
            .collect();

        // Video stays untouched at 42 ms spacing; audio aligns cleanly once and
        // advances at 46 ms spacing without drifting or oscillating.
        assert_eq!(video_ts, vec![0, 42, 84, 126, 168, 210, 252, 294, 336, 378]);
        assert_eq!(
            audio_ts,
            vec![191, 237, 283, 329, 375, 421, 467, 513, 559, 605]
        );
    }

    #[test]
    fn sparse_video_frames_with_continuous_audio_stay_untouched_in_relaxed_mode() {
        // Low-FPS / VFR video (e.g. 1 fps keyframes > 1 s apart) interleaved with
        // continuous audio must not falsely trip Relaxed discontinuity detection.
        let mut input = vec![create_test_header(), create_video_tag(0, true)];
        for step in 0..34u32 {
            let ts = step * 64;
            if ts == 1024 {
                input.push(create_video_tag(1000, true));
            }
            input.push(create_audio_tag(ts));
        }
        // Video gap is 1112 ms (> 1000 ms max_discontinuity), but audio just emitted at 2112 ms.
        input.push(create_video_tag(2112, true));

        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator =
            TimingRepairOperator::new(Arc::clone(&context), TimingRepairConfig::default());
        let mut video_ts = Vec::new();
        for item in input {
            operator
                .process(&context, item, &mut |out| {
                    if let FlvData::Tag(tag) = out
                        && tag.is_video_tag()
                    {
                        video_ts.push(tag.timestamp_ms);
                    }
                    Ok(())
                })
                .unwrap();
        }
        operator.finish(&context, &mut |_| Ok(())).unwrap();

        assert_eq!(operator.state.discontinuity_count, 0);
        assert_eq!(operator.state.rebound_count, 0);
        assert_eq!(video_ts, vec![0, 1000, 2112]);
    }

    #[test]
    fn aac_sequence_header_updates_audio_interval_and_overrides_metadata() {
        use std::borrow::Cow;

        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = TimingRepairOperator::new(
            Arc::clone(&context),
            TimingRepairConfig {
                strategy: RepairStrategy::Strict,
                ..Default::default()
            },
        );

        let metadata_44k = || {
            let mut buf = Vec::new();
            amf0::Amf0Encoder::encode_string(&mut buf, "onMetaData").unwrap();
            amf0::Amf0Encoder::encode(
                &mut buf,
                &Amf0Value::Object(Cow::Owned(vec![(
                    Cow::Borrowed("audiosamplerate"),
                    Amf0Value::Number(44_100.0),
                )])),
            )
            .unwrap();
            FlvData::Tag(FlvTag::new(
                0,
                0,
                FlvTagType::ScriptData,
                false,
                bytes::Bytes::from(buf),
            ))
        };

        // 1. Legacy AAC-LC 22.05 kHz mono sequence header sets interval to 46 ms
        //    and cannot be overwritten by a subsequent 44.1 kHz onMetaData tag.
        let legacy_22k = FlvData::Tag(FlvTag::new(
            0,
            0,
            FlvTagType::Audio,
            false,
            bytes::Bytes::from_static(&[0xaf, 0x00, 0x13, 0x88]),
        ));
        for item in [create_test_header(), legacy_22k, metadata_44k()] {
            operator.process(&context, item, &mut |_| Ok(())).unwrap();
        }
        assert_eq!(operator.state.audio_sample_interval, 46);

        // 2. Enhanced RTMP mp4a 48 kHz sequence header updates interval to 21 ms.
        let enhanced_48k = FlvData::Tag(FlvTag::new(
            0,
            0,
            FlvTagType::Audio,
            false,
            bytes::Bytes::from_static(&[0x90, b'm', b'p', b'4', b'a', 0x11, 0x90]),
        ));
        operator
            .process(&context, enhanced_48k, &mut |_| Ok(()))
            .unwrap();
        assert_eq!(operator.state.audio_sample_interval, 21);

        // 3. A standalone non-AAC audio sequence header (Opus) releases the
        //    AAC-config lock so subsequent metadata can update the rate again.
        let enhanced_opus = FlvData::Tag(FlvTag::new(
            0,
            0,
            FlvTagType::Audio,
            false,
            bytes::Bytes::from_static(&[0x90, b'O', b'p', b'u', b's', 0x00]),
        ));
        for item in [enhanced_opus, metadata_44k()] {
            operator.process(&context, item, &mut |_| Ok(())).unwrap();
        }
        assert_eq!(operator.state.audio_sample_interval, 23);

        // 4. A new FLV header also resets the config lock.
        let legacy_22k_again = FlvData::Tag(FlvTag::new(
            0,
            0,
            FlvTagType::Audio,
            false,
            bytes::Bytes::from_static(&[0xaf, 0x00, 0x13, 0x88]),
        ));
        for item in [legacy_22k_again, create_test_header(), metadata_44k()] {
            operator.process(&context, item, &mut |_| Ok(())).unwrap();
        }
        assert_eq!(operator.state.audio_sample_interval, 23);
    }

    #[test]
    fn late_first_sequence_header_is_clamped_to_repaired_clock_while_zero_is_preserved() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator =
            TimingRepairOperator::new(Arc::clone(&context), TimingRepairConfig::default());
        let mut out = Vec::new();
        let mut emit = |item| {
            out.push(item);
            Ok(())
        };

        // Video runs to 62,422 ms, then jumps to 87,014 ms (repaired delta ~ -24,558 ms)
        // and reaches raw 120,975 ms (repaired ~ 96,417 ms) before audio first arrives.
        let late_audio_seq = FlvData::Tag(FlvTag::new(
            120_975,
            0,
            FlvTagType::Audio,
            false,
            bytes::Bytes::from_static(&[0xaf, 0x00, 0x13, 0x88]),
        ));
        let first_audio = FlvData::Tag(FlvTag::new(
            130_238,
            0,
            FlvTagType::Audio,
            false,
            bytes::Bytes::from_static(&[0xaf, 0x01, 0x01, 0x02]),
        ));
        for item in [
            create_test_header(),
            create_video_tag(0, true),
            create_video_tag(62_422, false),
            create_video_tag(87_014, false),
            create_video_tag(120_975, false),
            late_audio_seq,
            first_audio,
        ] {
            operator.process(&context, item, &mut emit).unwrap();
        }
        operator.finish(&context, &mut emit).unwrap();

        let audio_tags: Vec<&FlvTag> = out
            .iter()
            .filter_map(|item| match item {
                FlvData::Tag(tag) if tag.is_audio_tag() => Some(tag),
                _ => None,
            })
            .collect();
        assert_eq!(audio_tags.len(), 2);
        assert!(audio_tags[0].is_audio_sequence_header());
        assert!(
            audio_tags[0].timestamp_ms <= audio_tags[1].timestamp_ms,
            "late audio sequence header ({}ms) must not land after first audio frame ({}ms)",
            audio_tags[0].timestamp_ms,
            audio_tags[1].timestamp_ms
        );

        // A zero-timestamp audio sequence header after early video stays at 0 ms.
        let mut out_zero = Vec::new();
        let mut emit_zero = |item| {
            out_zero.push(item);
            Ok(())
        };
        let zero_audio_seq = FlvData::Tag(FlvTag::new(
            0,
            0,
            FlvTagType::Audio,
            false,
            bytes::Bytes::from_static(&[0xaf, 0x00, 0x13, 0x88]),
        ));
        for item in [
            create_test_header(),
            create_video_tag(0, true),
            create_video_tag(400, false),
            zero_audio_seq,
        ] {
            operator.process(&context, item, &mut emit_zero).unwrap();
        }
        let seq = out_zero
            .iter()
            .find_map(|item| match item {
                FlvData::Tag(tag) if tag.is_audio_sequence_header() => Some(tag),
                _ => None,
            })
            .unwrap();
        assert_eq!(seq.timestamp_ms, 0);
    }
}
