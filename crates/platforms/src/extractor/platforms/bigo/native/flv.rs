//! Frames to FLV.
//!
//! H.264 goes out as legacy AVC tags. HEVC goes out as Enhanced RTMP `hvc1`
//! tags, because FFmpeg does not read the legacy HEVC codec id. AAC goes
//! out as raw frames after an AudioSpecificConfig. The stream carries no
//! `onMetaData`; the FLV processing that follows writes it.
//!
//! A video sequence header is written only when the decoder configuration
//! changes: codec, picture size, profile, tier, level, chroma format or bit
//! depth. The FLV processing that follows starts a new file at each one.
//! Some sources rewrite their parameter sets every few seconds without such
//! a change (an encoder noting its current frame rate, or alternating
//! between two picture parameter sets), so keyframes also carry their own
//! parameter sets in-band, and decoders use the ones each frame was coded
//! with.
//!
//! Tag times are the source's ms clock, counted from the first video
//! keyframe. The source clock is shared by both tracks and runs on across
//! media reconnects, so a reconnect continues the same timeline and the
//! frames it repeats are dropped.

use std::collections::VecDeque;
use std::io;

use ::flv::audio::SoundFormat;
use ::flv::avc::AvcPacketType;
use ::flv::video::{EnhancedPacketType, VideoCodecId, VideoFourCC, VideoFrameType};
use ::flv::{FlvData, FlvHeader, FlvTag, FlvTagType};
use bytes::{BufMut, Bytes};
use h264::{AVCDecoderConfigurationRecord, NALUnitType as AvcNal};
use h265::{HEVCDecoderConfigurationRecord, NALUnitType as HevcNal};
use tracing::debug;

use super::NativeError;
use super::depacketize::{AudioFrame, VideoCodec, VideoFrame};

/// Audio buffered while waiting for the first keyframe or pacing ahead-of-video
/// audio from BIGO's separate audio connection (up to ~95–190 s of AAC / < 2 MB).
const MAX_HELD_AUDIO: usize = 4096;
/// Maximum audio lead (ms) emitted immediately ahead of the latest video DTS;
/// audio further ahead is paced in `held_audio` until video catches up so the
/// output FLV stays tightly interleaved and codec switches never leak audio.
const AUDIO_PACE_LEAD_MS: i32 = 100;
/// A frame this many ms behind its track's previous one means the source
/// clock was reset; anything closer is a repeat.
const CLOCK_RESET_MS: i32 = 10_000;
/// A forward jump larger than this (2 min) also means the source switched to
/// another clock epoch (e.g. an alternate substream or encoder reset) rather
/// than a reconnect pause, which is bounded by stream timeouts (~75 s).
const FORWARD_CLOCK_RESET_MS: i32 = 120_000;
/// Maximum plausible video composition time offset `pts - dts` (ms).
/// H.264/HEVC DPB reordering is at most 16 frames (typically <= 200 ms on
/// BIGO); anything outside `0..=MAX_COMPOSITION_TIME_MS` indicates a corrupt
/// wire timestamp or encoder reconfigure glitch.
const MAX_COMPOSITION_TIME_MS: i32 = 5_000;
/// Maximum A/V distance (ms) for tie-breaker reset matching (`keyframe_needed`
/// or crossing `pre_reset_audio`), preventing pre-reset frames during a 10–20 s
/// backward reset from prematurely matching distant post-reset audio.
const RESET_MATCH_TOLERANCE_MS: u32 = 1_000;

/// AAC, 44 kHz, 16-bit, stereo: the values FLV requires for AAC.
const AAC_TAG_HEADER: u8 = (SoundFormat::Aac as u8) << 4 | 0x0f;
const AAC_SEQUENCE_HEADER: u8 = 0;
const AAC_RAW: u8 = 1;

/// Turns frames into FLV, keeping one timeline across media reconnects.
#[derive(Default)]
pub(super) struct Muxer {
    header_written: bool,
    /// What the last video sequence header announced.
    video_format: Option<VideoFormat>,
    audio_config: Option<[u8; 2]>,
    /// `None` until a keyframe starts the timeline, and again after a clock
    /// reset.
    timeline: Option<Timeline>,
    /// Source times of the last accepted frames, per track.
    last_video: Option<u32>,
    last_audio: Option<u32>,
    /// Coordinates cross-track source clock resets across the independent
    /// video and audio TCP connections.
    reset_sync: ResetSync,
    /// The latest tag time written.
    last_tag_time: Option<u32>,
    /// Audio held before the timeline starts or paced ahead of `last_video`.
    held_audio: VecDeque<AudioFrame>,
    /// Video waits for a keyframe, because what follows may not continue
    /// what was written.
    keyframe_needed: bool,
    video_frames: u64,
    audio_frames: u64,
}

/// Cross-track synchronization state during a source clock reset.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum ResetSync {
    #[default]
    Synced,
    /// Audio jumped backward from `pre_reset_audio` into a new clock before
    /// video did; `held_audio` buffers post-reset audio while pre-reset video
    /// keeps emitting.
    AwaitingVideo { pre_reset_audio: u32 },
    /// Video jumped into a new clock from `pre_reset_video` before audio did;
    /// late pre-reset audio is dropped until audio enters the new clock (or
    /// video returns to the original clock).
    AwaitingAudio { pre_reset_video: u32 },
}

impl ResetSync {
    fn awaiting_video(self) -> bool {
        matches!(self, Self::AwaitingVideo { .. })
    }

    fn awaiting_audio(self) -> bool {
        matches!(self, Self::AwaitingAudio { .. })
    }
}

/// Shortest distance between two wrapping 32-bit timestamps.
fn wrapping_distance(a: u32, b: u32) -> u32 {
    (a.wrapping_sub(b) as i32).unsigned_abs()
}

/// Wrapping distance from `point` to the inclusive interval `[start, end]`
/// (where `end` is at or after `start` in wrapping 32-bit time).
fn interval_distance(point: u32, start: u32, end: u32) -> u32 {
    if point.wrapping_sub(start) <= end.wrapping_sub(start) {
        return 0;
    }
    wrapping_distance(point, start).min(wrapping_distance(point, end))
}

/// The parameter sets of a keyframe.
enum ParameterSets {
    H264 { sps: Bytes, pps: Bytes },
    Hevc { vps: Bytes, sps: Bytes, pps: Bytes },
}

/// What a decoder must be told before the frames that change it.
#[derive(PartialEq, Eq)]
struct VideoFormat {
    codec: VideoCodec,
    width: u64,
    height: u64,
    profile: u8,
    tier: bool,
    level: u8,
    chroma_format: u8,
    bit_depth_luma_minus8: u8,
    bit_depth_chroma_minus8: u8,
}

/// Maps source times to tag times.
#[derive(Clone, Copy)]
struct Timeline {
    /// The source time of tag time `offset`.
    base: u32,
    offset: u32,
}

impl Timeline {
    /// `None` for a time before the base.
    fn tag_time(self, source: u32) -> Option<u32> {
        let since = source.wrapping_sub(self.base) as i32;
        (since >= 0).then(|| self.offset.wrapping_add(since as u32))
    }
}

/// Whether `time` repeats or precedes `last`, and whether by so much that
/// the clock was reset.
enum Order {
    Next,
    Repeat,
    Reset,
}

fn order(time: u32, last: Option<u32>) -> Order {
    let Some(last) = last else {
        return Order::Next;
    };
    match time.wrapping_sub(last) as i32 {
        delta if !(-CLOCK_RESET_MS..=FORWARD_CLOCK_RESET_MS).contains(&delta) => Order::Reset,
        delta if delta <= 0 => Order::Repeat,
        _ => Order::Next,
    }
}

impl Muxer {
    /// Writes no more video until a keyframe: the frames that follow may be
    /// of another substream than those written.
    pub(super) fn wait_for_keyframe(&mut self) {
        self.keyframe_needed = true;
    }

    /// Video frames written so far.
    pub(super) fn video_frames(&self) -> u64 {
        self.video_frames
    }

    /// Whether any audio (sequence header or frames) has been observed.
    pub(super) fn has_audio(&self) -> bool {
        self.audio_frames > 0 || self.audio_config.is_some()
    }

    /// Appends the tags for a video frame to `out`, after the file header
    /// and a sequence header when needed. Before the first keyframe, and
    /// after [`Self::wait_for_keyframe`] until the next, frames are dropped.
    pub(super) fn push_video(
        &mut self,
        frame: VideoFrame,
        out: &mut Vec<FlvData>,
    ) -> Result<(), NativeError> {
        let nalus = annex_b_nalus(&frame.data);
        let parameter_sets = frame
            .keyframe
            .then(|| ParameterSets::find(frame.codec, &nalus))
            .flatten();
        let format = match parameter_sets.as_ref().map(ParameterSets::format) {
            Some(Ok(format)) => Some(format),
            Some(Err(error)) => {
                debug!(
                    %error,
                    codec = ?frame.codec,
                    "video keyframe parameter sets unreadable; dropped"
                );
                self.keyframe_needed = true;
                return Ok(());
            }
            None => None,
        };
        let format_changed = format.is_some() && format != self.video_format;
        if self.video_format.as_ref().map(|format| format.codec) != Some(frame.codec)
            && !format_changed
        {
            // Nothing describes this codec yet.
            return Ok(());
        }
        let sequence_header = if format_changed && let Some(parameter_sets) = &parameter_sets {
            match parameter_sets.sequence_header() {
                Ok(body) => Some(body),
                Err(error) => {
                    debug!(
                        %error,
                        codec = ?frame.codec,
                        "video sequence header unreadable; dropped"
                    );
                    self.keyframe_needed = true;
                    return Ok(());
                }
            }
        } else {
            None
        };

        let (dts, composition_time) = self.sanitize_video_timing(frame.pts, frame.dts);
        let mut reanchor_switch = false;
        match order(dts, self.last_video) {
            Order::Reset
                if self.reset_sync == ResetSync::Synced
                    && self.last_video.is_some_and(|prev| {
                        dts.wrapping_sub(prev) as i32 > FORWARD_CLOCK_RESET_MS
                    })
                    && self.timeline.is_some_and(|t| t.tag_time(dts).is_some())
                    && self.last_audio.is_some_and(|audio| {
                        wrapping_distance(dts, audio) < CLOCK_RESET_MS as u32
                    }) =>
            {
                // Video caught up to paced audio already advancing on this
                // clock; stay on the active timeline so `held_audio` drains.
            }
            Order::Reset => self.on_video_clock_reset(),
            Order::Next | Order::Repeat if self.matches_post_reset_audio(dts) => {
                self.on_video_clock_reset();
            }
            Order::Next => {}
            Order::Repeat if frame.switched && frame.keyframe => {
                reanchor_switch = true;
            }
            Order::Repeat => {
                // Dropping a repeated/overlapping keyframe or reference frame
                // invalidates the rest of its GOP, so wait for the next keyframe.
                self.keyframe_needed = true;
                return Ok(());
            }
        }
        if self.keyframe_needed && !frame.keyframe {
            return Ok(());
        }

        if reanchor_switch {
            // Re-anchor while preserving `held_audio` / `last_audio`: audio
            // paced during the switch confirmation window still belongs to this
            // clock and is strictly ahead of `dts`.
            self.timeline = None;
            self.last_video = None;
        }

        let had_timeline = self.timeline.is_some();
        let timeline = match self.timeline {
            Some(timeline) => timeline,
            None if frame.keyframe => {
                if let ResetSync::AwaitingAudio { pre_reset_video } = self.reset_sync
                    && Self::returned_to_audio_clock(dts, pre_reset_video, self.last_audio)
                {
                    // Keyframe anchored back on the clock audio never left
                    // (e.g. after a stray off-clock frame or brief substream).
                    self.reset_sync = ResetSync::Synced;
                }
                let timeline = Timeline {
                    base: dts,
                    offset: self.last_tag_time.map_or(0, |time| time.wrapping_add(1)),
                };
                self.timeline = Some(timeline);
                timeline
            }
            None => return Ok(()),
        };
        let Some(time) = timeline.tag_time(dts) else {
            return Ok(());
        };

        self.write_header(out);
        let can_drain_audio = !self.reset_sync.awaiting_video();
        if had_timeline && can_drain_audio {
            // Drain paced audio strictly before this video frame (and before any
            // new VideoSequenceHeader) so codec/resolution splits never leak
            // audio belonging to the new segment into the old one.
            self.drain_held_audio(timeline, dts, false, out);
        }
        if let Some(sequence_header) = sequence_header {
            out.push(video_tag(time, sequence_header));
            self.video_format = format;
        }
        out.push(video_tag(
            time,
            coded_frame(frame.codec, frame.keyframe, composition_time, &nalus),
        ));
        self.last_video = Some(dts);
        self.wrote(time);
        self.video_frames += 1;
        if frame.keyframe {
            self.keyframe_needed = false;
        }

        if can_drain_audio {
            self.drain_held_audio(
                timeline,
                dts.wrapping_add(AUDIO_PACE_LEAD_MS as u32),
                true,
                out,
            );
            if !had_timeline
                && self.audio_config.is_none()
                && let Some(front) = self.held_audio.front()
            {
                self.write_audio_config(time, front.header.audio_specific_config(), out);
            }
        }
        Ok(())
    }

    /// Appends or paces an audio frame. Audio from before the first keyframe is
    /// dropped once the timeline starts; audio running more than
    /// [`AUDIO_PACE_LEAD_MS`] ahead of video is held until video catches up.
    pub(super) fn push_audio(
        &mut self,
        frame: AudioFrame,
        out: &mut Vec<FlvData>,
    ) -> Result<(), NativeError> {
        if frame.header.raw_data_blocks != 1 {
            return Err(NativeError::Unsupported("AAC frames of several blocks"));
        }

        if self.reset_sync.awaiting_audio() {
            if !self.matches_post_reset_video(frame.pts) {
                return Ok(());
            }
            self.reset_sync = ResetSync::Synced;
            self.last_audio = Some(frame.pts);
        } else {
            match order(frame.pts, self.last_audio) {
                Order::Next => self.last_audio = Some(frame.pts),
                Order::Repeat => return Ok(()),
                Order::Reset => {
                    let prev_audio = self.last_audio;
                    self.held_audio.clear();
                    self.last_audio = Some(frame.pts);
                    let on_active_timeline = self
                        .timeline
                        .is_some_and(|timeline| timeline.tag_time(frame.pts).is_some());
                    if let ResetSync::AwaitingVideo { pre_reset_audio } = self.reset_sync
                        && on_active_timeline
                        && (1..=FORWARD_CLOCK_RESET_MS)
                            .contains(&(frame.pts.wrapping_sub(pre_reset_audio) as i32))
                    {
                        // Audio returned to the pre-reset clock (e.g. after a
                        // stray corrupt audio timestamp, possibly followed by a
                        // mic mute) without video leaving.
                        self.reset_sync = ResetSync::Synced;
                    } else if self.reset_sync == ResetSync::Synced
                        && on_active_timeline
                        && prev_audio.is_some_and(|prev| {
                            frame.pts.wrapping_sub(prev) as i32 > FORWARD_CLOCK_RESET_MS
                        })
                        && self.last_video.is_some_and(|video| {
                            wrapping_distance(frame.pts, video) < CLOCK_RESET_MS as u32
                        })
                    {
                        // Audio resumed on the active video clock after a long
                        // silence; stay synced without forcing a video reset.
                    } else if self.timeline.is_some()
                        && !self.reset_sync.awaiting_video()
                        && let Some(pre_reset_audio) = prev_audio
                    {
                        // Audio reset before video: keep emitting pre-reset
                        // video on the old timeline while buffering post-reset
                        // audio until video resets too.
                        self.reset_sync = ResetSync::AwaitingVideo { pre_reset_audio };
                    }
                }
            }
        }

        let Some(timeline) = self.active_timeline() else {
            if self.held_audio.len() == MAX_HELD_AUDIO {
                self.held_audio.pop_front();
            }
            self.held_audio.push_back(frame);
            return Ok(());
        };
        if timeline.tag_time(frame.pts).is_none() {
            return Ok(());
        }

        let ahead = self.last_video.is_some_and(|last_video| {
            frame.pts.wrapping_sub(last_video) as i32 > AUDIO_PACE_LEAD_MS
        });
        if !ahead && self.held_audio.is_empty() {
            self.emit_audio(timeline, frame, out);
            return Ok(());
        }

        if self.audio_config.is_none() {
            self.write_audio_config(
                self.last_tag_time.unwrap_or(0),
                frame.header.audio_specific_config(),
                out,
            );
        }
        // Pop before pushing at `MAX_HELD_AUDIO` (a power of two) so the
        // `VecDeque` ring buffer never doubles capacity on steady-state overflow.
        if self.held_audio.len() == MAX_HELD_AUDIO
            && let Some(oldest) = self.held_audio.pop_front()
        {
            self.emit_audio(timeline, oldest, out);
        }
        self.held_audio.push_back(frame);
        Ok(())
    }

    /// Drains any paced audio remaining on the active timeline when a started
    /// broadcast ends cleanly.
    pub(super) fn finish(&mut self, out: &mut Vec<FlvData>) {
        let Some(timeline) = self.active_timeline() else {
            self.held_audio.clear();
            return;
        };
        out.reserve(self.held_audio.len());
        while let Some(frame) = self.held_audio.pop_front() {
            self.emit_audio(timeline, frame, out);
        }
    }

    fn active_timeline(&self) -> Option<Timeline> {
        self.timeline.filter(|_| !self.reset_sync.awaiting_video())
    }

    fn write_audio_config(&mut self, time: u32, config: [u8; 2], out: &mut Vec<FlvData>) {
        if self.audio_config != Some(config) {
            out.push(audio_tag(time, AAC_SEQUENCE_HEADER, &config));
            self.audio_config = Some(config);
        }
    }

    fn drain_held_audio(
        &mut self,
        timeline: Timeline,
        cutoff_dts: u32,
        inclusive: bool,
        out: &mut Vec<FlvData>,
    ) {
        while let Some(front) = self.held_audio.front() {
            let delta = front.pts.wrapping_sub(cutoff_dts) as i32;
            let ready = if inclusive { delta <= 0 } else { delta < 0 };
            if !ready {
                break;
            }
            if let Some(frame) = self.held_audio.pop_front() {
                self.emit_audio(timeline, frame, out);
            }
        }
    }

    fn emit_audio(&mut self, timeline: Timeline, frame: AudioFrame, out: &mut Vec<FlvData>) {
        let Some(time) = timeline.tag_time(frame.pts) else {
            return;
        };
        self.write_audio_config(time, frame.header.audio_specific_config(), out);
        let raw = frame
            .data
            .get(frame.header.header_length..)
            .unwrap_or_default();
        out.push(audio_tag(time, AAC_RAW, raw));
        self.wrote(time);
        self.audio_frames += 1;
    }

    fn write_header(&mut self, out: &mut Vec<FlvData>) {
        if !self.header_written {
            out.push(FlvData::Header(FlvHeader::new(true, true)));
            self.header_written = true;
        }
    }

    fn wrote(&mut self, time: u32) {
        if self
            .last_tag_time
            .is_none_or(|last| time.wrapping_sub(last) as i32 > 0)
        {
            self.last_tag_time = Some(time);
        }
    }

    /// Returns `(dts, composition_time)` with `composition_time` guaranteed in
    /// `0..=MAX_COMPOSITION_TIME_MS`.
    ///
    /// On encoder reconfigurations BIGO occasionally emits a frame whose `dts`
    /// jumps to another epoch while `pts` stays on the active clock, yielding a
    /// wildly negative `pts - dts` that would clamp to `-8_388_608 ms` and
    /// corrupt both the timeline and downstream duration calculation. When
    /// `pts` and `dts` disagree by more than [`MAX_COMPOSITION_TIME_MS`], keep
    /// whichever timestamp stays near a live clock and zero the offset.
    fn sanitize_video_timing(&self, pts: u32, dts: u32) -> (u32, i32) {
        let raw_cts = pts.wrapping_sub(dts) as i32;
        if (0..=MAX_COMPOSITION_TIME_MS).contains(&raw_cts) {
            return (dts, raw_cts);
        }
        if raw_cts.unsigned_abs() > MAX_COMPOSITION_TIME_MS as u32 {
            let repaired_dts = if !self.near_known_clock(dts) && self.near_known_clock(pts) {
                pts
            } else {
                dts
            };
            debug!(
                pts,
                dts, raw_cts, repaired_dts, "video pts/dts mismatch; zeroed composition time"
            );
            return (repaired_dts, 0);
        }
        (dts, 0)
    }

    fn near_known_clock(&self, time: u32) -> bool {
        let near = |reference: u32| wrapping_distance(time, reference) <= CLOCK_RESET_MS as u32;
        self.last_video.is_some_and(near)
            || (!self.reset_sync.awaiting_audio() && self.last_audio.is_some_and(near))
    }

    /// Whether a keyframe anchoring a new timeline at `dts` while
    /// `AwaitingAudio { pre_reset_video }` returned to the clock audio never
    /// left rather than staying on a new reset epoch.
    fn returned_to_audio_clock(dts: u32, pre_reset_video: u32, last_audio: Option<u32>) -> bool {
        let delta = dts.wrapping_sub(pre_reset_video) as i32;
        (1..=FORWARD_CLOCK_RESET_MS).contains(&delta)
            || (delta >= -CLOCK_RESET_MS
                && last_audio
                    .is_some_and(|audio| wrapping_distance(dts, audio) < CLOCK_RESET_MS as u32))
    }

    fn on_video_clock_reset(&mut self) {
        let prev_video = self.last_video;
        self.timeline = None;
        self.last_video = None;
        match self.reset_sync {
            ResetSync::AwaitingVideo { .. } => {
                // Audio already reset and `held_audio` holds post-reset frames.
                self.reset_sync = ResetSync::Synced;
            }
            ResetSync::AwaitingAudio { .. } => {
                self.held_audio.clear();
            }
            ResetSync::Synced => {
                self.held_audio.clear();
                if let (Some(_), Some(pre_reset_video)) = (self.last_audio, prev_video) {
                    self.reset_sync = ResetSync::AwaitingAudio { pre_reset_video };
                }
            }
        }
    }

    /// Whether `video_dts` matches buffered post-reset audio while waiting for
    /// video to follow an audio clock reset.
    fn matches_post_reset_audio(&self, video_dts: u32) -> bool {
        let ResetSync::AwaitingVideo { pre_reset_audio } = self.reset_sync else {
            return false;
        };
        let Some(latest_audio) = self.last_audio else {
            return false;
        };
        let first_audio = self
            .held_audio
            .front()
            .map_or(latest_audio, |frame| frame.pts);
        let dist_to_audio = interval_distance(video_dts, first_audio, latest_audio);
        if dist_to_audio >= CLOCK_RESET_MS as u32 {
            return false;
        }
        let Some(last_video) = self.last_video else {
            return true;
        };
        let dist_to_video = wrapping_distance(video_dts, last_video);
        if dist_to_audio < dist_to_video || (dist_to_audio == 0 && video_dts == last_video) {
            return true;
        }
        dist_to_audio <= RESET_MATCH_TOLERANCE_MS
            && (self.keyframe_needed || video_dts.wrapping_sub(pre_reset_audio) as i32 > 0)
    }

    /// Whether `audio_pts` belongs to the new video clock while waiting for
    /// audio to follow a video clock reset.
    fn matches_post_reset_video(&self, audio_pts: u32) -> bool {
        if matches!(order(audio_pts, self.last_audio), Order::Reset) {
            return true;
        }
        let (Some(last_video), Some(last_audio)) = (self.last_video, self.last_audio) else {
            return false;
        };
        let dist_to_video = wrapping_distance(audio_pts, last_video);
        let dist_to_audio = wrapping_distance(audio_pts, last_audio);
        dist_to_video < dist_to_audio && dist_to_video < CLOCK_RESET_MS as u32
    }
}

impl ParameterSets {
    /// The parameter sets in an access unit, if it has a complete set.
    fn find(codec: VideoCodec, nalus: &[&[u8]]) -> Option<Self> {
        let find = |kind| {
            nalus
                .iter()
                .find(|nalu| nal_type(codec, nalu) == Some(kind))
                .map(|nalu| Bytes::copy_from_slice(nalu))
        };
        Some(match codec {
            VideoCodec::H264 => Self::H264 {
                sps: find(AvcNal::SPS as u8)?,
                pps: find(AvcNal::PPS as u8)?,
            },
            VideoCodec::Hevc => Self::Hevc {
                vps: find(HevcNal::VpsNut as u8)?,
                sps: find(HevcNal::SpsNut as u8)?,
                pps: find(HevcNal::PpsNut as u8)?,
            },
        })
    }

    fn format(&self) -> Result<VideoFormat, NativeError> {
        Ok(match self {
            Self::H264 { sps, .. } => {
                let sps = h264::Sps::parse_with_emulation_prevention(io::Cursor::new(sps))
                    .map_err(invalid)?;
                // Without the extension: 4:2:0 at 8 bits.
                let ext = sps.ext.as_ref();
                VideoFormat {
                    codec: VideoCodec::H264,
                    width: sps.width(),
                    height: sps.height(),
                    profile: sps.profile_idc,
                    tier: false,
                    level: sps.level_idc,
                    chroma_format: ext.map_or(1, |ext| ext.chroma_format_idc),
                    bit_depth_luma_minus8: ext.map_or(0, |ext| ext.bit_depth_luma_minus8),
                    bit_depth_chroma_minus8: ext.map_or(0, |ext| ext.bit_depth_chroma_minus8),
                }
            }
            Self::Hevc { sps, .. } => {
                let sps = h265::SpsNALUnit::parse(io::Cursor::new(sps))
                    .map_err(invalid)?
                    .rbsp;
                let general = &sps.profile_tier_level.general_profile;
                VideoFormat {
                    codec: VideoCodec::Hevc,
                    width: sps.cropped_width(),
                    height: sps.cropped_height(),
                    profile: general.profile_idc,
                    tier: general.tier_flag,
                    level: general.level_idc.unwrap_or_default(),
                    chroma_format: sps.chroma_format_idc,
                    bit_depth_luma_minus8: sps.bit_depth_luma_minus8,
                    bit_depth_chroma_minus8: sps.bit_depth_chroma_minus8,
                }
            }
        })
    }

    /// The body of the sequence header tag.
    fn sequence_header(&self) -> Result<Vec<u8>, NativeError> {
        let mut body = Vec::with_capacity(256);
        match self {
            Self::H264 { sps, pps } => {
                body.put_u8(video_tag_byte(
                    VideoFrameType::KeyFrame,
                    VideoCodecId::Avc as u8,
                ));
                body.put_u8(AvcPacketType::SeqHdr as u8);
                body.put_bytes(0, 3);
                AVCDecoderConfigurationRecord::from_parameter_sets(sps.clone(), pps.clone())
                    .and_then(|record| record.build(&mut body))
                    .map_err(invalid)?;
            }
            Self::Hevc { vps, sps, pps } => {
                body.put_u8(enhanced_tag_byte(
                    VideoFrameType::KeyFrame,
                    EnhancedPacketType::SEQUENCE_START,
                ));
                body.put_slice(&VideoFourCC::Hvc1.as_bytes());
                HEVCDecoderConfigurationRecord::from_parameter_sets(
                    vps.clone(),
                    sps.clone(),
                    pps.clone(),
                )
                .and_then(|record| record.mux(&mut body))
                .map_err(invalid)?;
            }
        }
        Ok(body)
    }
}

/// The body of a frame's tag: its NAL units, 4-byte length-prefixed, without
/// access unit delimiters. Parameter sets stay in-band.
fn coded_frame(
    codec: VideoCodec,
    keyframe: bool,
    composition_time: i32,
    nalus: &[&[u8]],
) -> Vec<u8> {
    let frame_type = if keyframe {
        VideoFrameType::KeyFrame
    } else {
        VideoFrameType::InterFrame
    };
    let size = nalus.iter().map(|nalu| 4 + nalu.len()).sum::<usize>();
    let mut body = Vec::with_capacity(8 + size);
    match codec {
        VideoCodec::H264 => {
            body.put_u8(video_tag_byte(frame_type, VideoCodecId::Avc as u8));
            body.put_u8(AvcPacketType::Nalu as u8);
        }
        VideoCodec::Hevc => {
            body.put_u8(enhanced_tag_byte(
                frame_type,
                EnhancedPacketType::CODED_FRAMES,
            ));
            body.put_slice(&VideoFourCC::Hvc1.as_bytes());
        }
    }
    // SI24.
    let composition_time = composition_time.clamp(-(1 << 23), (1 << 23) - 1);
    body.put_slice(&composition_time.to_be_bytes()[1..]);
    let delimiter = match codec {
        VideoCodec::H264 => AvcNal::AccessUnitDelimiter as u8,
        VideoCodec::Hevc => HevcNal::AudNut as u8,
    };
    for nalu in nalus {
        if nal_type(codec, nalu) == Some(delimiter) {
            continue;
        }
        body.put_u32(nalu.len() as u32);
        body.put_slice(nalu);
    }
    body
}

fn invalid(error: io::Error) -> NativeError {
    NativeError::Protocol(format!("video parameter sets: {error}"))
}

fn video_tag_byte(frame_type: VideoFrameType, codec_id: u8) -> u8 {
    (frame_type as u8) << 4 | codec_id
}

fn enhanced_tag_byte(frame_type: VideoFrameType, packet_type: EnhancedPacketType) -> u8 {
    0x80 | (frame_type as u8) << 4 | packet_type.0
}

fn video_tag(time: u32, body: Vec<u8>) -> FlvData {
    FlvData::Tag(FlvTag::new(time, 0, FlvTagType::Video, false, body.into()))
}

fn audio_tag(time: u32, packet_type: u8, payload: &[u8]) -> FlvData {
    let mut body = Vec::with_capacity(2 + payload.len());
    body.put_u8(AAC_TAG_HEADER);
    body.put_u8(packet_type);
    body.put_slice(payload);
    FlvData::Tag(FlvTag::new(time, 0, FlvTagType::Audio, false, body.into()))
}

fn nal_type(codec: VideoCodec, nalu: &[u8]) -> Option<u8> {
    let first = *nalu.first()?;
    Some(match codec {
        VideoCodec::H264 => first & 0x1f,
        VideoCodec::Hevc => first >> 1 & 0x3f,
    })
}

/// The NAL units of an Annex B access unit, between 3- or 4-byte start
/// codes, without trailing zero bytes.
fn annex_b_nalus(data: &[u8]) -> Vec<&[u8]> {
    let mut nalus = Vec::new();
    let mut start = None;
    let mut at = 0;
    while at + 3 <= data.len() {
        if data[at..at + 3] == [0, 0, 1] {
            if let Some(start) = start {
                nalus.push(&data[start..at]);
            }
            at += 3;
            start = Some(at);
        } else {
            at += 1;
        }
    }
    if let Some(start) = start {
        nalus.push(&data[start..]);
    }
    for nalu in &mut nalus {
        while let [rest @ .., 0] = nalu {
            *nalu = rest;
        }
    }
    nalus.retain(|nalu| !nalu.is_empty());
    nalus
}

#[cfg(test)]
pub(super) mod tests {
    use ::flv::avc::AvcPacket;
    use ::flv::hevc::HevcPacket;
    use ::flv::tag::SequenceHeader;
    use ::flv::video::{EnhancedPacket, VideoTagBody};
    use aac::AdtsHeader;

    use super::*;

    // Parameter sets of a live HEVC stream and of the H.264 substream the
    // server switched it to.
    const VPS: &[u8] = b"\x40\x01\x0c\x01\xff\xff\x01\x60\x00\x00\x03\x00\xb0\x00\x00\x03\x00\x00\x03\x00\x5a\x17\x02\x40";
    const SPS: &[u8] = b"\x42\x01\x01\x01\x60\x00\x00\x03\x00\xb0\x00\x00\x03\x00\x00\x03\x00\x5a\xa0\x04\x42\x00\xe4\x77\x3e\x20\x5e\xe4\x59\x14\xbf\xf2\xe7\xf1\x3f\xa9\xa8\x08\x08\x08\x04";
    const PPS: &[u8] = b"\x44\x01\xc0\x72\xf0\x53\x24";
    pub(crate) const AVC_SPS: &[u8] = b"\x67\x4d\x40\x1e\x95\x90\x17\x04\xde\x59\x70\x16\xa0\x20\x20\x28\x00\x00\x1f\x40\x00\x05\xdc\x04\x20";
    pub(crate) const AVC_PPS: &[u8] = b"\x68\xeb\x8f\x20";

    fn video(codec: VideoCodec, keyframe: bool, pts: u32, dts: u32, data: &[u8]) -> VideoFrame {
        VideoFrame {
            codec,
            keyframe,
            switched: false,
            pts,
            dts,
            data: Bytes::copy_from_slice(data),
        }
    }

    /// A frame of a 22.05 kHz AAC stream, with the payload byte `fill`.
    fn audio(pts: u32, fill: u8) -> AudioFrame {
        let data = [&b"\xff\xf1\x5c\x40\x45\xa0\xd0"[..], &[fill; 550]].concat();
        AudioFrame {
            pts,
            header: AdtsHeader::parse(&data).unwrap(),
            data: data.into(),
        }
    }

    pub(crate) fn annex_b(nalus: &[&[u8]]) -> Vec<u8> {
        nalus
            .iter()
            .enumerate()
            // Both start code lengths.
            .flat_map(|(at, nalu)| {
                [
                    if at % 2 == 0 {
                        &b"\0\0\0\x01"[..]
                    } else {
                        b"\0\0\x01"
                    },
                    nalu,
                ]
            })
            .flatten()
            .copied()
            .collect()
    }

    fn length_prefixed(nalus: &[&[u8]]) -> Bytes {
        let mut data = Vec::new();
        for nalu in nalus {
            data.put_u32(nalu.len() as u32);
            data.put_slice(nalu);
        }
        data.into()
    }

    fn tag(data: &FlvData) -> &FlvTag {
        match data {
            FlvData::Tag(tag) => tag,
            other => panic!("not a tag: {other:?}"),
        }
    }

    fn video_body(data: &FlvData) -> VideoTagBody {
        tag(data).decode_video().unwrap().body
    }

    #[test]
    fn frames_become_flv_that_the_flv_and_codec_crates_read_back() {
        let sei: &[u8] = b"\x4e\x01\x05\x01\x80";
        let idr: &[u8] = b"\x26\x01\xaf\x38\x74";
        let trail: &[u8] = b"\x02\x01\xd0\x01";
        let avc_idr: &[u8] = b"\x65\xb8\x04\x13";
        let mut muxer = Muxer::default();
        let mut out = Vec::new();
        // From before the keyframe.
        muxer.push_audio(audio(900, 1), &mut out).unwrap();
        muxer
            .push_video(
                video(
                    VideoCodec::Hevc,
                    true,
                    1085,
                    1000,
                    &annex_b(&[VPS, SPS, PPS, sei, idr]),
                ),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(1010, 2), &mut out).unwrap();
        muxer
            .push_video(
                video(VideoCodec::Hevc, false, 1170, 1042, &annex_b(&[trail])),
                &mut out,
            )
            .unwrap();
        // A switch to H.264.
        muxer
            .push_video(
                video(
                    VideoCodec::H264,
                    true,
                    1084,
                    1084,
                    &annex_b(&[AVC_SPS, AVC_PPS, avc_idr]),
                ),
                &mut out,
            )
            .unwrap();

        assert_eq!(out.len(), 8);
        assert_eq!(out[0], FlvData::Header(FlvHeader::new(true, true)));
        let times: Vec<u32> = out[1..].iter().map(|data| tag(data).timestamp_ms).collect();
        assert_eq!(times, [0, 0, 10, 10, 42, 84, 84]);

        let VideoTagBody::Enhanced(EnhancedPacket::Hevc(HevcPacket::SequenceStart(record))) =
            video_body(&out[1])
        else {
            panic!("not an HEVC sequence start: {:?}", out[1]);
        };
        let arrays: Vec<&[u8]> = record
            .arrays
            .iter()
            .map(|array| &array.nalus[0][..])
            .collect();
        assert_eq!(arrays, [VPS, SPS, PPS]);
        assert!(tag(&out[2]).is_key_frame_nalu());
        assert_eq!(
            video_body(&out[2]),
            VideoTagBody::Enhanced(EnhancedPacket::Hevc(HevcPacket::Nalu {
                composition_time: Some(85),
                data: length_prefixed(&[VPS, SPS, PPS, sei, idr]),
            }))
        );

        let Some(SequenceHeader::Audio { configuration, .. }) = tag(&out[3]).sequence_header()
        else {
            panic!("not an audio sequence header: {:?}", out[3]);
        };
        assert_eq!(configuration, [0x13, 0x88]);
        assert_eq!(tag(&out[4]).data()[2..], [2; 550]);

        assert_eq!(
            video_body(&out[5]),
            VideoTagBody::Enhanced(EnhancedPacket::Hevc(HevcPacket::Nalu {
                composition_time: Some(128),
                data: length_prefixed(&[trail]),
            }))
        );
        let VideoTagBody::Avc(AvcPacket::SequenceHeader(record)) = video_body(&out[6]) else {
            panic!("not an AVC sequence header: {:?}", out[6]);
        };
        assert_eq!((&record.sps[0][..], &record.pps[0][..]), (AVC_SPS, AVC_PPS));
        assert_eq!(
            video_body(&out[7]),
            VideoTagBody::Avc(AvcPacket::Nalu {
                composition_time: 0,
                data: length_prefixed(&[AVC_SPS, AVC_PPS, avc_idr]),
            })
        );
    }

    #[test]
    fn parameter_sets_that_keep_the_format_go_in_band_without_a_new_header() {
        // Parameter sets of a live HEVC source at 480x854. Its encoder
        // rewrote the frame rate in the VPS and SPS every few seconds and
        // alternated between two variants of them. Then it went to 540x900.
        const VPS_A: &[u8] = b"\x40\x01\x0c\x01\xff\xff\x01\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x5a\xaa\x02\x40";
        const VPS_B: &[u8] = b"\x40\x01\x0c\x01\xff\xff\x01\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x5a\x91\x90\x09";
        const SPS_11_FPS: &[u8] = b"\x42\x01\x01\x01\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x5a\xa0\x0f\x08\x03\x59\xf5\x96\xaa\x49\x32\x99\xa8\x08\x08\x08\x20\x00\x00\x03\x00\x20\x00\x00\x03\x01\x61";
        const SPS_12_FPS: &[u8] = b"\x42\x01\x01\x01\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x5a\xa0\x0f\x08\x03\x59\xf5\x96\xaa\x49\x32\x99\xa8\x08\x08\x08\x20\x00\x00\x03\x00\x20\x00\x00\x03\x01\x81";
        const SPS_B_14_FPS: &[u8] = b"\x42\x01\x01\x01\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x5a\xa0\x0f\x08\x03\x59\xf5\x96\x46\x49\x24\xca\x66\xa0\x20\x20\x20\x80\x00\x00\x03\x00\x80\x00\x00\x07\x04";
        const SPS_540X900: &[u8] = b"\x42\x01\x01\x01\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x5a\xa0\x04\x42\x00\xe2\x77\x79\x6a\xa4\x93\x29\x9a\x80\x80\x80\x82\x00\x00\x03\x00\x02\x00\x00\x03\x00\x18\x10";
        const PPS_A: &[u8] = b"\x44\x01\xc0\x73\xc0\xec\x90";
        const PPS_B: &[u8] = b"\x44\x01\xc0\x54\xf0\x3b\x24";
        let idr: &[u8] = b"\x26\x01\xaf\x38\x74";
        let keyframes: [[&[u8]; 3]; 5] = [
            [VPS_A, SPS_11_FPS, PPS_A],
            [VPS_A, SPS_12_FPS, PPS_A],
            [VPS_B, SPS_B_14_FPS, PPS_B],
            [VPS_A, SPS_11_FPS, PPS_A],
            [VPS_A, SPS_540X900, PPS_A],
        ];

        let mut muxer = Muxer::default();
        let mut out = Vec::new();
        for (at, sets) in keyframes.iter().enumerate() {
            let dts = 2000 * at as u32;
            let frame = video(
                VideoCodec::Hevc,
                true,
                dts,
                dts,
                &annex_b(&[&sets[..], &[idr]].concat()),
            );
            muxer.push_video(frame, &mut out).unwrap();
        }

        let (mut headers, mut frames) = (Vec::new(), Vec::new());
        for data in &out[1..] {
            match video_body(data) {
                VideoTagBody::Enhanced(EnhancedPacket::Hevc(HevcPacket::SequenceStart(record))) => {
                    assert!(record.arrays.iter().all(|array| !array.array_completeness));
                    headers.push(
                        record
                            .arrays
                            .into_iter()
                            .map(|array| array.nalus[0].clone())
                            .collect::<Vec<_>>(),
                    );
                }
                VideoTagBody::Enhanced(EnhancedPacket::Hevc(HevcPacket::Nalu { data, .. })) => {
                    frames.push(data)
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(headers, [keyframes[0], keyframes[4]]);
        assert_eq!(
            frames,
            keyframes.map(|sets| length_prefixed(&[&sets[..], &[idr]].concat()))
        );
    }

    #[test]
    fn the_timeline_continues_across_reconnects_and_clock_resets() {
        enum Step {
            Key(u32),
            Inter(u32),
            Audio(u32),
            Reconnect,
        }
        use Step::{Audio, Inter, Key, Reconnect};

        let keyframe = annex_b(&[VPS, SPS, PPS, b"\x26\x01\xaf"]);
        let mut muxer = Muxer::default();
        // The source clock wraps around, then restarts an hour back.
        let t = |ms: u32| (u32::MAX - 20).wrapping_add(ms);
        let restart = |ms: u32| t(0).wrapping_sub(3_600_000).wrapping_add(ms);
        let steps: &[(Step, &[u32])] = &[
            (Key(t(0)), &[0]),
            (Inter(t(40)), &[40]),
            (Audio(t(10)), &[10]),
            // A reconnect sends what was written again, then new frames.
            // Its video may be of another substream, so it continues at a
            // keyframe.
            (Reconnect, &[]),
            (Key(t(0)), &[]),
            (Inter(t(40)), &[]),
            (Audio(t(10)), &[]),
            (Inter(t(60)), &[]),
            (Audio(t(56)), &[56]),
            (Key(t(80)), &[80]),
            // The source clock restarts: frames wait for a keyframe, which
            // continues after the last tag.
            (Inter(restart(100)), &[]),
            (Audio(restart(110)), &[]),
            (Key(restart(100)), &[81, 91]),
            (Inter(restart(140)), &[121]),
        ];
        for (at, (step, expected)) in steps.iter().enumerate() {
            let mut out = Vec::new();
            match *step {
                Key(dts) => {
                    muxer.push_video(video(VideoCodec::Hevc, true, dts, dts, &keyframe), &mut out)
                }
                Inter(dts) => muxer.push_video(
                    video(VideoCodec::Hevc, false, dts, dts, b"\0\0\x01\x02\x01"),
                    &mut out,
                ),
                Audio(pts) => muxer.push_audio(audio(pts, 0), &mut out),
                Reconnect => {
                    muxer.wait_for_keyframe();
                    Ok(())
                }
            }
            .unwrap();
            let times: Vec<u32> = out
                .iter()
                .filter_map(|data| match data {
                    FlvData::Tag(tag) if !tag.classification().sequence_header => {
                        Some(tag.timestamp_ms)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(times, *expected, "step {at}");
        }
    }

    #[test]
    fn leading_audio_is_paced_until_video_catches_up_and_stays_aligned_across_codec_switch() {
        let hevc_key = annex_b(&[VPS, SPS, PPS, b"\x26\x01\xaf"]);
        let avc_key = annex_b(&[AVC_SPS, AVC_PPS, b"\x65\xb8\x04\x13"]);
        let mut muxer = Muxer::default();
        let mut out = Vec::new();

        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 1000, 1000, &hevc_key),
                &mut out,
            )
            .unwrap();
        // Audio bursts far ahead of video (including past the codec switch at 2000).
        for pts in [1050, 1500, 1980, 2000, 2050, 35_000] {
            muxer.push_audio(audio(pts, 1), &mut out).unwrap();
        }
        // Only 1050 (within AUDIO_PACE_LEAD_MS) emitted so far; the rest are paced.
        let media_ts = |items: &[FlvData]| -> Vec<(FlvTagType, u32)> {
            items
                .iter()
                .filter_map(|data| match data {
                    FlvData::Tag(t) if !t.classification().sequence_header => {
                        Some((t.tag_type(), t.timestamp_ms))
                    }
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            media_ts(&out),
            [(FlvTagType::Video, 0), (FlvTagType::Audio, 50)]
        );
        assert!(muxer.has_audio());

        // Codec switch at dts=2000: audio < 2000 (1500, 1980) drains BEFORE the
        // AVC sequence header; audio >= 2000 (2000, 2050) drains AFTER the AVC
        // keyframe; 35_000 stays paced.
        let mut switch_out = Vec::new();
        muxer
            .push_video(
                video(VideoCodec::H264, true, 2000, 2000, &avc_key),
                &mut switch_out,
            )
            .unwrap();
        let seq_pos = switch_out
            .iter()
            .position(|data| matches!(data, FlvData::Tag(t) if t.is_video_sequence_header()))
            .expect("expected AVC sequence header");
        assert_eq!(
            media_ts(&switch_out[..seq_pos]),
            [(FlvTagType::Audio, 500), (FlvTagType::Audio, 980)]
        );
        assert_eq!(
            media_ts(&switch_out[seq_pos..]),
            [
                (FlvTagType::Video, 1000),
                (FlvTagType::Audio, 1000),
                (FlvTagType::Audio, 1050),
            ]
        );

        // A lagging switched keyframe on a new codec without parameter sets
        // must be rejected without disturbing the timeline or paced audio.
        let mut bad_switch = video(
            VideoCodec::Hevc,
            true,
            1500,
            1500,
            b"\0\0\0\x01\x26\x01\xaf",
        );
        bad_switch.switched = true;
        let mut bad_out = Vec::new();
        muxer.push_video(bad_switch, &mut bad_out).unwrap();
        assert!(bad_out.is_empty());

        // A committed substream switch whose keyframe DTS lags slightly (within
        // CLOCK_RESET_MS) re-anchors while preserving paced audio (`35_000`).
        let mut lag_frame = video(VideoCodec::Hevc, true, 1500, 1500, &hevc_key);
        lag_frame.switched = true;
        let mut lag_out = Vec::new();
        muxer.push_video(lag_frame, &mut lag_out).unwrap();
        assert_eq!(media_ts(&lag_out), [(FlvTagType::Video, 1051)]);

        // When video catches up to 35_000, the preserved paced audio drains in sync.
        let mut catchup_out = Vec::new();
        muxer
            .push_video(
                video(VideoCodec::Hevc, false, 35_000, 35_000, b"\0\0\x01\x02\x01"),
                &mut catchup_out,
            )
            .unwrap();
        assert_eq!(
            media_ts(&catchup_out),
            [(FlvTagType::Video, 34_551), (FlvTagType::Audio, 34_551)]
        );

        // Clean broadcast end flushes any remaining paced closing audio tail.
        muxer
            .push_audio(audio(35_500, 1), &mut catchup_out)
            .unwrap();
        let mut tail_out = Vec::new();
        muxer.finish(&mut tail_out);
        assert_eq!(media_ts(&tail_out), [(FlvTagType::Audio, 35_051)]);
    }

    #[test]
    fn cross_track_clock_reset_survives_both_arrival_orders() {
        let hevc_key = annex_b(&[VPS, SPS, PPS, b"\x26\x01\xaf"]);
        let hevc_p = b"\0\0\x01\x02\x01";
        let media_ts = |items: &[FlvData]| -> Vec<(FlvTagType, u32)> {
            items
                .iter()
                .filter_map(|data| match data {
                    FlvData::Tag(t) if !t.classification().sequence_header => {
                        Some((t.tag_type(), t.timestamp_ms))
                    }
                    _ => None,
                })
                .collect()
        };

        // 1. Video resets first; a late pre-reset audio frame is dropped, and
        //    the first post-reset audio frame joins the new timeline without
        //    wiping the opening GOP.
        let mut muxer = Muxer::default();
        let mut out = Vec::new();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 100_000, 100_000, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(100_000, 1), &mut out).unwrap();
        muxer.push_audio(audio(100_500, 1), &mut out).unwrap();
        out.clear();

        muxer
            .push_video(video(VideoCodec::Hevc, true, 0, 0, &hevc_key), &mut out)
            .unwrap();
        muxer.push_audio(audio(100_546, 1), &mut out).unwrap();
        muxer.push_audio(audio(10, 1), &mut out).unwrap();
        muxer
            .push_video(video(VideoCodec::Hevc, false, 40, 40, hevc_p), &mut out)
            .unwrap();
        assert_eq!(
            media_ts(&out),
            [
                (FlvTagType::Video, 1),
                (FlvTagType::Audio, 11),
                (FlvTagType::Video, 41),
            ]
        );

        // 2. Audio resets first while pre-reset video (including a pre-reset
        //    keyframe) keeps arriving; post-reset audio stays buffered until
        //    video resets and then drains in sync.
        let mut muxer = Muxer::default();
        let mut out = Vec::new();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 98_000, 98_000, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(100_000, 1), &mut out).unwrap();
        out.clear();

        muxer.push_audio(audio(0, 1), &mut out).unwrap();
        muxer.push_audio(audio(46, 1), &mut out).unwrap();
        muxer
            .push_video(
                video(VideoCodec::Hevc, false, 98_040, 98_040, hevc_p),
                &mut out,
            )
            .unwrap();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 99_000, 99_000, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer
            .push_video(video(VideoCodec::Hevc, true, 0, 0, &hevc_key), &mut out)
            .unwrap();
        assert_eq!(
            media_ts(&out),
            [
                (FlvTagType::Video, 40),
                (FlvTagType::Video, 1_000),
                (FlvTagType::Video, 1_001),
                (FlvTagType::Audio, 1_001),
                (FlvTagType::Audio, 1_047),
            ]
        );

        // 3. Asymmetric audio-first reset where buffered post-reset audio spans
        //    several seconds (0..=3_500) before the first post-reset keyframe
        //    arrives at 3_500 (Order::Repeat inside the buffered interval).
        let mut muxer = Muxer::default();
        let mut out = Vec::new();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 5_000, 5_000, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(16_000, 1), &mut out).unwrap();
        for pts in [0, 1_500, 3_500] {
            muxer.push_audio(audio(pts, 1), &mut out).unwrap();
        }
        out.clear();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 3_500, 3_500, &hevc_key),
                &mut out,
            )
            .unwrap();
        assert_eq!(
            media_ts(&out),
            [(FlvTagType::Video, 1), (FlvTagType::Audio, 1)]
        );

        // 4. Audio-first reset where the first post-reset keyframe arrives PAST
        //    old `last_video` (`Order::Next`, both after a reconnect and after
        //    a video stall with accumulated post-reset audio).
        let mut muxer = Muxer::default();
        let mut out = Vec::new();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 7_000, 7_000, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(18_000, 1), &mut out).unwrap();
        muxer.wait_for_keyframe();
        muxer.push_audio(audio(7_500, 1), &mut out).unwrap();
        out.clear();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 7_500, 7_500, &hevc_key),
                &mut out,
            )
            .unwrap();
        assert_eq!(
            media_ts(&out),
            [(FlvTagType::Video, 1), (FlvTagType::Audio, 1)]
        );

        // Without a reconnect: video stalls at 7_500 while audio advances from
        // 18_000 -> reset 0..=8_450, then a post-reset Inter(8_460) arrives
        // before Key(8_500). The inter-frame triggers reset and is dropped
        // cleanly without poisoning `last_video`, then Key(8_500) starts the
        // new timeline and drains subsequent audio.
        muxer.push_audio(audio(18_000, 1), &mut out).unwrap();
        for pts in [0, 4_000, 8_450] {
            muxer.push_audio(audio(pts, 1), &mut out).unwrap();
        }
        out.clear();
        muxer
            .push_video(
                video(VideoCodec::Hevc, false, 8_460, 8_460, hevc_p),
                &mut out,
            )
            .unwrap();
        assert!(media_ts(&out).is_empty());
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 8_500, 8_500, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(8_510, 1), &mut out).unwrap();
        assert_eq!(
            media_ts(&out),
            [(FlvTagType::Video, 2), (FlvTagType::Audio, 12)]
        );

        // 5. During a 10–20 s backward reset, an in-flight pre-reset keyframe
        //    (`10_440` after `10_400`, with `pre_reset_audio = 10_300` and
        //    post-reset audio `0..=500`) must stay on the old timeline instead
        //    of falsely consuming `AwaitingVideo` and dropping post-reset audio.
        let mut muxer = Muxer::default();
        let mut out = Vec::new();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 10_400, 10_400, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(10_300, 1), &mut out).unwrap();
        muxer.push_audio(audio(0, 1), &mut out).unwrap();
        muxer.push_audio(audio(500, 1), &mut out).unwrap();
        out.clear();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 10_440, 10_440, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer
            .push_video(video(VideoCodec::Hevc, true, 500, 500, &hevc_key), &mut out)
            .unwrap();
        assert_eq!(
            media_ts(&out),
            [
                (FlvTagType::Video, 40),
                (FlvTagType::Video, 41),
                (FlvTagType::Audio, 41),
            ]
        );

        // Ending while AwaitingVideo must not flush unaligned post-reset audio.
        muxer.push_audio(audio(20_000, 1), &mut out).unwrap();
        muxer.push_audio(audio(100, 1), &mut out).unwrap();
        let mut tail = Vec::new();
        muxer.finish(&mut tail);
        assert!(tail.is_empty());
    }

    #[test]
    fn corrupt_video_dts_and_forward_epoch_jumps_preserve_timeline_cts_and_audio() {
        let hevc_key = annex_b(&[VPS, SPS, PPS, b"\x26\x01\xaf"]);
        let hevc_p = b"\0\0\x01\x02\x01";
        let media_ts = |items: &[FlvData]| -> Vec<(FlvTagType, u32)> {
            items
                .iter()
                .filter_map(|data| match data {
                    FlvData::Tag(t) if !t.classification().sequence_header => {
                        Some((t.tag_type(), t.timestamp_ms))
                    }
                    _ => None,
                })
                .collect()
        };

        // 1. Corrupt DTS (+15.8 days) with live PTS on a keyframe: DTS repairs
        //    to PTS with CTS=0 (never -8_388_608), the timeline does not jump,
        //    and paced ahead-of-video audio stays intact and drains in sync.
        let mut muxer = Muxer::default();
        let mut out = Vec::new();
        let base = 83_939_369u32;
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, base, base, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(base + 600, 1), &mut out).unwrap();
        out.clear();

        muxer
            .push_video(
                video(
                    VideoCodec::Hevc,
                    true,
                    base + 41,
                    base + 1_364_150_302,
                    &hevc_key,
                ),
                &mut out,
            )
            .unwrap();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, base + 179, base + 105, &hevc_key),
                &mut out,
            )
            .unwrap();
        // Small negative CTS clamps to 0 without rewinding DTS.
        muxer
            .push_video(
                video(VideoCodec::Hevc, false, base + 110, base + 150, hevc_p),
                &mut out,
            )
            .unwrap();
        muxer
            .push_video(
                video(VideoCodec::Hevc, false, base + 600, base + 600, hevc_p),
                &mut out,
            )
            .unwrap();

        assert_eq!(
            media_ts(&out),
            [
                (FlvTagType::Video, 41),
                (FlvTagType::Video, 105),
                (FlvTagType::Video, 150),
                (FlvTagType::Video, 600),
                (FlvTagType::Audio, 600),
            ]
        );
        let cts: Vec<Option<i32>> = out
            .iter()
            .filter_map(|data| match data {
                FlvData::Tag(t) if t.is_video_tag() && !t.classification().sequence_header => {
                    Some(t.video_composition_time_ms())
                }
                _ => None,
            })
            .collect();
        assert_eq!(cts, [Some(0), Some(74), Some(0), Some(0)]);

        // 2. Huge forward epoch jump with both PTS and DTS off-clock resets the
        //    timeline cleanly (offset = last_tag_time + 1, CTS = 0); when video
        //    returns to the clock audio never left, audio resumes immediately
        //    even when `last_audio` was several seconds ahead.
        muxer.push_audio(audio(base + 4_200, 1), &mut out).unwrap();
        out.clear();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 0, base + 2_088_533_106, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, base + 700, base + 700, &hevc_key),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(base + 4_246, 1), &mut out).unwrap();
        muxer
            .push_video(
                video(VideoCodec::Hevc, false, base + 4_246, base + 4_246, hevc_p),
                &mut out,
            )
            .unwrap();

        assert_eq!(
            media_ts(&out),
            [
                (FlvTagType::Video, 601),
                (FlvTagType::Video, 602),
                (FlvTagType::Video, 4_148),
                (FlvTagType::Audio, 4_148),
            ]
        );
        assert_eq!(tag(&out[0]).video_composition_time_ms(), Some(0));

        // 3. Corrupt keyframe parameter sets (even with an Order::Reset DTS)
        //    are dropped before mutating timeline, paced audio, or reset_sync,
        //    while requiring a valid keyframe before emitting further P-frames.
        let corrupt_sps = annex_b(&[VPS, b"\x42\x01\xff", PPS, b"\x26\x01\xaf"]);
        out.clear();
        muxer
            .push_video(
                video(VideoCodec::Hevc, true, 0, base + 9_000_000, &corrupt_sps),
                &mut out,
            )
            .unwrap();
        muxer
            .push_video(
                video(VideoCodec::Hevc, false, base + 4_286, base + 4_286, hevc_p),
                &mut out,
            )
            .unwrap();
        assert!(out.is_empty());
        muxer
            .push_video(
                video(
                    VideoCodec::Hevc,
                    true,
                    base + 4_326,
                    base + 4_326,
                    &hevc_key,
                ),
                &mut out,
            )
            .unwrap();
        assert_eq!(media_ts(&out), [(FlvTagType::Video, 4_228)]);
        out.clear();

        // 4. A stray corrupt audio PTS followed by a 12 s mute (> CLOCK_RESET_MS,
        //    <= FORWARD_CLOCK_RESET_MS) still exits AwaitingVideo -> Synced so
        //    the next video Inter frame stays on the active timeline.
        muxer
            .push_audio(audio(base + 1_000_000, 1), &mut out)
            .unwrap();
        muxer
            .push_video(
                video(
                    VideoCodec::Hevc,
                    false,
                    base + 16_240,
                    base + 16_240,
                    hevc_p,
                ),
                &mut out,
            )
            .unwrap();
        muxer.push_audio(audio(base + 16_246, 1), &mut out).unwrap();
        muxer
            .push_video(
                video(
                    VideoCodec::Hevc,
                    false,
                    base + 16_286,
                    base + 16_286,
                    hevc_p,
                ),
                &mut out,
            )
            .unwrap();
        assert_eq!(
            media_ts(&out),
            [
                (FlvTagType::Video, 16_142),
                (FlvTagType::Audio, 16_148),
                (FlvTagType::Video, 16_188),
            ]
        );

        // 5. An off-clock Inter frame (leaving `last_video == None`) followed
        //    by a normal keyframe back on the original clock exits AwaitingAudio
        //    even when audio is > 10 s ahead; and an Order::Repeat keyframe
        //    without `switched` sets `keyframe_needed` so orphan P-frames are
        //    never emitted.
        let mut inter_glitch = Muxer::default();
        let mut glitch_out = Vec::new();
        inter_glitch
            .push_video(
                video(VideoCodec::Hevc, true, base, base, &hevc_key),
                &mut glitch_out,
            )
            .unwrap();
        inter_glitch
            .push_audio(audio(base + 35_000, 1), &mut glitch_out)
            .unwrap();
        glitch_out.clear();
        inter_glitch
            .push_video(
                video(VideoCodec::Hevc, false, 0, base + 2_088_533_106, hevc_p),
                &mut glitch_out,
            )
            .unwrap();
        inter_glitch
            .push_video(
                video(VideoCodec::Hevc, true, base + 700, base + 700, &hevc_key),
                &mut glitch_out,
            )
            .unwrap();
        inter_glitch
            .push_audio(audio(base + 35_046, 1), &mut glitch_out)
            .unwrap();
        inter_glitch
            .push_video(
                video(
                    VideoCodec::Hevc,
                    false,
                    base + 35_046,
                    base + 35_046,
                    hevc_p,
                ),
                &mut glitch_out,
            )
            .unwrap();
        assert_eq!(
            media_ts(&glitch_out),
            [
                (FlvTagType::Video, 1),
                (FlvTagType::Video, 34_347),
                (FlvTagType::Audio, 34_347),
            ]
        );
        // Unswitched Order::Repeat keyframe is dropped and blocks orphan Inter
        // frames until the next valid keyframe arrives.
        glitch_out.clear();
        inter_glitch
            .push_video(
                video(
                    VideoCodec::Hevc,
                    true,
                    base + 35_000,
                    base + 35_000,
                    &hevc_key,
                ),
                &mut glitch_out,
            )
            .unwrap();
        inter_glitch
            .push_video(
                video(
                    VideoCodec::Hevc,
                    false,
                    base + 35_086,
                    base + 35_086,
                    hevc_p,
                ),
                &mut glitch_out,
            )
            .unwrap();
        assert!(media_ts(&glitch_out).is_empty());

        // 6. Audio resuming after a long silence (> FORWARD_CLOCK_RESET_MS) on
        //    the active video clock stays Synced instead of resetting video.
        let mut mute_muxer = Muxer::default();
        let mut mute_out = Vec::new();
        mute_muxer
            .push_video(
                video(VideoCodec::Hevc, true, 1_000, 1_000, &hevc_key),
                &mut mute_out,
            )
            .unwrap();
        mute_muxer
            .push_audio(audio(1_000, 1), &mut mute_out)
            .unwrap();
        for t in [60_000u32, 120_000, 180_000] {
            mute_muxer
                .push_video(video(VideoCodec::Hevc, false, t, t, hevc_p), &mut mute_out)
                .unwrap();
        }
        mute_out.clear();
        mute_muxer
            .push_audio(audio(180_020, 1), &mut mute_out)
            .unwrap();
        mute_muxer
            .push_video(
                video(VideoCodec::Hevc, false, 180_040, 180_040, hevc_p),
                &mut mute_out,
            )
            .unwrap();
        assert_eq!(
            media_ts(&mute_out),
            [(FlvTagType::Audio, 179_020), (FlvTagType::Video, 179_040)]
        );
    }
}
