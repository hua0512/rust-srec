//! # LateTrackSplitOperator
//!
//! Splits an FLV segment when a previously absent audio or video track starts
//! sending coded media frames after the current segment has already grown past
//! safe demuxer probe limits.
//!
//! ## Rationale
//!
//! FLV has no file-level track table (`moov`/`Tracks`/`PMT`): demuxers probe
//! sequentially from the start of the file up to bounded byte and duration
//! limits (FFmpeg defaults: `probesize = 5,000,000` bytes and
//! `analyzeduration = 5,000,000` µs). Even if an audio sequence header is
//! present at `t = 0`, implicit-signaling codecs such as HE-AACv2 require
//! actual coded audio media frames inside the probe window to resolve sample
//! format and channel layout.
//!
//! This operator tracks per-segment wire bytes, repaired media duration, and
//! per-track coded-media presence using streaming counters (no extra tag
//! buffering). When a missing track's first coded media frame arrives after
//! either threshold has been crossed, it splits at a playable video keyframe
//! boundary and re-injects the FLV header, `onMetaData`, and both sequence
//! headers so the new segment opens with both tracks immediately probeable.

use std::sync::Arc;

use flv::data::FlvData;
use flv::script::ScriptData;
use flv::tag::FlvTag;
use pipeline_common::{PipelineError, Processor, SplitReason, StreamerContext};
use tracing::{debug, info};

use crate::operators::segment_reinject::SegmentInitCache;

/// Bytes of the FLV `PreviousTagSize` field that follows every tag on disk.
const PREVIOUS_TAG_SIZE_FIELD: u64 = 4;

/// Default single-track byte threshold (4 MiB = 4,194,304 bytes).
///
/// Sits below FFmpeg's 5,000,000-byte default `probesize` with ~680 KB of
/// headroom after `ScriptKeyframesFillerOperator`'s ~120 KB `onMetaData`
/// reservation, while tolerating normal and high-bitrate 4K startup A/V skew.
pub const DEFAULT_LATE_TRACK_SPLIT_BYTES: u64 = 4 * 1024 * 1024;

/// Default single-track media duration threshold (4.5 seconds).
///
/// Sits below FFmpeg's 5,000 ms default `analyzeduration` cliff (enforced on
/// headers that omit the late track flag or whenever callers pass an explicit
/// 5 s analyze duration), while remaining well above normal CDN/native startup
/// delays.
pub const DEFAULT_LATE_TRACK_SPLIT_DURATION_MS: u32 = 4_500;

/// Configuration for [`LateTrackSplitOperator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LateTrackSplitConfig {
    /// Maximum single-track wire bytes before a newly arriving second track
    /// triggers a segment split.
    pub max_single_track_bytes: u64,
    /// Maximum single-track media duration (ms) before a newly arriving second
    /// track triggers a segment split.
    pub max_single_track_duration_ms: u32,
}

impl Default for LateTrackSplitConfig {
    fn default() -> Self {
        Self {
            max_single_track_bytes: DEFAULT_LATE_TRACK_SPLIT_BYTES,
            max_single_track_duration_ms: DEFAULT_LATE_TRACK_SPLIT_DURATION_MS,
        }
    }
}

#[derive(Default)]
struct SegmentState {
    cache: SegmentInitCache,
    /// Wire bytes emitted since the first coded media tag while only one track
    /// has emitted coded media. Excluding pre-media script/config tags prevents
    /// a large upstream `onMetaData` (which downstream `ScriptKeyframesFiller`
    /// replaces) from tripping the byte threshold before media even starts.
    single_track_bytes: u64,
    single_track_media_tags: u64,
    first_content_timestamp: Option<u32>,
    max_timestamp: u32,
    video_media_started: bool,
    audio_media_started: bool,
    pending_split_description: Option<String>,
}

impl SegmentState {
    fn reset_for_new_segment(&mut self) {
        self.single_track_bytes = 0;
        self.single_track_media_tags = 0;
        self.first_content_timestamp = None;
        self.max_timestamp = 0;
        self.video_media_started = false;
        self.audio_media_started = false;
        self.pending_split_description = None;
    }

    fn is_single_track_active(&self) -> bool {
        self.video_media_started ^ self.audio_media_started
    }

    fn record_timestamp(&mut self, timestamp_ms: u32) {
        match self.first_content_timestamp {
            None => {
                self.first_content_timestamp = Some(timestamp_ms);
                self.max_timestamp = timestamp_ms;
            }
            Some(_) => {
                if timestamp_ms > self.max_timestamp {
                    self.max_timestamp = timestamp_ms;
                }
            }
        }
    }

    fn span_with(&self, timestamp_ms: u32) -> u32 {
        self.first_content_timestamp.map_or(0, |start| {
            timestamp_ms.max(self.max_timestamp).saturating_sub(start)
        })
    }
}

/// Returns whether a script tag carries `onMetaData` (bare or `@setDataFrame`
/// wrapped) rather than timed non-metadata events like `onCuePoint`.
fn is_on_metadata_tag(tag: &FlvTag) -> bool {
    if tag.is_filtered() {
        return false;
    }
    let mut cursor = std::io::Cursor::new(tag.data().clone());
    ScriptData::demux(&mut cursor)
        .map(|script| crate::amf::is_on_metadata_script(&script))
        .unwrap_or(false)
}

/// Operator that splits a segment when a missing audio or video track starts
/// emitting coded media frames past the safe demuxer probe window.
pub struct LateTrackSplitOperator {
    context: Arc<StreamerContext>,
    config: LateTrackSplitConfig,
    state: SegmentState,
}

impl LateTrackSplitOperator {
    pub fn new(context: Arc<StreamerContext>) -> Self {
        Self::with_config(context, LateTrackSplitConfig::default())
    }

    pub fn with_config(context: Arc<StreamerContext>, config: LateTrackSplitConfig) -> Self {
        Self {
            context,
            config,
            state: SegmentState::default(),
        }
    }

    fn exceeds_threshold(&self, span_ms: u32) -> bool {
        // Never split when the second track arrives right beside the very first
        // single-track frame at t=0 (e.g. an unusually large initial keyframe).
        if span_ms == 0 && self.state.single_track_media_tags <= 1 {
            return false;
        }
        self.state.single_track_bytes >= self.config.max_single_track_bytes
            || span_ms >= self.config.max_single_track_duration_ms
    }

    fn split_stream(
        &mut self,
        context: &Arc<StreamerContext>,
        description: String,
        output: &mut dyn FnMut(FlvData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        let reason = SplitReason::StreamStructureChange { description };
        info!(
            streamer = %self.context.name,
            %reason,
            "Splitting FLV segment for late-arriving track"
        );
        if let Some(control) = context.manual_split.as_ref() {
            control.absorb_into_split(&reason);
        }
        output(FlvData::Split(reason))?;
        self.state
            .cache
            .reinject(output, Some(self.context.name.as_str()))?;
        self.state.reset_for_new_segment();
        Ok(())
    }
}

impl Processor<FlvData> for LateTrackSplitOperator {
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
                self.state = SegmentState::default();
                self.state.cache.header = Some(header.clone());
                output(FlvData::Header(header))
            }
            FlvData::Split(_) | FlvData::EndOfSequence(_) => {
                self.state.pending_split_description = None;
                output(input)
            }
            FlvData::Tag(tag) => {
                let tag_size = tag.size() as u64 + PREVIOUS_TAG_SIZE_FIELD;

                if tag.is_script_tag() {
                    if self.state.is_single_track_active() {
                        self.state.single_track_bytes =
                            self.state.single_track_bytes.saturating_add(tag_size);
                    }
                    if is_on_metadata_tag(&tag) {
                        self.state.cache.store_metadata(tag.clone());
                    }
                    return output(FlvData::Tag(tag));
                }

                if tag.is_video_sequence_header() {
                    if self.state.is_single_track_active() {
                        self.state.single_track_bytes =
                            self.state.single_track_bytes.saturating_add(tag_size);
                    }
                    self.state.cache.store_video_sequence_tag(tag.clone(), true);
                    return output(FlvData::Tag(tag));
                }

                if tag.is_audio_sequence_header() {
                    if self.state.is_single_track_active() {
                        self.state.single_track_bytes =
                            self.state.single_track_bytes.saturating_add(tag_size);
                    }
                    self.state.cache.store_audio_sequence_tag(tag.clone(), true);
                    return output(FlvData::Tag(tag));
                }

                let is_coded_media = tag.is_coded_media();
                let is_coded_audio = is_coded_media && tag.is_audio_tag();
                let is_coded_video = is_coded_media && tag.is_video_tag();

                // Update cached header track flags as soon as coded media for a
                // track arrives. This must happen before `can_start_segment` so
                // a late video keyframe on a `has_video = false` header can
                // immediately open the new segment.
                if is_coded_audio && let Some(header) = &mut self.state.cache.header {
                    header.has_audio = true;
                }
                if is_coded_video && let Some(header) = &mut self.state.cache.header {
                    header.has_video = true;
                }

                let span_ms = self.state.span_with(tag.timestamp_ms);
                if is_coded_audio
                    && !self.state.audio_media_started
                    && self.state.video_media_started
                    && self.exceeds_threshold(span_ms)
                    && self.state.pending_split_description.is_none()
                {
                    self.state.pending_split_description = Some(format!(
                        "late audio track appeared after {} bytes / {}ms of video-only media",
                        self.state.single_track_bytes, span_ms
                    ));
                } else if is_coded_video
                    && !self.state.video_media_started
                    && self.state.audio_media_started
                    && self.exceeds_threshold(span_ms)
                    && self.state.pending_split_description.is_none()
                {
                    self.state.pending_split_description = Some(format!(
                        "late video track appeared after {} bytes / {}ms of audio-only media",
                        self.state.single_track_bytes, span_ms
                    ));
                }

                if self.state.pending_split_description.is_some()
                    && self.state.cache.can_start_segment(&tag)
                    && let Some(description) = self.state.pending_split_description.take()
                {
                    self.split_stream(context, description, output)?;
                }

                if is_coded_media {
                    self.state.record_timestamp(tag.timestamp_ms);
                    self.state.audio_media_started |= is_coded_audio;
                    self.state.video_media_started |= is_coded_video;
                }
                if self.state.is_single_track_active() {
                    self.state.single_track_bytes =
                        self.state.single_track_bytes.saturating_add(tag_size);
                    if is_coded_media {
                        self.state.single_track_media_tags =
                            self.state.single_track_media_tags.saturating_add(1);
                    }
                }

                output(FlvData::Tag(tag))
            }
        }
    }

    fn finish(
        &mut self,
        _context: &Arc<StreamerContext>,
        _output: &mut dyn FnMut(FlvData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        debug!("{} LateTrackSplitOperator completed.", self.context.name);
        Ok(())
    }

    fn name(&self) -> &'static str {
        "LateTrackSplitOperator"
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use amf0::Amf0Value;
    use bytes::Bytes;
    use flv::{FlvHeader, FlvTag, FlvTagType};
    use pipeline_common::CancellationToken;

    use super::*;
    use crate::test_utils::{
        create_audio_sequence_header, create_audio_tag, create_script_tag, create_test_header,
        create_video_sequence_header, create_video_tag, create_video_tag_with_size,
    };

    fn run(config: LateTrackSplitConfig, input: Vec<FlvData>) -> Vec<FlvData> {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = LateTrackSplitOperator::with_config(context.clone(), config);
        let mut out = Vec::new();
        let mut emit = |item| {
            out.push(item);
            Ok(())
        };
        for item in input {
            operator.process(&context, item, &mut emit).unwrap();
        }
        operator.finish(&context, &mut emit).unwrap();
        out
    }

    fn cue_point_tag(timestamp_ms: u32) -> FlvData {
        let mut buf = Vec::new();
        amf0::Amf0Encoder::encode_string(&mut buf, "onCuePoint").unwrap();
        amf0::Amf0Encoder::encode(
            &mut buf,
            &Amf0Value::Object(Cow::Owned(vec![(
                Cow::Borrowed("name"),
                Amf0Value::String(Cow::Borrowed("marker")),
            )])),
        )
        .unwrap();
        FlvData::Tag(FlvTag::new(
            timestamp_ms,
            0,
            FlvTagType::ScriptData,
            false,
            Bytes::from(buf),
        ))
    }

    fn mp3_tag(timestamp_ms: u32) -> FlvData {
        FlvData::Tag(FlvTag::new(
            timestamp_ms,
            0,
            FlvTagType::Audio,
            false,
            Bytes::from_static(&[0x2f, 0xff, 0xfb, 0x90, 0x00]),
        ))
    }

    #[test]
    fn does_not_split_when_second_track_arrives_within_thresholds() {
        let config = LateTrackSplitConfig::default();
        // Video keyframe before audio sequence header at t=0, plus startup skew
        // just under 4.5 s and 4 MiB, must never split.
        for audio_start_ms in [0, 4_400] {
            let input = vec![
                create_test_header(),
                create_video_sequence_header(0, 1),
                create_video_tag(0, true),
                create_video_tag(audio_start_ms, false),
                create_audio_sequence_header(audio_start_ms, 1),
                create_audio_tag(audio_start_ms),
                create_video_tag(audio_start_ms + 2_000, true),
            ];
            let out = run(config, input.clone());
            assert_eq!(out, input, "audio_start_ms={audio_start_ms}");
        }
    }

    #[test]
    fn splits_at_next_keyframe_when_late_audio_exceeds_duration_or_byte_threshold() {
        let on_meta = create_script_tag(0, false);
        let cue = cue_point_tag(2_000);
        let vseq = create_video_sequence_header(0, 1);
        let aseq = create_audio_sequence_header(5_000, 1);

        // Case 1: duration threshold exceeded, no initial AudioSeqHdr, onCuePoint must not
        // overwrite cached onMetaData.
        let out_duration = run(
            LateTrackSplitConfig::default(),
            vec![
                FlvData::Header(FlvHeader::new(false, true)),
                on_meta.clone(),
                vseq.clone(),
                create_video_tag(0, true),
                cue,
                create_video_tag(4_500, false),
                aseq.clone(),
                create_audio_tag(4_500),
                create_video_tag(5_000, false),
                create_video_tag(6_000, true),
                create_audio_tag(6_000),
            ],
        );
        let split_pos = out_duration
            .iter()
            .position(|item| {
                matches!(
                    item,
                    FlvData::Split(SplitReason::StreamStructureChange { .. })
                )
            })
            .expect("duration-based late audio should emit StreamStructureChange");
        assert_eq!(
            out_duration[split_pos + 1..split_pos + 6],
            [
                FlvData::Header(FlvHeader::new(true, true)),
                on_meta.clone(),
                create_video_sequence_header(0, 1),
                create_audio_sequence_header(0, 1),
                create_video_tag(6_000, true),
            ]
        );

        // Case 2: byte threshold exceeded within < 4.5 s (small custom threshold to stay fast).
        let out_bytes = run(
            LateTrackSplitConfig {
                max_single_track_bytes: 1024,
                max_single_track_duration_ms: 60_000,
            },
            vec![
                create_test_header(),
                vseq.clone(),
                create_video_tag_with_size(0, true, 700),
                create_video_tag_with_size(40, false, 700),
                aseq.clone(),
                create_audio_tag(100),
                create_video_tag(200, true),
            ],
        );
        assert!(out_bytes.iter().any(|item| matches!(
            item,
            FlvData::Split(SplitReason::StreamStructureChange { .. })
        )));

        // Pre-media onMetaData or a single huge t=0 keyframe right before t=0
        // audio must NOT falsely trip the byte threshold.
        let oversized_meta = FlvData::Tag(FlvTag::new(
            0,
            0,
            FlvTagType::ScriptData,
            false,
            Bytes::from(vec![0u8; 2048]),
        ));
        let no_false_split_input = vec![
            create_test_header(),
            oversized_meta,
            vseq.clone(),
            create_video_tag_with_size(0, true, 2048),
            aseq.clone(),
            create_audio_tag(0),
            create_video_tag(200, true),
        ];
        let out_no_false_split = run(
            LateTrackSplitConfig {
                max_single_track_bytes: 1024,
                max_single_track_duration_ms: 60_000,
            },
            no_false_split_input.clone(),
        );
        assert_eq!(out_no_false_split, no_false_split_input);

        // Case 3: AudioSeqHdr already present at t=0 (e.g. re-injected during muted pause),
        // but first audio media arrives past threshold.
        let out_pre_seq = run(
            LateTrackSplitConfig::default(),
            vec![
                create_test_header(),
                vseq.clone(),
                create_audio_sequence_header(0, 1),
                create_video_tag(0, true),
                create_video_tag(5_000, false),
                create_audio_tag(5_000),
                create_video_tag(6_000, true),
            ],
        );
        assert!(out_pre_seq.iter().any(|item| matches!(
            item,
            FlvData::Split(SplitReason::StreamStructureChange { .. })
        )));

        // Case 4: headerless late audio (MP3, no AudioSeqHdr).
        let out_mp3 = run(
            LateTrackSplitConfig::default(),
            vec![
                FlvData::Header(FlvHeader::new(false, true)),
                vseq,
                create_video_tag(0, true),
                create_video_tag(5_000, false),
                mp3_tag(5_000),
                create_video_tag(6_000, true),
                mp3_tag(6_000),
            ],
        );
        let mp3_split = out_mp3
            .iter()
            .position(|item| {
                matches!(
                    item,
                    FlvData::Split(SplitReason::StreamStructureChange { .. })
                )
            })
            .expect("headerless late MP3 audio should split");
        assert_eq!(
            out_mp3[mp3_split + 1..mp3_split + 4],
            [
                FlvData::Header(FlvHeader::new(true, true)),
                create_video_sequence_header(0, 1),
                create_video_tag(6_000, true),
            ]
        );
    }

    #[test]
    fn does_not_resplit_when_audio_resumes_after_mid_segment_silence() {
        let input = vec![
            create_test_header(),
            create_video_sequence_header(0, 1),
            create_audio_sequence_header(0, 1),
            create_video_tag(0, true),
            create_audio_tag(0),
            // 40 seconds of video-only silence, then audio resumes.
            create_video_tag(40_000, false),
            create_audio_tag(40_000),
            create_video_tag(42_000, true),
            create_audio_tag(42_000),
        ];
        let out = run(LateTrackSplitConfig::default(), input.clone());
        assert_eq!(out, input);
    }

    #[test]
    fn splits_immediately_on_first_keyframe_for_late_video_and_updates_header_flags() {
        // Audio-only header (`has_video = false`), audio runs 5 s, then video arrives.
        let out = run(
            LateTrackSplitConfig::default(),
            vec![
                FlvData::Header(FlvHeader::new(true, false)),
                create_audio_sequence_header(0, 1),
                create_audio_tag(0),
                create_audio_tag(5_000),
                create_video_sequence_header(5_000, 1),
                create_video_tag(5_000, true),
                create_audio_tag(5_046),
            ],
        );
        let split_pos = out
            .iter()
            .position(|item| {
                matches!(
                    item,
                    FlvData::Split(SplitReason::StreamStructureChange { .. })
                )
            })
            .expect("late video on audio-only stream should split immediately on keyframe");
        assert_eq!(
            out[split_pos + 1..split_pos + 5],
            [
                FlvData::Header(FlvHeader::new(true, true)),
                create_video_sequence_header(0, 1),
                create_audio_sequence_header(0, 1),
                create_video_tag(5_000, true),
            ]
        );

        // If a non-keyframe arrives first, wait until the first keyframe.
        let out_inter_first = run(
            LateTrackSplitConfig::default(),
            vec![
                FlvData::Header(FlvHeader::new(true, false)),
                create_audio_sequence_header(0, 1),
                create_audio_tag(0),
                create_audio_tag(5_000),
                create_video_sequence_header(5_000, 1),
                create_video_tag(5_000, false),
                create_video_tag(6_000, true),
            ],
        );
        let split_pos = out_inter_first
            .iter()
            .position(|item| {
                matches!(
                    item,
                    FlvData::Split(SplitReason::StreamStructureChange { .. })
                )
            })
            .expect("late video starting with P-frame should split on next keyframe");
        assert_eq!(
            out_inter_first[split_pos + 4],
            create_video_tag(6_000, true)
        );
    }

    #[test]
    fn ignores_non_media_control_tags_and_handles_multitrack_coded_audio() {
        let multichannel_config = FlvData::Tag(FlvTag::new(
            100,
            0,
            FlvTagType::Audio,
            false,
            Bytes::from_static(&[0x94, b'O', b'p', b'u', b's', 0x00]),
        ));
        let multitrack_audio = FlvData::Tag(FlvTag::new(
            5_000,
            0,
            FlvTagType::Audio,
            false,
            Bytes::from_static(&[0x95, 0x01, b'm', b'p', b'4', b'a', 0x00, 0xde, 0x02]),
        ));
        // A MultichannelConfig at t=100ms must NOT mark audio as started; when
        // real multitrack coded audio arrives at t=5000ms, the split still triggers.
        let out = run(
            LateTrackSplitConfig::default(),
            vec![
                create_test_header(),
                create_video_sequence_header(0, 1),
                create_video_tag(0, true),
                multichannel_config,
                create_video_tag(5_000, false),
                multitrack_audio,
                create_video_tag(6_000, true),
            ],
        );
        assert!(out.iter().any(|item| matches!(
            item,
            FlvData::Split(SplitReason::StreamStructureChange { .. })
        )));
    }
}
