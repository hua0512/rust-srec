//! # GOP Sorting Operator
//!
//! This operator interleaves FLV audio and video tags by timestamp while preserving
//! arrival order within each stream. Timestamp repair is handled by later stages.
//! Implementation matches the Kotlin version's logic for consistent behavior across platforms.
//!
//! ## Features
//!
//! - Buffers tags until a keyframe is encountered
//! - Handles sequence headers specially for small buffers
//! - Partitions tags by type using reusable buffers
//! - Maintains proper interleaving of audio and video tags
//! - Preserves script tags in their original order
//!
//! ## Algorithm
//!
//! 1. Buffer tags until a keyframe is encountered
//! 2. For small buffers with sequence headers, emit them directly
//! 3. Partition the remaining tags by type, preserving per-stream order
//! 4. Interleave audio and video tags based on timestamp
//! 5. Emit in the correct order to ensure proper playback
//!
//! ## License
//!
//! MIT License
//!
//! ## Authors
//!
//! - hua0512
//!
use std::sync::Arc;

use flv::data::FlvData;
use flv::tag::FlvTag;
use pipeline_common::{PipelineError, Processor, StreamerContext};
use tracing::{debug, info, trace, warn};

/// GOP sorting operator that follows the Kotlin implementation's logic
pub struct GopSortOperator {
    context: Arc<StreamerContext>,
    gop_tags: Vec<FlvTag>,
    /// Total encoded wire bytes across `gop_tags` and `carried_audio`.
    /// Reset from `carried_audio` on every flush so removals, unknown-tag
    /// drops, and error clears cannot accumulate accounting drift.
    buffered_bytes: usize,
    max_gop_bytes: usize,
    // Reuse partition and carry buffers across GOPs; payloads are drained on each flush.
    audio_tags: Vec<FlvTag>,
    video_tags: Vec<FlvTag>,
    carried_audio: Vec<FlvTag>,
    /// Timestamp of the last media video tag seen in the current segment.
    /// Kept across partial cap flushes so a subsequent clock reset
    /// is still recognized, and cleared at segment boundaries.
    last_video_ts: Option<u32>,
    has_buffered_audio: bool,
    has_video: bool,
}

impl GopSortOperator {
    /// Buffer size for gop tags before processing
    const TAGS_BUFFER_SIZE: usize = 10;

    /// Hard cap on `gop_tags` regardless of codec. Normally a GOP is flushed at
    /// the next keyframe (`FlvTag::is_key_frame_nalu`); if the stream's video
    /// never matches that predicate (unknown codec, malformed tags), the buffer
    /// would otherwise grow for the lifetime of the stream.
    const MAX_GOP_TAGS: usize = 8192;

    /// Hard cap on buffered wire bytes in `gop_tags` regardless of tag count.
    /// Complements `MAX_GOP_TAGS`: large frames on streams without classified
    /// keyframes would otherwise retain hundreds of MiB or GiB before hitting
    /// the tag-count ceiling, while `MAX_GOP_TAGS` bounds per-tag struct
    /// overhead on tiny-tag floods. 128 MiB accommodates healthy 4K GOPs
    /// (up to ~107 Mbps at a 10 s keyframe interval) without mid-GOP splits.
    const MAX_GOP_BYTES: usize = 128 * 1024 * 1024;

    /// Maximum audio-ahead-of-video skew carried across a flush.
    ///
    /// Dual-connection sources (such as Bigo native) can deliver small audio
    /// packets well ahead of a congested video stream; carrying a trailing
    /// suffix of audio whose timestamps are `>= keyframe_ts` into the new GOP
    /// keeps audio aligned with its matching video instead of leaking an
    /// audio-only tail into the previous segment. Capping the lead avoids
    /// carrying stale audio across a source clock reset.
    const MAX_AUDIO_LEAD_MS: i32 = 90_000;

    pub fn new(context: Arc<StreamerContext>) -> Self {
        Self::with_max_gop_bytes_inner(context, Self::MAX_GOP_BYTES)
    }

    #[cfg(test)]
    pub(crate) fn with_max_gop_bytes(context: Arc<StreamerContext>, max_gop_bytes: usize) -> Self {
        Self::with_max_gop_bytes_inner(context, max_gop_bytes)
    }

    fn with_max_gop_bytes_inner(context: Arc<StreamerContext>, max_gop_bytes: usize) -> Self {
        Self {
            context,
            gop_tags: Vec::new(),
            buffered_bytes: 0,
            max_gop_bytes,
            audio_tags: Vec::new(),
            video_tags: Vec::new(),
            carried_audio: Vec::new(),
            last_video_ts: None,
            has_buffered_audio: false,
            has_video: false,
        }
    }

    /// Encoded wire size of a tag, matching `FlvData::size` (tag header +
    /// payload + 4-byte `PreviousTagSize`).
    #[inline]
    fn tag_wire_size(tag: &FlvTag) -> usize {
        tag.size().saturating_add(4)
    }

    fn exceeds_byte_limit(&self, tag: &FlvTag) -> bool {
        self.buffered_bytes.saturating_add(Self::tag_wire_size(tag)) > self.max_gop_bytes
    }

    #[inline]
    fn push_gop_tag(&mut self, tag: FlvTag) {
        self.buffered_bytes = self
            .buffered_bytes
            .saturating_add(Self::tag_wire_size(&tag));
        self.gop_tags.push(tag);
    }

    #[inline]
    fn carried_audio_bytes(&self) -> usize {
        self.carried_audio.iter().fold(0usize, |acc, tag| {
            acc.saturating_add(Self::tag_wire_size(tag))
        })
    }

    #[cfg(debug_assertions)]
    fn actual_buffered_bytes(&self) -> usize {
        self.gop_tags
            .iter()
            .chain(self.carried_audio.iter())
            .fold(0usize, |acc, tag| {
                acc.saturating_add(Self::tag_wire_size(tag))
            })
    }

    #[cfg(test)]
    fn buffered_bytes(&self) -> usize {
        self.buffered_bytes
    }

    /// Emit script tags, then merge audio/video without reordering either stream.
    fn push_tags(
        &mut self,
        output: &mut dyn FnMut(FlvData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        if self.gop_tags.is_empty() {
            return Ok(());
        }

        trace!("{} GOP tags: {}", self.context.name, self.gop_tags.len());

        let result = (|| {
            // Only initial headers can move ahead of media. A configuration
            // update within a GOP must stay behind packets using the old one.
            if self.gop_tags.len() < Self::TAGS_BUFFER_SIZE {
                let avc_header_pos = self
                    .gop_tags
                    .iter()
                    .position(FlvTag::is_video_tag)
                    .filter(|&pos| self.gop_tags[pos].is_video_sequence_header());
                let aac_header_pos = self
                    .gop_tags
                    .iter()
                    .position(|tag| tag.is_audio_sequence_header());

                // If we have both sequence headers, emit them directly
                if let (Some(avc_pos), Some(aac_pos)) = (avc_header_pos, aac_header_pos) {
                    // Find first script tag
                    let script_pos = self.gop_tags.iter().position(|tag| tag.is_script_tag());

                    debug!(
                        "{} AVC header position: {:?}, AAC header position: {:?}",
                        self.context.name, avc_header_pos, aac_header_pos
                    );

                    // Emit script tag first if present
                    if let Some(script_pos) = script_pos {
                        let script_tag = self.gop_tags.remove(script_pos);
                        output(FlvData::Tag(script_tag))?;
                    }

                    // Adjust indices for video header after possible script tag removal
                    let avc_idx = if script_pos.is_some_and(|pos| avc_pos > pos) {
                        avc_pos - 1
                    } else {
                        avc_pos
                    };

                    // Emit video sequence header
                    let avc_tag = self.gop_tags.remove(avc_idx);
                    output(FlvData::Tag(avc_tag))?;

                    // Adjust indices for audio header after script and video header removal
                    let aac_idx = if script_pos.is_some_and(|pos| aac_pos > pos) {
                        aac_pos - 1
                    } else {
                        aac_pos
                    };
                    let aac_idx = if avc_idx < aac_idx {
                        aac_idx - 1
                    } else {
                        aac_idx
                    };

                    // Emit audio sequence header
                    let aac_tag = self.gop_tags.remove(aac_idx);
                    debug!(
                        "{} Emitting audio sequence header: {:?}",
                        self.context.name, aac_tag
                    );
                    output(FlvData::Tag(aac_tag))?;

                    // The remaining buffered tags (e.g. audio frames that arrived
                    // between a split and the first keyframe) are real media and
                    // must not be discarded — fall through to the partition/merge
                    // path below to emit them in timestamp order.
                }
            }

            for tag in self.gop_tags.drain(..) {
                if tag.is_script_tag() {
                    // All script tags precede media, preserving arrival order.
                    output(FlvData::Tag(tag))?;
                } else if tag.is_video_tag() {
                    self.video_tags.push(tag);
                } else if tag.is_audio_tag() {
                    self.audio_tags.push(tag);
                }
            }

            let mut audio_iter = self.audio_tags.drain(..).peekable();
            let mut video_iter = self.video_tags.drain(..).peekable();

            // Preserve per-stream order, with video first on timestamp ties.
            // Timestamps are compared by their wrapping difference (serial
            // number arithmetic): a tag just below zero orders before one at
            // zero, and a GOP crossing the signed 32-bit boundary (about 24.8
            // days of source uptime) stays in order. The first media tag of a
            // segment is then the earliest one, and the timeline is based on it.
            while let (Some(audio), Some(video)) = (audio_iter.peek(), video_iter.peek()) {
                let video_first = video.timestamp_ms.wrapping_sub(audio.timestamp_ms) as i32 <= 0;
                let next = if video_first {
                    video_iter.next()
                } else {
                    audio_iter.next()
                };
                if let Some(tag) = next {
                    output(FlvData::Tag(tag))?;
                }
            }
            for tag in audio_iter.chain(video_iter) {
                output(FlvData::Tag(tag))?;
            }
            Ok(())
        })();

        // An error while emitting sequence headers or script tags can leave
        // unemitted media behind. Release those payloads and reset accounting
        // to whatever remains in `carried_audio`, retaining only vector capacity.
        self.gop_tags.clear();
        self.audio_tags.clear();
        self.video_tags.clear();
        self.has_buffered_audio = false;
        self.buffered_bytes = self.carried_audio_bytes();
        result
    }

    /// Flush buffered tags and clear segment-scoped clock state at a boundary.
    fn flush_segment(
        &mut self,
        output: &mut dyn FnMut(FlvData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        self.last_video_ts = None;
        self.push_tags(output)
    }

    /// Keep the newest consecutive audio packets that fit. Stop at a
    /// configuration or clock boundary so older audio cannot overtake it.
    fn take_leading_audio(&mut self, boundary_ts: u32, mut remaining: usize) {
        if !self.has_buffered_audio {
            return;
        }
        if let Some(prev_video_ts) = self.last_video_ts
            && boundary_ts.wrapping_sub(prev_video_ts) as i32 <= 0
        {
            // A source clock reset must not carry audio from the old timeline.
            return;
        }

        let carry_start = self
            .gop_tags
            .iter()
            .rposition(|tag| {
                if !tag.is_audio_tag() {
                    return false;
                }
                if !tag.classification().media
                    || !(0..=Self::MAX_AUDIO_LEAD_MS)
                        .contains(&(tag.timestamp_ms.wrapping_sub(boundary_ts) as i32))
                {
                    return true;
                }
                let Some(left) = remaining.checked_sub(Self::tag_wire_size(tag)) else {
                    // Even the audio alone would fill the buffer. Release the
                    // oldest packets needed to admit the incoming tag.
                    return true;
                };
                remaining = left;
                false
            })
            .map_or(0, |pos| pos + 1);

        if carry_start < self.gop_tags.len() {
            self.carried_audio.extend(
                self.gop_tags
                    .extract_if(carry_start.., |tag| tag.is_audio_tag()),
            );
        }
    }

    /// Keep future audio out of the duration limiter until video catches up.
    /// On a non-video arrival only the last video timestamp is confirmed.
    fn flush_before(
        &mut self,
        tag: &FlvTag,
        output: &mut dyn FnMut(FlvData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        if self.has_video {
            // Multitrack keyframes are boundaries even though payload
            // comparisons exclude multitrack packets from the media class.
            if tag.is_key_frame_nalu() || (tag.is_video_tag() && tag.classification().media) {
                self.take_leading_audio(tag.timestamp_ms, self.max_gop_bytes);
            } else if let Some(ts) = self.last_video_ts {
                self.take_leading_audio(
                    ts.wrapping_add(1),
                    self.max_gop_bytes.saturating_sub(Self::tag_wire_size(tag)),
                );
            }
        }
        if let Err(err) = self.push_tags(output) {
            self.carried_audio.clear();
            self.buffered_bytes = 0;
            return Err(err);
        }
        if !self.carried_audio.is_empty() {
            self.has_buffered_audio = true;
            self.gop_tags.append(&mut self.carried_audio);
        }
        Ok(())
    }
}

impl Processor<FlvData> for GopSortOperator {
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
                // Process any buffered tags first
                self.flush_segment(output)?;
                self.has_video = header.has_video;
                output(FlvData::Header(header))?;
                debug!("{} Reset GOP tags...", self.context.name);
            }
            FlvData::EndOfSequence(_) => {
                // Flush the buffered GOP, then forward the marker so downstream close
                // handlers (e.g. mesio-cli pipe_flv_strategy) see the segment boundary.
                self.flush_segment(output)?;
                debug!("{} End of stream...", self.context.name);
                output(input)?;
            }
            FlvData::Split(_) => {
                self.flush_segment(output)?;
                output(input)?;
            }
            FlvData::Tag(tag) => {
                if !self.has_video && tag.is_key_frame_nalu() {
                    self.has_video = true;
                }
                if self.gop_tags.len() >= Self::MAX_GOP_TAGS {
                    warn!(
                        stream = %self.context.name,
                        buffered_tags = self.gop_tags.len(),
                        "GOP tag limit reached; flushing without carrying audio"
                    );
                    self.push_tags(output)?;
                } else if self.has_video && tag.is_key_frame_nalu() {
                    self.flush_before(&tag, output)?;
                } else if !self.has_video && self.gop_tags.len() >= Self::TAGS_BUFFER_SIZE {
                    self.push_tags(output)?;
                } else if !self.gop_tags.is_empty() && self.exceeds_byte_limit(&tag) {
                    warn!(
                        stream = %self.context.name,
                        buffered_bytes = self.buffered_bytes,
                        buffered_tags = self.gop_tags.len(),
                        max_gop_bytes = self.max_gop_bytes,
                        "Buffered GOP reached byte limit before next keyframe; flushing partial GOP to bound memory"
                    );
                    self.flush_before(&tag, output)?;
                }
                if tag.is_key_frame_nalu() || tag.classification().media {
                    if tag.is_video_tag() {
                        self.last_video_ts = Some(tag.timestamp_ms);
                    } else if tag.is_audio_tag() {
                        self.has_buffered_audio = true;
                    }
                }
                if self.exceeds_byte_limit(&tag) {
                    // A large video frame precedes every carried packet (video
                    // wins ties). Emit it directly so audio can stay buffered.
                    if let Err(err) = output(FlvData::Tag(tag)) {
                        self.gop_tags.clear();
                        self.buffered_bytes = 0;
                        self.has_buffered_audio = false;
                        return Err(err);
                    }
                } else {
                    self.push_gop_tag(tag);
                }
            }
        }
        debug_assert!(self.buffered_bytes <= self.max_gop_bytes);
        #[cfg(debug_assertions)]
        debug_assert_eq!(self.buffered_bytes, self.actual_buffered_bytes());
        Ok(())
    }

    fn finish(
        &mut self,
        _context: &Arc<StreamerContext>,
        output: &mut dyn FnMut(FlvData) -> Result<(), PipelineError>,
    ) -> Result<(), PipelineError> {
        // Process any remaining buffered tags at end of stream, even if cancelled
        self.flush_segment(output)?;
        #[cfg(debug_assertions)]
        debug_assert_eq!(self.buffered_bytes, 0);
        info!("{} GOP sort completed", self.context.name);
        Ok(())
    }

    fn name(&self) -> &'static str {
        "GopSortOperator"
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use flv::data::SplitReason;
    use flv::header::FlvHeader;
    use pipeline_common::CancellationToken;

    use crate::test_utils::{
        create_audio_sequence_header, create_audio_tag, create_script_tag, create_test_header,
        create_video_sequence_header, create_video_tag, create_video_tag_with_size,
    };

    use super::*;

    #[test]
    fn video_without_keyframes_flushes_at_hard_cap() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = GopSortOperator::new(context.clone());
        let mut output = Vec::new();
        let mut expected = vec![create_test_header()];
        expected.extend(
            (0..=GopSortOperator::MAX_GOP_TAGS as u32).map(|ts| create_video_tag(ts, false)),
        );
        for item in &expected {
            operator
                .process(&context, item.clone(), &mut |item| {
                    output.push(item);
                    Ok(())
                })
                .unwrap();
        }
        // The tag that triggers the cap belongs to the next buffer.
        assert_eq!(output, expected[..expected.len() - 1]);
        operator
            .finish(&context, &mut |item| {
                output.push(item);
                Ok(())
            })
            .unwrap();
        assert_eq!(output, expected);
    }

    #[test]
    fn sequence_headers_are_ordered_without_losing_buffered_media() {
        let headers = [
            create_script_tag(0, false),
            create_video_sequence_header(0, 1),
            create_audio_sequence_header(0, 0x12),
        ];
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let context = StreamerContext::arc_new(CancellationToken::new());
            let mut operator = GopSortOperator::new(context.clone());
            let mut input = vec![create_test_header(), create_audio_tag(5)];
            input.extend(order.map(|index| headers[index].clone()));
            input.extend([create_video_tag(20, false), create_video_tag(30, true)]);
            let mut output = Vec::new();
            let mut emit = |item| {
                output.push(item);
                Ok(())
            };
            for item in input {
                operator.process(&context, item, &mut emit).unwrap();
            }
            operator.finish(&context, &mut emit).unwrap();
            assert_eq!(
                output,
                vec![
                    create_test_header(),
                    headers[0].clone(),
                    headers[1].clone(),
                    headers[2].clone(),
                    create_audio_tag(5),
                    create_video_tag(20, false),
                    create_video_tag(30, true),
                ],
                "header order {order:?}"
            );
        }
    }

    #[test]
    fn repeated_flushes_preserve_stream_order_and_put_video_first_on_ties() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = GopSortOperator::new(context.clone());
        operator
            .process(&context, create_test_header(), &mut |_| Ok(()))
            .unwrap();
        // Timestamp repair handles backwards jumps; merging preserves stream order.
        for video_tail in [40, 15, 40] {
            let mut output = Vec::new();
            let mut emit = |item| {
                output.push(item);
                Ok(())
            };
            for item in [
                create_audio_tag(10),
                create_audio_tag(20),
                create_video_tag(20, false),
                create_script_tag(0, false),
                create_audio_tag(30),
                create_video_tag(video_tail, false),
                create_script_tag(1, false),
            ] {
                operator.process(&context, item, &mut emit).unwrap();
            }
            let marker = FlvData::EndOfSequence(Bytes::new());
            operator
                .process(&context, marker.clone(), &mut emit)
                .unwrap();
            let mut expected = vec![
                create_script_tag(0, false),
                create_script_tag(1, false),
                create_audio_tag(10),
                create_video_tag(20, false),
            ];
            if video_tail == 15 {
                expected.extend([
                    create_video_tag(15, false),
                    create_audio_tag(20),
                    create_audio_tag(30),
                ]);
            } else {
                expected.extend([
                    create_audio_tag(20),
                    create_audio_tag(30),
                    create_video_tag(40, false),
                ]);
            }
            expected.push(marker);
            assert_eq!(output, expected, "video tail {video_tail}");
        }
    }

    #[test]
    fn interleaving_follows_timestamps_across_the_32_bit_boundaries() {
        // A GOP spanning zero (a source starting just below it) or the
        // signed 32-bit boundary (about 24.8 days of uptime) keeps timestamp
        // order: neither the raw nor the signed value is monotonic there.
        for boundary in [0, 1 << 31] {
            let at = |offset: i32| u32::wrapping_add_signed(boundary, offset);
            let context = StreamerContext::arc_new(CancellationToken::new());
            let mut operator = GopSortOperator::new(context.clone());
            let mut output = Vec::new();
            let mut emit = |item| {
                output.push(item);
                Ok(())
            };
            for item in [
                create_test_header(),
                create_video_tag(at(-20), true),
                create_audio_tag(at(-5)),
                create_audio_tag(at(3)),
                create_video_tag(at(20), false),
            ] {
                operator.process(&context, item, &mut emit).unwrap();
            }
            operator.finish(&context, &mut emit).unwrap();
            assert_eq!(
                output,
                vec![
                    create_test_header(),
                    create_video_tag(at(-20), true),
                    create_audio_tag(at(-5)),
                    create_audio_tag(at(3)),
                    create_video_tag(at(20), false),
                ],
                "boundary {boundary}"
            );
        }
    }

    #[test]
    fn boundaries_flush_buffered_tags_before_the_marker() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = GopSortOperator::new(context.clone());
        operator
            .process(&context, create_test_header(), &mut |_| Ok(()))
            .unwrap();
        for marker in [
            create_test_header(),
            FlvData::Split(SplitReason::DurationLimit),
            FlvData::EndOfSequence(Bytes::from_static(b"end")),
        ] {
            let mut output = Vec::new();
            let mut emit = |item| {
                output.push(item);
                Ok(())
            };
            for item in [
                create_audio_tag(10),
                create_video_tag(0, false),
                marker.clone(),
            ] {
                operator.process(&context, item, &mut emit).unwrap();
            }
            operator.finish(&context, &mut emit).unwrap();
            assert_eq!(
                output,
                vec![create_video_tag(0, false), create_audio_tag(10), marker]
            );
        }
    }

    #[test]
    fn audio_only_stream_flushes_at_each_threshold_and_at_finish() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = GopSortOperator::new(context.clone());
        let header = FlvData::Header(FlvHeader::new(true, false));
        let mut output = Vec::new();
        operator
            .process(&context, header.clone(), &mut |item| {
                output.push(item);
                Ok(())
            })
            .unwrap();
        let tags: Vec<_> = (0..25).map(|index| create_audio_tag(index * 10)).collect();
        for (index, tag) in tags.iter().enumerate() {
            operator
                .process(&context, tag.clone(), &mut |item| {
                    output.push(item);
                    Ok(())
                })
                .unwrap();
            if index == 10 || index == 20 {
                assert_eq!(output[0], header);
                assert_eq!(output[1..], tags[..index]);
            }
        }
        operator
            .finish(&context, &mut |item| {
                output.push(item);
                Ok(())
            })
            .unwrap();
        assert_eq!(output[0], header);
        assert_eq!(output[1..], tags);
    }

    #[test]
    fn downstream_errors_propagate_without_retaining_unemitted_payloads() {
        let expected = [
            create_script_tag(0, false),
            create_script_tag(1, false),
            create_audio_tag(10),
            create_video_tag(20, false),
            create_audio_tag(30),
            create_video_tag(40, false),
        ];
        for fail_at in 0..expected.len() {
            let context = StreamerContext::arc_new(CancellationToken::new());
            let mut operator = GopSortOperator::new(context.clone());
            for item in [
                create_test_header(),
                create_audio_tag(10),
                create_video_tag(20, false),
                create_script_tag(0, false),
                create_audio_tag(30),
                create_video_tag(40, false),
                create_script_tag(1, false),
            ] {
                operator.process(&context, item, &mut |_| Ok(())).unwrap();
            }
            let mut output = Vec::new();
            let result = operator.process(
                &context,
                FlvData::EndOfSequence(Bytes::new()),
                &mut |item| {
                    if output.len() == fail_at {
                        return Err(PipelineError::Io(std::io::ErrorKind::BrokenPipe.into()));
                    }
                    output.push(item);
                    Ok(())
                },
            );
            assert!(
                matches!(result, Err(PipelineError::Io(error)) if error.kind() == std::io::ErrorKind::BrokenPipe)
            );
            assert_eq!(output, expected[..fail_at]);
            assert_eq!(operator.buffered_bytes(), 0);
            output.clear();
            let mut emit = |item| {
                output.push(item);
                Ok(())
            };
            operator
                .process(&context, create_audio_tag(100), &mut emit)
                .unwrap();
            operator.finish(&context, &mut emit).unwrap();
            assert_eq!(output, vec![create_audio_tag(100)], "failure at {fail_at}");
            assert_eq!(operator.buffered_bytes(), 0);
        }

        // Downstream failure during keyframe carry also clears carried audio and byte accounting.
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut carry_err_op = GopSortOperator::new(context.clone());
        for item in [
            create_test_header(),
            create_video_tag(0, true),
            create_audio_tag(2_050),
        ] {
            carry_err_op
                .process(&context, item, &mut |_| Ok(()))
                .unwrap();
        }
        let err = carry_err_op.process(&context, create_video_tag(2_000, true), &mut |_| {
            Err(PipelineError::Io(std::io::ErrorKind::BrokenPipe.into()))
        });
        assert!(err.is_err());
        assert_eq!(carry_err_op.buffered_bytes(), 0);
    }

    #[test]
    fn leading_audio_carries_across_keyframe_boundaries_without_leaking_into_prior_gop() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = GopSortOperator::new(context.clone());
        let mut output = Vec::new();
        let mut emit = |item| {
            output.push(item);
            Ok(())
        };

        // Audio arrives ahead of keyframe 2000 (including an exact tie at 2000,
        // multi-GOP skew at 4100 past keyframe 4000, and an Enhanced METADATA
        // tag at ts=2000 that must not trigger the clock-reset guard).
        let enhanced_metadata = FlvData::Tag(FlvTag::new(
            2000,
            0,
            flv::tag::FlvTagType::Video,
            false,
            Bytes::from_static(b"\x94hvc1\x00"),
        ));
        for item in [
            create_test_header(),
            create_video_sequence_header(0, 1),
            create_audio_sequence_header(0, 0x12),
            create_video_tag(0, true),
            create_audio_tag(1950),
            create_video_tag(1960, false),
            create_audio_tag(2000),
            create_audio_tag(2050),
            create_audio_tag(4100),
            enhanced_metadata.clone(),
            create_video_tag(2000, true),
            create_video_tag(2040, false),
            create_video_tag(4000, true),
            create_video_tag(4120, false),
        ] {
            operator.process(&context, item, &mut emit).unwrap();
        }
        operator.finish(&context, &mut emit).unwrap();

        assert_eq!(
            output,
            vec![
                create_test_header(),
                create_video_sequence_header(0, 1),
                create_audio_sequence_header(0, 0x12),
                create_video_tag(0, true),
                create_audio_tag(1950),
                create_video_tag(1960, false),
                enhanced_metadata,
                // GOP starting at 2000: video tie comes before audio 2000,
                // audio 2050 follows video 2040, and 4100 waited for GOP 4000.
                create_video_tag(2000, true),
                create_audio_tag(2000),
                create_video_tag(2040, false),
                create_audio_tag(2050),
                create_video_tag(4000, true),
                create_audio_tag(4100),
                create_video_tag(4120, false),
            ]
        );
    }

    #[test]
    fn clock_reset_lead_cap_wraparound_and_sequence_headers_behave_as_expected() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = GopSortOperator::new(context.clone());
        let mut output = Vec::new();
        let mut emit = |item| {
            output.push(item);
            Ok(())
        };

        // 1. Audio sequence header at ts=100 flushes before first keyframe at 0.
        // 2. Audio exceeding MAX_AUDIO_LEAD_MS (+90_001ms ahead of keyframe 2000)
        //    is not carried past the keyframe.
        // 3. Audio from a 15s timeline stays before a reset keyframe at 0.
        // 4. Audio wrapping across u32::MAX ahead of a keyframe at 20 IS carried.
        let over_cap_ts = 2_000 + GopSortOperator::MAX_AUDIO_LEAD_MS as u32 + 1;
        for item in [
            create_test_header(),
            create_video_sequence_header(0, 1),
            create_audio_sequence_header(100, 0x12),
            create_video_tag(0, true),
            create_audio_tag(over_cap_ts),
            create_video_tag(2_000, true),
            create_video_tag(14_950, false),
            create_audio_tag(14_960),
            create_video_tag(0, true),
        ] {
            operator.process(&context, item, &mut emit).unwrap();
        }
        operator.finish(&context, &mut emit).unwrap();

        assert_eq!(
            output,
            vec![
                create_test_header(),
                create_video_sequence_header(0, 1),
                create_audio_sequence_header(100, 0x12),
                create_video_tag(0, true),
                create_audio_tag(over_cap_ts),
                create_video_tag(2_000, true),
                create_video_tag(14_950, false),
                create_audio_tag(14_960),
                create_video_tag(0, true),
            ]
        );

        // Wraparound across u32::MAX: audio at ts=50 arrives before keyframe at ts=20.
        let mut wrap_op = GopSortOperator::new(context.clone());
        let mut wrap_out = Vec::new();
        let mut wrap_emit = |item| {
            wrap_out.push(item);
            Ok(())
        };
        for item in [
            create_test_header(),
            create_video_tag(u32::MAX - 50, true),
            create_audio_tag(50),
            create_video_tag(20, true),
            create_video_tag(60, false),
        ] {
            wrap_op.process(&context, item, &mut wrap_emit).unwrap();
        }
        wrap_op.finish(&context, &mut wrap_emit).unwrap();
        assert_eq!(
            wrap_out,
            vec![
                create_test_header(),
                create_video_tag(u32::MAX - 50, true),
                create_video_tag(20, true),
                create_audio_tag(50),
                create_video_tag(60, false),
            ]
        );
    }

    #[test]
    fn suffix_carry_preserves_audio_fifo_order_across_lead_cap_and_sequence_headers() {
        let context = StreamerContext::arc_new(CancellationToken::new());

        // 1. Monotonic audio exceeding MAX_AUDIO_LEAD_MS must never invert earlier
        //    audio (within the cap) behind later audio (beyond the cap).
        let over_cap_ts = 2_000 + GopSortOperator::MAX_AUDIO_LEAD_MS as u32 + 1_000;
        let mut operator = GopSortOperator::new(context.clone());
        let mut output = Vec::new();
        let mut emit = |item| {
            output.push(item);
            Ok(())
        };
        for item in [
            create_test_header(),
            create_video_tag(0, true),
            create_audio_tag(2_500),
            create_audio_tag(35_000),
            create_audio_tag(over_cap_ts),
            create_video_tag(2_000, true),
            create_audio_tag(over_cap_ts + 46),
        ] {
            operator.process(&context, item, &mut emit).unwrap();
        }
        operator.finish(&context, &mut emit).unwrap();

        let audio_ts: Vec<u32> = output
            .iter()
            .filter_map(|item| match item {
                FlvData::Tag(tag) if tag.is_audio_tag() => Some(tag.timestamp_ms),
                _ => None,
            })
            .collect();
        assert_eq!(
            audio_ts,
            vec![2_500, 35_000, over_cap_ts, over_cap_ts + 46],
            "audio stream must stay strictly in arrival order even past MAX_AUDIO_LEAD_MS"
        );

        // 2. An AudioSequenceHeader acts as a carry barrier: older-config audio
        //    ahead of it stays before it, while newer-config audio after it carries.
        let mut barrier_op = GopSortOperator::new(context.clone());
        let mut barrier_out = Vec::new();
        let mut barrier_emit = |item| {
            barrier_out.push(item);
            Ok(())
        };
        for item in [
            create_test_header(),
            create_video_tag(0, true),
            create_audio_tag(2_100),
            create_audio_sequence_header(2_100, 0x13),
            create_audio_tag(2_146),
            create_video_tag(2_000, true),
            create_video_tag(2_200, false),
        ] {
            barrier_op
                .process(&context, item, &mut barrier_emit)
                .unwrap();
        }
        barrier_op.finish(&context, &mut barrier_emit).unwrap();

        assert_eq!(
            barrier_out,
            vec![
                create_test_header(),
                create_video_tag(0, true),
                create_audio_tag(2_100),
                create_audio_sequence_header(2_100, 0x13),
                create_video_tag(2_000, true),
                create_audio_tag(2_146),
                create_video_tag(2_200, false),
            ]
        );
    }

    #[test]
    fn partial_gop_flush_retains_video_clock_and_caps_carry_at_keyframe() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let mut operator = GopSortOperator::new(context.clone());
        let mut output = Vec::new();
        let push = |out: &mut Vec<FlvData>, item| {
            out.push(item);
            Ok(())
        };

        // 1. After a MAX_GOP_TAGS partial flush, a reset keyframe at ts=0 must
        //    still recognize the prior video clock (15_000) and NOT carry pre-reset audio.
        operator
            .process(&context, create_test_header(), &mut |item| {
                push(&mut output, item)
            })
            .unwrap();
        operator
            .process(&context, create_video_tag(15_000, false), &mut |item| {
                push(&mut output, item)
            })
            .unwrap();
        for i in 0..GopSortOperator::MAX_GOP_TAGS as u32 {
            operator
                .process(&context, create_audio_tag(15_000 + i), &mut |item| {
                    push(&mut output, item)
                })
                .unwrap();
        }
        // The last audio tag triggered the partial flush and sits alone in gop_tags.
        let flushed_before_reset = output.len();
        assert_eq!(flushed_before_reset, 1 + GopSortOperator::MAX_GOP_TAGS);

        operator
            .process(&context, create_video_tag(0, true), &mut |item| {
                push(&mut output, item)
            })
            .unwrap();
        operator
            .finish(&context, &mut |item| push(&mut output, item))
            .unwrap();
        // Pre-reset audio must appear BEFORE the reset keyframe at ts=0.
        let tail = &output[flushed_before_reset..];
        assert_eq!(
            tail,
            &[
                create_audio_tag(15_000 + GopSortOperator::MAX_GOP_TAGS as u32 - 1),
                create_video_tag(0, true),
            ]
        );

        // 2. When gop_tags is already at MAX_GOP_TAGS upon a keyframe arrival,
        //    the keyframe flushes instead of re-carrying MAX_GOP_TAGS - 1 audio tags.
        let mut cap_op = GopSortOperator::new(context.clone());
        let mut cap_out = Vec::new();
        cap_op
            .process(&context, create_test_header(), &mut |item| {
                push(&mut cap_out, item)
            })
            .unwrap();
        cap_op
            .process(&context, create_video_tag(0, true), &mut |item| {
                push(&mut cap_out, item)
            })
            .unwrap();
        for i in 1..GopSortOperator::MAX_GOP_TAGS as u32 {
            cap_op
                .process(&context, create_audio_tag(50_000 + i), &mut |item| {
                    push(&mut cap_out, item)
                })
                .unwrap();
        }
        // Buffer is now exactly MAX_GOP_TAGS (1 keyframe + MAX_GOP_TAGS - 1 audio).
        assert_eq!(cap_out.len(), 1);
        cap_op
            .process(&context, create_video_tag(1_000, true), &mut |item| {
                push(&mut cap_out, item)
            })
            .unwrap();
        assert_eq!(
            cap_out.len(),
            1 + GopSortOperator::MAX_GOP_TAGS,
            "keyframe at MAX_GOP_TAGS must flush all buffered tags rather than re-carrying them"
        );
    }

    #[test]
    fn video_without_keyframes_flushes_at_byte_cap_and_retains_video_clock() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let frame_a = create_video_tag_with_size(15_000, false, 200);
        let frame_b = create_video_tag_with_size(15_040, false, 200);
        let audio = create_audio_tag(15_080);
        let cap = frame_a.size() + frame_b.size();
        let mut operator = GopSortOperator::with_max_gop_bytes(context.clone(), cap);
        let mut output = Vec::new();
        let mut push = |item| {
            operator
                .process(&context, item, &mut |item| {
                    output.push(item);
                    Ok(())
                })
                .unwrap();
            (output.len(), operator.buffered_bytes())
        };

        push(create_test_header());
        push(frame_a.clone());
        assert_eq!(push(frame_b.clone()), (1, cap));
        // Audio triggers the flush without replacing the video clock.
        assert_eq!(push(audio.clone()), (3, audio.size()));

        // The last video timestamp (15_040) distinguishes the clock reset
        // from audio arriving ahead of a keyframe on the same timeline.
        let reset_keyframe = create_video_tag(0, true);
        push(reset_keyframe.clone());
        operator
            .finish(&context, &mut |item| {
                output.push(item);
                Ok(())
            })
            .unwrap();
        assert_eq!(operator.buffered_bytes(), 0);
        assert_eq!(
            output,
            [
                create_test_header(),
                frame_a,
                frame_b,
                audio,
                reset_keyframe
            ]
        );
    }

    #[test]
    fn audio_pressure_releases_only_the_oldest_packets_in_order() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let cap = 3 * create_audio_tag(0).size();
        let mut operator = GopSortOperator::with_max_gop_bytes(context.clone(), cap);
        let input = [
            create_test_header(),
            create_video_tag(0, true),
            create_audio_tag(100),
            create_audio_tag(200),
            create_audio_tag(300),
            create_audio_tag(400),
            create_video_tag(200, true),
        ];
        let mut output = Vec::new();
        let mut emit = |item| {
            output.push(item);
            Ok(())
        };
        for item in input {
            operator.process(&context, item, &mut emit).unwrap();
            assert!(operator.buffered_bytes() <= cap);
        }
        operator.finish(&context, &mut emit).unwrap();
        assert_eq!(
            output,
            [
                create_test_header(),
                create_video_tag(0, true),
                create_audio_tag(100),
                create_video_tag(200, true),
                create_audio_tag(200),
                create_audio_tag(300),
                create_audio_tag(400),
            ]
        );
    }

    #[test]
    fn large_keyframe_does_not_displace_leading_audio_into_the_previous_gop() {
        let context = StreamerContext::arc_new(CancellationToken::new());
        let key = create_video_tag_with_size(2000, true, 80);
        let cap = key.size();
        let mut operator = GopSortOperator::with_max_gop_bytes(context.clone(), cap);
        let mut output = Vec::new();
        let mut emit = |item| {
            output.push(item);
            Ok(())
        };
        for item in [
            create_test_header(),
            create_video_tag(0, true),
            create_audio_tag(2050),
            key.clone(),
            create_video_tag(2040, false),
        ] {
            operator.process(&context, item, &mut emit).unwrap();
            assert!(operator.buffered_bytes() <= cap);
        }
        operator.finish(&context, &mut emit).unwrap();
        assert_eq!(
            output,
            [
                create_test_header(),
                create_video_tag(0, true),
                key,
                create_video_tag(2040, false),
                create_audio_tag(2050)
            ]
        );
    }

    #[test]
    fn keyframe_at_byte_cap_still_carries_leading_audio() {
        let context = StreamerContext::arc_new(CancellationToken::new());

        // When a keyframe arrives while the buffer is already at the byte cap
        // (so buffered_bytes + keyframe > cap), the keyframe branch must still
        // run first and carry leading audio into the new GOP.
        let kf0 = create_video_tag_with_size(0, true, 300);
        let lead_audio = create_audio_tag(2_050);
        let kf2 = create_video_tag_with_size(2_000, true, 100);
        let p2 = create_video_tag_with_size(2_040, false, 64);
        let cap = kf0.size() + lead_audio.size();

        let mut operator = GopSortOperator::with_max_gop_bytes(context.clone(), cap);
        let mut output = Vec::new();
        let mut emit = |item| {
            output.push(item);
            Ok(())
        };
        for item in [
            create_test_header(),
            kf0.clone(),
            lead_audio.clone(),
            kf2.clone(),
            p2.clone(),
        ] {
            operator.process(&context, item, &mut emit).unwrap();
        }
        operator.finish(&context, &mut emit).unwrap();

        assert_eq!(operator.buffered_bytes(), 0);
        assert_eq!(
            output,
            vec![create_test_header(), kf0, kf2, p2, lead_audio],
            "keyframe at byte cap must preserve take_leading_audio ordering"
        );
    }
}
