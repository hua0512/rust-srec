//! # FLV Processing Pipeline
//!
//! This module implements a processing pipeline for fixing and optimizing FLV (Flash Video) streams.
//! The pipeline consists of multiple operators that can transform, validate, and repair FLV data
//! to ensure proper playability and standards compliance.
//!
//! ## Pipeline Architecture
//!
//! Input → Defragment → HeaderCheck → Split → GopSort → TimeConsistency →
//!        TimingRepair → Limit → LateTrackSplit → TimeConsistency2 → ScriptKeyframesFiller → ScriptFilter → Output
//!
//! Each operator addresses specific issues that can occur in FLV streams:
//!
//! - **Defragment**: Handles fragmented streams by buffering and validating segments
//! - **HeaderCheck**: Ensures streams begin with a valid FLV header
//! - **Split**: Divides content at appropriate points for better playability
//! - **GopSort**: Ensures video tags are properly ordered by GOP (Group of Pictures)
//! - **TimeConsistency**: Maintains consistent timestamps throughout the stream
//! - **TimingRepair**: Fixes timestamp anomalies like negative values or jumps
//! - **Limit**: Enforces file size and duration limits
//! - **ScriptKeyframesFiller**: Prepares metadata for proper seeking by adding keyframe placeholders,
//!   inserting an onMetaData tag into segments that have none
//! - **ScriptFilter**: Removes or modifies problematic script tags

use std::sync::Arc;

use flv::data::FlvData;
use pipeline_common::{ChannelSpec, Pipeline, PipelineConfig, PipelineProvider, StreamerContext};

use crate::operators::{
    ContinuityMode, DefragmentOperator, DuplicateTagFilterConfig, DuplicateTagFilterOperator,
    GopSortOperator, HeaderCheckOperator, LateTrackSplitOperator, LimitConfig, LimitOperator,
    MIN_INTERVAL_BETWEEN_KEYFRAMES_MS, RepairStrategy, ScriptFillerConfig, ScriptFilterOperator,
    ScriptKeyframesFillerOperator, SequenceHeaderChangeMode, SplitOperator,
    TimeConsistencyOperator, TimingRepairConfig, TimingRepairOperator,
};

/// Default per-channel byte budget for FLV pipelines.
///
/// Sized above the 16,777,230-byte maximum encoded FLV tag (24-bit DataSize
/// plus 11-byte header and 4-byte PreviousTagSize) so a single max-size frame
/// never monopolises the channel while still bounding queued memory under
/// backpressure.
pub const DEFAULT_CHANNEL_BUDGET_BYTES: usize = 32 * 1024 * 1024;

const MAX_ENCODED_FLV_TAG_BYTES: usize = 0x00FF_FFFF + 11 + 4;
const _: () = assert!(DEFAULT_CHANNEL_BUDGET_BYTES >= MAX_ENCODED_FLV_TAG_BYTES);

/// Configuration options for the FLV processing pipeline
#[derive(Debug, Clone)]
pub struct FlvPipelineConfig {
    /// Whether to filter duplicate media tags. Disabled by default.
    pub duplicate_tag_filtering: bool,

    /// Configuration for duplicate media-tag filtering (used when
    /// `duplicate_tag_filtering` is enabled).
    pub duplicate_tag_filter_config: DuplicateTagFilterConfig,

    /// How to detect audio/video sequence-header changes that trigger a split.
    pub sequence_header_change_mode: SequenceHeaderChangeMode,

    /// Whether to drop semantically duplicate audio/video sequence headers.
    ///
    /// When enabled, the pipeline will suppress repeated AAC/AVC/HEVC sequence
    /// headers that carry the same codec configuration. This can reduce player
    /// stutter caused by redundant decoder re-initialization signals, but may
    /// reduce "mid-stream join" friendliness for live pipelines.
    pub drop_duplicate_sequence_headers: bool,

    /// Strategy for timestamp repair
    pub repair_strategy: RepairStrategy,

    /// Mode for timeline continuity
    pub continuity_mode: ContinuityMode,

    /// Configuration for keyframe index injection
    pub keyframe_index_config: Option<ScriptFillerConfig>,

    pub pipe_mode: bool,
}

impl Default for FlvPipelineConfig {
    fn default() -> Self {
        Self {
            duplicate_tag_filtering: false,
            duplicate_tag_filter_config: DuplicateTagFilterConfig::default(),
            sequence_header_change_mode: SequenceHeaderChangeMode::Crc32,
            drop_duplicate_sequence_headers: false,
            repair_strategy: RepairStrategy::Relaxed,
            continuity_mode: ContinuityMode::Reset,
            keyframe_index_config: Some(ScriptFillerConfig::default()),
            pipe_mode: false,
        }
    }
}

impl FlvPipelineConfig {
    /// Create a new builder for FlvPipelineConfig
    pub fn builder() -> FlvPipelineConfigBuilder {
        FlvPipelineConfigBuilder::new()
    }

    fn timing_repair_config(&self) -> TimingRepairConfig {
        TimingRepairConfig {
            strategy: self.repair_strategy,
            ..TimingRepairConfig::default()
        }
    }
}

pub struct FlvPipelineConfigBuilder {
    config: FlvPipelineConfig,
}

impl FlvPipelineConfigBuilder {
    pub fn new() -> Self {
        Self {
            config: FlvPipelineConfig::default(),
        }
    }

    pub fn duplicate_tag_filtering(mut self, duplicate_tag_filtering: bool) -> Self {
        self.config.duplicate_tag_filtering = duplicate_tag_filtering;
        self
    }

    pub fn duplicate_tag_filter_config(
        mut self,
        duplicate_tag_filter_config: DuplicateTagFilterConfig,
    ) -> Self {
        self.config.duplicate_tag_filter_config = duplicate_tag_filter_config;
        self
    }

    pub fn sequence_header_change_mode(
        mut self,
        sequence_header_change_mode: SequenceHeaderChangeMode,
    ) -> Self {
        self.config.sequence_header_change_mode = sequence_header_change_mode;
        self
    }

    pub fn drop_duplicate_sequence_headers(
        mut self,
        drop_duplicate_sequence_headers: bool,
    ) -> Self {
        self.config.drop_duplicate_sequence_headers = drop_duplicate_sequence_headers;
        self
    }

    pub fn repair_strategy(mut self, repair_strategy: RepairStrategy) -> Self {
        self.config.repair_strategy = repair_strategy;
        self
    }

    pub fn continuity_mode(mut self, continuity_mode: ContinuityMode) -> Self {
        self.config.continuity_mode = continuity_mode;
        self
    }

    pub fn keyframe_index_config(
        mut self,
        keyframe_index_config: Option<ScriptFillerConfig>,
    ) -> Self {
        self.config.keyframe_index_config = keyframe_index_config;
        self
    }

    /// Set pipe mode for the keyframe index config.
    /// When true, AMF0 processing is skipped since keyframe injection is not needed for pipe output.
    pub fn pipe_mode(mut self, pipe_mode: bool) -> Self {
        self.config.pipe_mode = pipe_mode;
        self
    }

    pub fn build(self) -> FlvPipelineConfig {
        self.config
    }
}

impl Default for FlvPipelineConfigBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// Main pipeline for processing FLV streams
pub struct FlvPipeline {
    context: Arc<StreamerContext>,
    config: FlvPipelineConfig,
    common_config: PipelineConfig,
}

impl FlvPipeline {
    pub fn channel_spec(item_capacity: usize) -> ChannelSpec<FlvData> {
        ChannelSpec::bytes(DEFAULT_CHANNEL_BUDGET_BYTES, FlvData::size)
            .with_item_capacity(item_capacity)
    }
}

impl PipelineProvider for FlvPipeline {
    type Item = FlvData;
    type Config = FlvPipelineConfig;

    fn with_config(
        context: Arc<StreamerContext>,
        common_config: &PipelineConfig,
        config: FlvPipelineConfig,
    ) -> Self {
        Self {
            context,
            config,
            common_config: common_config.clone(),
        }
    }

    /// Create and configure the pipeline with all necessary operators
    fn build_pipeline(&self) -> Pipeline<FlvData> {
        self.build_with_gop_sort(GopSortOperator::new(self.context.clone()))
    }
}

impl FlvPipeline {
    fn build_with_gop_sort(&self, gop_sort_operator: GopSortOperator) -> Pipeline<FlvData> {
        let context = Arc::clone(&self.context);
        let config = self.config.clone();

        // Create all operators with adapters
        let defrag_operator = DefragmentOperator::new(context.clone());
        let header_check_operator = HeaderCheckOperator::new(context.clone(), true, true);

        // Configure the limit operator
        let max_duration_ms = self
            .common_config
            .max_duration
            .map(|duration| u32::try_from(duration.as_millis()).unwrap_or(u32::MAX));
        let limit_config = LimitConfig {
            max_size_bytes: if self.common_config.max_file_size > 0 {
                Some(self.common_config.max_file_size)
            } else {
                None
            },
            max_duration_ms,
            split_at_keyframes_only: true,
            on_split: None,
        };
        let limit_operator = LimitOperator::with_config(context.clone(), limit_config);

        // Create remaining operators
        let timing_repair_operator =
            TimingRepairOperator::new(context.clone(), config.timing_repair_config());
        let split_operator = SplitOperator::with_config(
            context.clone(),
            config.sequence_header_change_mode,
            config.drop_duplicate_sequence_headers,
        );

        let duplicate_tag_filter_operator = if config.duplicate_tag_filtering {
            Some(DuplicateTagFilterOperator::with_config(
                context.clone(),
                config.duplicate_tag_filter_config.clone(),
            ))
        } else {
            None
        };
        let time_consistency_operator =
            TimeConsistencyOperator::new(context.clone(), config.continuity_mode);
        let time_consistency_operator_2 =
            TimeConsistencyOperator::new(context.clone(), config.continuity_mode);

        // Determine if we're in pipe mode - skip script-related operators and
        // late-track splitting (PipeFlvStrategy closes the pipe on a second header).
        let is_pipe_mode = config.pipe_mode;

        let late_track_split_operator =
            (!is_pipe_mode).then(|| LateTrackSplitOperator::new(context.clone()));

        // Create the KeyframeIndexInjector operator if enabled and not in pipe mode
        let keyframe_index_operator = if !is_pipe_mode && config.keyframe_index_config.is_some() {
            config.keyframe_index_config.map(|mut filler_config| {
                if let Some(max_duration_ms) = max_duration_ms {
                    filler_config.keyframe_duration_ms =
                        max_duration_ms.max(MIN_INTERVAL_BETWEEN_KEYFRAMES_MS);
                }
                ScriptKeyframesFillerOperator::new(context.clone(), filler_config)
            })
        } else {
            None
        };

        // Create the ScriptFilter operator only if not in pipe mode
        let script_filter_operator = if !is_pipe_mode {
            Some(ScriptFilterOperator::new(context.clone()))
        } else {
            None
        };

        // Build the synchronous pipeline
        let mut sync_pipeline = pipeline_common::Pipeline::new(context.clone())
            .add_processor(defrag_operator)
            .add_processor(header_check_operator)
            .add_processor(split_operator)
            .add_processor(gop_sort_operator);

        if let Some(op) = duplicate_tag_filter_operator {
            sync_pipeline = sync_pipeline.add_processor(op);
        }

        sync_pipeline = sync_pipeline
            .add_processor(time_consistency_operator)
            .add_processor(timing_repair_operator)
            .add_processor(limit_operator);

        if let Some(late_track_op) = late_track_split_operator {
            sync_pipeline = sync_pipeline.add_processor(late_track_op);
        }

        sync_pipeline = sync_pipeline.add_processor(time_consistency_operator_2);

        // Add keyframe filler
        if let Some(keyframe_op) = keyframe_index_operator {
            sync_pipeline = sync_pipeline.add_processor(keyframe_op);
        }

        // Add script filter
        if let Some(script_filter_op) = script_filter_operator {
            sync_pipeline.add_processor(script_filter_op)
        } else {
            sync_pipeline
        }
    }
}

#[cfg(test)]
/// Tests for the FLV processing pipeline
mod test {
    use std::time::Duration;

    use bytes::Bytes;
    use flv::{FlvHeader, FlvTag, FlvTagType, SplitReason};
    use pipeline_common::{CancellationToken, PipelineError};

    use super::*;
    use crate::test_utils::fixtures::{
        AAC_LC_CONFIG, AAC_LC_SILENCE, AV1_CODEC_CONFIG, AV1_KEYFRAME, AVC_CONFIG_16X16,
        AVC_IDR_16X16, AVC_P_16X16,
    };
    use crate::test_utils::{create_audio_sequence_header, create_script_tag};

    /// Duration of one 1024-sample AAC frame at 44.1 kHz, rounded down.
    const AAC_FRAME_MS: u32 = 23;

    fn tag(timestamp: u32, kind: FlvTagType, data: &'static [u8]) -> FlvData {
        FlvData::Tag(FlvTag::new(
            timestamp,
            0,
            kind,
            false,
            Bytes::from_static(data),
        ))
    }

    fn aac_silence(timestamp: u32) -> FlvData {
        tag(timestamp, FlvTagType::Audio, AAC_LC_SILENCE)
    }

    fn run_pipeline_with_scripts(
        common: &PipelineConfig,
        config: FlvPipelineConfig,
        input: impl IntoIterator<Item = FlvData>,
    ) -> Vec<FlvData> {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let pipeline = FlvPipeline::with_config(context, common, config).build_pipeline();
        let mut output = Vec::new();
        pipeline
            .run(input.into_iter().map(Ok::<_, PipelineError>), &mut |item| {
                output.push(item.unwrap())
            })
            .unwrap();
        output
    }

    /// Runs the pipeline and drops script tags from the output, so tests about
    /// media can compare against inputs without onMetaData.
    fn run_pipeline(
        common: &PipelineConfig,
        config: FlvPipelineConfig,
        input: impl IntoIterator<Item = FlvData>,
    ) -> Vec<FlvData> {
        let mut output = run_pipeline_with_scripts(common, config, input);
        output.retain(|item| !matches!(item, FlvData::Tag(tag) if tag.is_script_tag()));
        output
    }

    #[test]
    fn duplicate_filtering_is_disabled_until_explicitly_enabled() {
        let mut unique = vec![FlvData::Header(FlvHeader::new(true, false))];
        unique.extend((0..12).map(|frame| aac_silence(frame * AAC_FRAME_MS)));
        let mut input = vec![unique[0].clone()];
        for tag in &unique[1..] {
            input.extend([tag.clone(), tag.clone()]);
        }
        let enabled = FlvPipelineConfig::builder()
            .duplicate_tag_filtering(true)
            .build();
        for (config, expected) in [
            (FlvPipelineConfig::default(), input.clone()),
            (enabled, unique),
        ] {
            assert_eq!(
                run_pipeline(&PipelineConfig::default(), config, input.clone()),
                expected
            );
        }
    }

    #[test]
    fn replay_removal_follows_stream_time_across_delivery_pauses() {
        // 10 fps video with one PCM audio packet per frame and a keyframe every
        // 10 frames. GOP sorting upstream releases each GOP when the next
        // keyframe arrives, so the filter receives the stream in bursts.
        const FRAMES_PER_GOP: u16 = 10;
        const TAGS_PER_GOP: usize = 2 * FRAMES_PER_GOP as usize;
        const FRAME_MS: u32 = 100;
        // Output timestamps start at 0, so expectations omit this source offset.
        const SOURCE_START_MS: u32 = 10_000;

        let frame = |timestamp, index: u16| {
            let video = if index.is_multiple_of(FRAMES_PER_GOP) {
                AVC_IDR_16X16
            } else {
                AVC_P_16X16
            };
            let [lo, hi] = index.to_le_bytes();
            [
                tag(timestamp, FlvTagType::Video, video),
                FlvData::Tag(FlvTag::new(
                    timestamp,
                    0,
                    FlvTagType::Audio,
                    false,
                    Bytes::from(vec![0x3f, lo, hi, lo, hi]),
                )),
            ]
        };
        let frames = |start: u32, indexes: std::ops::Range<u16>| {
            indexes
                .flat_map(move |i| frame(start + u32::from(i) * FRAME_MS, i))
                .collect::<Vec<_>>()
        };
        let init = vec![
            FlvData::Header(FlvHeader::new(true, true)),
            tag(0, FlvTagType::Video, AVC_CONFIG_16X16),
        ];
        // Three GOPs, the same three GOPs replayed from timestamp 0, then a
        // fourth GOP of new content.
        let original = 0..3 * FRAMES_PER_GOP;
        let new_content = original.end..original.end + FRAMES_PER_GOP;
        // The source has sent two replayed GOPs. GOP sorting still holds the
        // second until the next keyframe, so the pause falls between the
        // filter receiving replayed GOPs one and two.
        let pause_before = init.len() + 5 * TAGS_PER_GOP;
        let input = [
            init.clone(),
            frames(SOURCE_START_MS, original.clone()),
            frames(0, original),
            frames(SOURCE_START_MS, new_content.clone()),
        ]
        .concat();
        let expected = [init, frames(0, 0..new_content.end)].concat();

        let config = FlvPipelineConfig::builder()
            .duplicate_tag_filtering(true)
            .duplicate_tag_filter_config(DuplicateTagFilterConfig {
                enable_replay_offset_matching: true,
                ..Default::default()
            })
            .build();
        let input = input.into_iter().enumerate().map(|(index, item)| {
            if index == pause_before {
                // Longer than the filter's 500 ms replay gap, measured on the
                // wall clock. The replay must survive because stream time is
                // continuous.
                std::thread::sleep(Duration::from_millis(600));
            }
            item
        });
        assert_eq!(
            run_pipeline(&PipelineConfig::default(), config, input),
            expected
        );
    }

    #[test]
    fn repeated_sequence_headers_preserve_media_timestamps() {
        // A resent header carries timestamp 0 after media has advanced. It
        // must not be treated as a timestamp jump that shifts later frames.
        let frame_ts = |frame: u32| frame * 1_024_000 / 44_100;
        let input = [
            vec![
                FlvData::Header(FlvHeader::new(true, false)),
                create_audio_sequence_header(0, 0x12),
            ],
            (0..10).map(|frame| aac_silence(frame_ts(frame))).collect(),
            vec![create_audio_sequence_header(0, 0x12)],
            (10..12).map(|frame| aac_silence(frame_ts(frame))).collect(),
        ]
        .concat();
        assert_eq!(
            run_pipeline(
                &PipelineConfig::default(),
                FlvPipelineConfig::default(),
                input.clone()
            ),
            input
        );
    }

    #[test]
    fn duration_splits_reinject_av1_mpeg2_configuration() {
        const SPLIT_MS: u32 = 1000;
        let common = PipelineConfig {
            max_duration: Some(Duration::from_millis(SPLIT_MS.into())),
            ..PipelineConfig::default()
        };
        // AV1 sequence start (packet type 5) with the MPEG-2 descriptor wrapper
        // (tag 0x80, length 4) that FFmpeg/libaom-av1 emits before the av1C record.
        let sequence_start = [&b"\x95av01\x80\x04"[..], AV1_CODEC_CONFIG].concat();
        let init = vec![
            FlvData::Header(FlvHeader::new(false, true)),
            FlvData::Tag(FlvTag::new(
                0,
                0,
                FlvTagType::Video,
                false,
                Bytes::from(sequence_start),
            )),
        ];
        let mut input = init.clone();
        let mut expected = init.clone();
        for timestamp in (0..=SPLIT_MS + 200).step_by(100) {
            input.push(tag(timestamp, FlvTagType::Video, AV1_KEYFRAME));
            if timestamp == SPLIT_MS {
                expected.push(FlvData::Split(SplitReason::DurationLimit));
                expected.extend(init.clone());
            }
            // The second file restarts its timeline at the split.
            let output_ts = if timestamp >= SPLIT_MS {
                timestamp - SPLIT_MS
            } else {
                timestamp
            };
            expected.push(tag(output_ts, FlvTagType::Video, AV1_KEYFRAME));
        }
        assert_eq!(
            run_pipeline(&common, FlvPipelineConfig::default(), input),
            expected
        );
    }

    #[test]
    fn partial_gop_flush_keeps_leading_audio_with_the_next_duration_segment() {
        let init = [
            FlvData::Header(FlvHeader::new(true, true)),
            tag(0, FlvTagType::Video, AVC_CONFIG_16X16),
            tag(0, FlvTagType::Audio, AAC_LC_CONFIG),
        ];
        let key = |ts| tag(ts, FlvTagType::Video, AVC_IDR_16X16);
        let inter = |ts| tag(ts, FlvTagType::Video, AVC_P_16X16);
        // The audio at and after 200 ms belongs with the next keyframe,
        // even when a byte flush precedes the remaining inter frames.
        let mut input = init.to_vec();
        input.extend([key(0), aac_silence(20), aac_silence(100), aac_silence(200)]);
        let cap = input[init.len()..].iter().map(FlvData::size).sum::<usize>();
        input.extend([
            aac_silence(220),
            inter(40),
            inter(80),
            inter(120),
            inter(160),
            key(200),
            inter(240),
        ]);

        let mut expected = init.to_vec();
        expected.extend([
            key(0),
            aac_silence(20),
            inter(40),
            inter(80),
            aac_silence(100),
            inter(120),
            inter(160),
            FlvData::Split(SplitReason::DurationLimit),
        ]);
        expected.extend(init);
        expected.extend([key(0), aac_silence(0), aac_silence(20), inter(40)]);

        // Either the final early audio packet or the first inter frame can trigger the flush.
        for budget in [cap, cap + aac_silence(220).size()] {
            let context = StreamerContext::arc_new(CancellationToken::new());
            let common = PipelineConfig::builder()
                .max_duration(Duration::from_millis(100))
                .build();
            let pipeline =
                FlvPipeline::with_config(context.clone(), &common, FlvPipelineConfig::default())
                    .build_with_gop_sort(GopSortOperator::with_max_gop_bytes(context, budget));
            let mut output = Vec::new();
            pipeline
                .run(
                    input.iter().cloned().map(Ok::<_, PipelineError>),
                    &mut |item| {
                        output.push(item.unwrap());
                    },
                )
                .unwrap();
            output.retain(|item| !matches!(item, FlvData::Tag(tag) if tag.is_script_tag()));
            assert_eq!(output, expected, "budget {budget}");
        }
    }

    #[test]
    fn multitrack_keyframe_keeps_early_audio_on_the_new_timeline() {
        // Enhanced RTMP OneTrack, AVC, track 0. CodedFramesX omits the zero CTS.
        let video = |ts, raw: &[u8]| {
            let frame = if raw[0] == 0x17 { 0x96 } else { 0xa6 };
            let packet = if raw[1] == 0 { 0 } else { 3 };
            let mut data = vec![frame, packet];
            data.extend_from_slice(b"avc1\0");
            data.extend_from_slice(&raw[5..]);
            FlvData::Tag(FlvTag::new(
                ts,
                0,
                FlvTagType::Video,
                false,
                Bytes::from(data),
            ))
        };
        let init = [
            FlvData::Header(FlvHeader::new(true, true)),
            video(0, AVC_CONFIG_16X16),
            tag(0, FlvTagType::Audio, AAC_LC_CONFIG),
        ];
        let mut input = init.to_vec();
        input.extend([
            video(0, AVC_IDR_16X16),
            aac_silence(20),
            video(40, AVC_P_16X16),
            aac_silence(200),
            aac_silence(220),
            video(160, AVC_P_16X16),
            video(200, AVC_IDR_16X16),
            aac_silence(243),
        ]);
        let common = PipelineConfig::builder()
            .max_duration(Duration::from_millis(150))
            .build();
        let out = run_pipeline(&common, FlvPipelineConfig::default(), input);
        let mut expected = init.to_vec();
        expected.extend([
            video(0, AVC_IDR_16X16),
            aac_silence(20),
            video(40, AVC_P_16X16),
            video(160, AVC_P_16X16),
            FlvData::Split(SplitReason::DurationLimit),
        ]);
        expected.extend(init);
        expected.extend([
            video(0, AVC_IDR_16X16),
            aac_silence(0),
            aac_silence(20),
            aac_silence(43),
        ]);
        assert_eq!(out, expected);
    }

    #[test]
    fn mid_gop_config_changes_apply_before_media_and_rotate_at_the_next_keyframe() {
        let header = FlvData::Header(FlvHeader::new(true, true));
        let video = |ts, payload| tag(ts, FlvTagType::Video, payload);
        let audio = |ts, payload| tag(ts, FlvTagType::Audio, payload);
        let new_audio = b"\xaf\0\x11\x90"; // AAC-LC, 48 kHz stereo
        let config = video(0, AVC_CONFIG_16X16);
        let mut updated = AVC_CONFIG_16X16.to_vec();
        // Raise level_idc from 1.0 to 1.1 in both the record and its SPS.
        updated[8] = 11;
        updated[16] = 11;
        let new_video = |ts| {
            FlvData::Tag(FlvTag::new(
                ts,
                0,
                FlvTagType::Video,
                false,
                Bytes::copy_from_slice(&updated),
            ))
        };
        for (change_audio, change_video) in [(true, false), (false, true), (true, true)] {
            let mut input = vec![
                header.clone(),
                config.clone(),
                audio(0, AAC_LC_CONFIG),
                video(0, AVC_IDR_16X16),
                aac_silence(20),
            ];
            if change_audio {
                input.push(audio(40, new_audio));
            }
            input.push(aac_silence(40));
            if change_video {
                input.push(new_video(60));
            }
            input.extend([video(80, AVC_P_16X16), aac_silence(100)]);
            let previous = input.clone();
            input.extend([
                video(120, AVC_IDR_16X16),
                aac_silence(140),
                video(160, AVC_P_16X16),
            ]);
            let out = run_pipeline(
                &PipelineConfig::default(),
                FlvPipelineConfig::default(),
                input,
            );
            assert_eq!(&out[..previous.len()], &previous);
            let mut rest = &out[previous.len()..];
            if change_video {
                assert!(matches!(
                    rest[0],
                    FlvData::Split(SplitReason::VideoCodecChange { .. })
                ));
                rest = &rest[1..];
            }
            if change_audio {
                assert!(matches!(
                    rest[0],
                    FlvData::Split(SplitReason::AudioCodecChange { .. })
                ));
                rest = &rest[1..];
            }
            assert_eq!(
                rest,
                &[
                    header.clone(),
                    if change_video {
                        new_video(0)
                    } else {
                        config.clone()
                    },
                    audio(
                        0,
                        if change_audio {
                            new_audio
                        } else {
                            AAC_LC_CONFIG
                        }
                    ),
                    video(0, AVC_IDR_16X16),
                    aac_silence(20),
                    video(40, AVC_P_16X16)
                ]
            );
        }
    }

    #[test]
    fn timeline_restart_below_cached_frames_keeps_advancing_and_splits() {
        // A reconnect that first replays a few cached frames from the old
        // timeline, then restarts the live timeline near zero: far below the
        // cached frames, or only about 500 ms below them.
        const FRAME_MS: u32 = 40;
        const FRAMES_PER_GOP: u32 = 25;
        const LIMIT_MS: u32 = 2_000;
        const LIVE_FRAMES: u32 = 5 * FRAMES_PER_GOP;
        let common = PipelineConfig {
            max_duration: Some(Duration::from_millis(LIMIT_MS.into())),
            ..PipelineConfig::default()
        };
        let frame = |timestamp: u32, keyframe: bool| {
            let video = if keyframe { AVC_IDR_16X16 } else { AVC_P_16X16 };
            [
                tag(timestamp, FlvTagType::Video, video),
                aac_silence(timestamp),
            ]
        };
        for cached_start_ms in [5_000_000, 500] {
            let mut input = vec![
                FlvData::Header(FlvHeader::new(true, true)),
                tag(0, FlvTagType::Video, AVC_CONFIG_16X16),
                create_audio_sequence_header(0, 0x12),
            ];
            input.extend((0..8).flat_map(|i| frame(cached_start_ms + i * FRAME_MS, i == 0)));
            input.extend(
                (0..LIVE_FRAMES)
                    .flat_map(|i| frame(i * FRAME_MS, i.is_multiple_of(FRAMES_PER_GOP))),
            );

            let output = run_pipeline(&common, FlvPipelineConfig::default(), input);

            let mut segments: Vec<Vec<&FlvTag>> = Vec::new();
            for item in &output {
                match item {
                    FlvData::Header(_) => segments.push(Vec::new()),
                    FlvData::Tag(tag)
                        if tag.is_video_tag()
                            && !tag.is_video_sequence_header()
                            && let Some(segment) = segments.last_mut() =>
                    {
                        segment.push(tag)
                    }
                    _ => {}
                }
            }
            // The first restarted frame follows the last cached one by one frame.
            assert_eq!(
                segments[0][8].timestamp_ms - segments[0][7].timestamp_ms,
                FRAME_MS
            );
            for (index, segment) in segments.iter().enumerate() {
                let timestamps: Vec<u32> = segment.iter().map(|tag| tag.timestamp_ms).collect();
                assert!(
                    timestamps.windows(2).all(|pair| pair[0] < pair[1]),
                    "cached start {cached_start_ms}, segment {index}: video must advance: {timestamps:?}"
                );
            }
            let split_count = output
                .iter()
                .filter(|item| matches!(item, FlvData::Split(SplitReason::DurationLimit)))
                .count();
            assert_eq!(
                split_count,
                (LIVE_FRAMES * FRAME_MS / LIMIT_MS) as usize,
                "the duration limit must split the restarted timeline"
            );
        }
    }

    #[test]
    fn stream_starting_below_zero_matches_the_unshifted_stream() {
        // FLV timestamps are signed, and encoders that start on a B-frame
        // write the first tags slightly below zero. Audio follows video by
        // 66 ms, so the shifted stream starts with video at -66 ms and audio
        // at 0 ms. The recording must not depend on where the source starts.
        const FRAME_MS: i32 = 40;
        const AUDIO_LAG_MS: i32 = 66;
        const FRAMES_PER_GOP: i32 = 25;
        let stream = |shift: i32| {
            let tag_at =
                |timestamp: i32, kind, data| (timestamp, tag(timestamp as u32, kind, data));
            let mut media = Vec::new();
            for i in 0..3 * FRAMES_PER_GOP {
                let video = if i % FRAMES_PER_GOP == 0 {
                    AVC_IDR_16X16
                } else {
                    AVC_P_16X16
                };
                let timestamp = shift + i * FRAME_MS;
                media.push(tag_at(timestamp, FlvTagType::Video, video));
                media.push(tag_at(
                    timestamp + AUDIO_LAG_MS,
                    FlvTagType::Audio,
                    AAC_LC_SILENCE,
                ));
            }
            // Interleave by time, video first on ties, as a muxer writes it.
            media.sort_by_key(|(timestamp, _)| *timestamp);
            let mut input = vec![
                FlvData::Header(FlvHeader::new(true, true)),
                tag_at(shift, FlvTagType::Video, AVC_CONFIG_16X16).1,
                tag_at(shift, FlvTagType::Audio, AAC_LC_CONFIG).1,
            ];
            input.extend(media.into_iter().map(|(_, tag)| tag));
            input
        };
        let expected = stream(0);
        for shift in [0, -AUDIO_LAG_MS] {
            assert_eq!(
                run_pipeline(
                    &PipelineConfig::default(),
                    FlvPipelineConfig::default(),
                    stream(shift)
                ),
                expected,
                "shift {shift} ms"
            );
        }
    }

    #[test]
    fn repair_strategy_defaults_to_relaxed_and_forwards_overrides() {
        let mut input = vec![
            FlvData::Header(FlvHeader::new(true, false)),
            create_audio_sequence_header(0, 0x12),
        ];
        let before_gap: Vec<u32> = (0..10).map(|frame| frame * AAC_FRAME_MS).collect();
        let last_before_gap = before_gap[9];
        input.extend(before_gap.into_iter().map(aac_silence));
        input.extend([500, 523].map(aac_silence));

        // Relaxed repair keeps the ~300 ms gap; strict repair closes it so the
        // next frame follows the last one by one AAC frame.
        let closed = [1, 2].map(|n| last_before_gap + n * AAC_FRAME_MS);
        let strict = FlvPipelineConfig::builder()
            .repair_strategy(RepairStrategy::Strict)
            .build();
        for (config, tail) in [(FlvPipelineConfig::default(), [500, 523]), (strict, closed)] {
            let mut expected = input[..input.len() - 2].to_vec();
            expected.extend(tail.map(aac_silence));
            assert_eq!(
                run_pipeline(&PipelineConfig::default(), config, input.clone()),
                expected
            );
        }
    }

    #[test]
    fn every_segment_opens_with_one_onmetadata_carrying_a_keyframe_index() {
        // Every output file needs one onMetaData ahead of the decoder
        // configuration and media, with a keyframe index for the writer to fill
        // in when the file closes. A source without one gets a minimal tag; a
        // source that sends one just after its first keyframe keeps its own.
        const FRAME_MS: u32 = 100;
        const SPLIT_MS: u32 = 1_000;
        let common = PipelineConfig {
            max_duration: Some(Duration::from_millis(SPLIT_MS.into())),
            ..PipelineConfig::default()
        };
        let source_width = 1920.0;
        for source_metadata in [None, Some(create_script_tag(0, false))] {
            let mut input = vec![
                FlvData::Header(FlvHeader::new(true, true)),
                tag(0, FlvTagType::Video, AVC_CONFIG_16X16),
                create_audio_sequence_header(0, 0x12),
            ];
            for frame in 0..=2 * SPLIT_MS / FRAME_MS {
                input.push(tag(frame * FRAME_MS, FlvTagType::Video, AVC_IDR_16X16));
                if frame == 0 {
                    input.extend(source_metadata.clone());
                }
            }

            let output = run_pipeline_with_scripts(&common, FlvPipelineConfig::default(), input);

            let mut segments: Vec<Vec<&FlvTag>> = Vec::new();
            for item in &output {
                match item {
                    FlvData::Header(_) => segments.push(Vec::new()),
                    FlvData::Tag(tag) => segments.last_mut().unwrap().push(tag),
                    _ => {}
                }
            }
            assert_eq!(segments.len(), 3);
            for (index, segment) in segments.iter().enumerate() {
                let case = if source_metadata.is_some() {
                    "with source metadata"
                } else {
                    "without source metadata"
                };
                let scripts: Vec<usize> = (0..segment.len())
                    .filter(|&i| segment[i].is_script_tag())
                    .collect();
                assert_eq!(
                    scripts,
                    [0],
                    "{case}: segment {index} needs one leading script tag"
                );
                let script = flv::script::ScriptData::demux(&mut std::io::Cursor::new(
                    segment[0].data().clone(),
                ))
                .unwrap();
                assert_eq!(script.name, crate::constants::AMF0_ON_METADATA);
                let properties = script.data[0].as_object_properties().unwrap();
                assert!(
                    properties.iter().any(|(key, _)| key == "keyframes"),
                    "{case}: segment {index} onMetaData lacks a keyframe index"
                );
                let width = properties
                    .iter()
                    .find(|(key, _)| key == "width")
                    .and_then(|(_, value)| value.as_number());
                if source_metadata.is_some() {
                    assert_eq!(
                        width,
                        Some(source_width),
                        "{case}: segment {index} lost the source onMetaData"
                    );
                }
            }
        }
    }

    #[test]
    fn late_audio_after_limit_rotation_during_silence_splits_and_rebases_while_pipe_mode_skips() {
        // Segment 0 runs 10 s with A/V and hits a 10 s duration limit into
        // Segment 1 while audio is muted. Segment 1 runs 5 s video-only (< 10 s
        // limit, > 4.5 s late-track threshold) before audio returns ->
        // LateTrackSplitOperator must split Segment 2 cleanly at the next
        // keyframe (t = 16 s) with both sequence headers and timeline rebased to 0 ms.
        let mut input = vec![
            FlvData::Header(FlvHeader::new(true, true)),
            tag(0, FlvTagType::Video, AVC_CONFIG_16X16),
            tag(0, FlvTagType::Audio, AAC_LC_CONFIG),
        ];
        // Segment 0: 0..10_000ms with A/V (keyframe every 1000ms).
        for step in 0..100 {
            let ts = step * 100;
            let video = if step % 10 == 0 {
                AVC_IDR_16X16
            } else {
                AVC_P_16X16
            };
            input.push(tag(ts, FlvTagType::Video, video));
            input.push(aac_silence(ts));
        }
        // Segment 1 (opened by LimitOperator at ts=10_000ms): 10_000..15_000ms video-only.
        for step in 100..150 {
            let ts = step * 100;
            let video = if step % 10 == 0 {
                AVC_IDR_16X16
            } else {
                AVC_P_16X16
            };
            input.push(tag(ts, FlvTagType::Video, video));
        }
        // Audio resumes at 15_000ms (5 s into Segment 1), followed by keyframe at 16_000ms.
        input.push(aac_silence(15_000));
        for step in 150..=165 {
            let ts = step * 100;
            let video = if step % 10 == 0 {
                AVC_IDR_16X16
            } else {
                AVC_P_16X16
            };
            input.push(tag(ts, FlvTagType::Video, video));
            if step >= 160 {
                input.push(aac_silence(ts));
            }
        }

        let common = PipelineConfig {
            max_duration: Some(Duration::from_secs(10)),
            ..PipelineConfig::default()
        };
        let out = run_pipeline_with_scripts(&common, FlvPipelineConfig::default(), input.clone());

        let split_reasons: Vec<&SplitReason> = out
            .iter()
            .filter_map(|item| match item {
                FlvData::Split(reason) => Some(reason),
                _ => None,
            })
            .collect();
        assert!(
            split_reasons
                .iter()
                .any(|r| matches!(r, SplitReason::StreamStructureChange { .. })),
            "expected StreamStructureChange split for late audio after limit rotation, got: {split_reasons:?}"
        );

        // Find the segment opened by StreamStructureChange and verify it opens
        // with onMetaData, both sequence headers, and rebased keyframe + audio at 0ms.
        let split_idx = out
            .iter()
            .position(|item| {
                matches!(
                    item,
                    FlvData::Split(SplitReason::StreamStructureChange { .. })
                )
            })
            .unwrap();
        assert!(matches!(out[split_idx + 1], FlvData::Header(ref h) if h.has_audio && h.has_video));
        let seg_tags: Vec<&FlvTag> = out[split_idx + 2..]
            .iter()
            .take_while(|item| !matches!(item, FlvData::Header(_) | FlvData::Split(_)))
            .filter_map(|item| match item {
                FlvData::Tag(tag) => Some(tag),
                _ => None,
            })
            .collect();
        assert!(seg_tags[0].is_script_tag());
        assert_eq!(seg_tags[0].timestamp_ms, 0);
        assert!(seg_tags[1].is_video_sequence_header());
        assert_eq!(seg_tags[1].timestamp_ms, 0);
        assert!(seg_tags[2].is_audio_sequence_header());
        assert_eq!(seg_tags[2].timestamp_ms, 0);
        assert!(seg_tags[3].is_key_frame_nalu());
        assert_eq!(seg_tags[3].timestamp_ms, 0);
        assert!(seg_tags[4].is_audio_tag() && seg_tags[4].is_coded_media());
        assert_eq!(seg_tags[4].timestamp_ms, 0);

        // Pipe mode must NOT emit a StreamStructureChange split.
        let pipe_out = run_pipeline(
            &PipelineConfig::default(),
            FlvPipelineConfig::builder().pipe_mode(true).build(),
            input,
        );
        assert!(!pipe_out.iter().any(|item| matches!(
            item,
            FlvData::Split(SplitReason::StreamStructureChange { .. })
        )));
    }
}
