//! O(1) FLV boundary timing probe for seamless FFmpeg `concat` manifests.
//!
//! Reads only the opening tags (BOF) via a buffered sequential pass and walks
//! backwards from EOF using a trailing window (with single-read fallback via
//! `PreviousTagSize`), so even multi-hundred-megabyte segments probe in a
//! handful of syscalls. Kept self-contained so `srec-processors` preserves
//! Layer 1 isolation without depending on the `flv` crate.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const FLV_MIN_HEADER_SIZE: u64 = 9;
const TAG_HEADER_SIZE: usize = 11;
const PREV_TAG_SIZE_FIELD_SIZE: usize = 4;
const MAX_BOF_TAGS: usize = 2048;
const MAX_EOF_TAGS: usize = 2048;
const INITIAL_VIDEO_PTS_WINDOW: usize = 16;
const EOF_STEP_SAMPLES: usize = 9;
const MAX_PROBE_PAYLOAD_BYTES: usize = 32;
const BOF_BUF_CAPACITY: usize = 64 * 1024;
const EOF_TAIL_WINDOW_BYTES: u64 = 256 * 1024;
const MAX_VIDEO_FRAME_STEP_MS: i32 = 250;
const MAX_AUDIO_FRAME_STEP_MS: i32 = 200;
/// Maximum plausible video composition time offset `|pts - dts|` (ms).
/// Files with larger CTS outliers (such as SI24-clamped `-8_388_608 ms`) wrap
/// FFmpeg's unsigned FLV timestamps, so the probe declines and lets FFmpeg fall
/// back to its default concat timing instead of emitting a corrupt duration.
const MAX_PLAUSIBLE_CTS_MS: u32 = 10_000;

const TAG_TYPE_AUDIO: u8 = 8;
const TAG_TYPE_VIDEO: u8 = 9;
const TAG_TYPE_SCRIPT: u8 = 18;

/// Standard MPEG-4 AudioSpecificConfig sampling frequency table (ISO 14496-3).
const AAC_SAMPLE_RATES: [f32; 13] = [
    96_000.0, 88_200.0, 64_000.0, 48_000.0, 44_100.0, 32_000.0, 24_000.0, 22_050.0, 16_000.0,
    12_000.0, 11_025.0, 8_000.0, 7_350.0,
];

/// Boundary timing extracted from the head and tail of a single FLV segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FlvBoundaryTiming {
    /// Earliest media DTS (ms) in the segment (`min(first_video_dts, first_audio_dts)`).
    pub first_dts_ms: f64,
    /// Earliest presentation time (ms), matching FFmpeg's `format.start_time`.
    pub start_time_ms: f64,
    /// Lower bound on `first_audio_dts - first_dts` (ms) when the segment has
    /// (or may still have past `MAX_BOF_TAGS`) audio; `None` when the whole
    /// file was scanned and contains no audio track.
    pub audio_offset_lower_bound_ms: Option<f64>,
    /// Expected video DTS end (ms) (`last_video_dts + video_frame_step`).
    pub video_end_dts_ms: Option<f64>,
    /// Last audio media timestamp (ms), if the segment has audio.
    pub last_audio_dts_ms: Option<f64>,
    /// Expected audio end (ms) (`last_audio_dts + audio_frame_step`).
    pub audio_end_dts_ms: Option<f64>,
}

/// Computes the explicit FFmpeg `concat` `duration` (in seconds) for `current`
/// when followed by `next`, without needing `inpoint` (so negative-PTS leading
/// packets such as Open-GOP RASL frames are never dropped).
///
/// FFmpeg's `concat` demuxer advances the next segment by
/// `delta = prev.start_time + duration - next.start_time`. Solving for the
/// duration that aligns `next.first_dts` onto `current`'s true boundary yields:
/// `duration = (boundary_dts - current.start_time) + (next.start_time - next.first_dts)`.
pub(super) fn concat_duration_secs(
    current: &FlvBoundaryTiming,
    next: &FlvBoundaryTiming,
) -> Option<f64> {
    let boundary_dts_ms = match (
        current.video_end_dts_ms,
        current.last_audio_dts_ms,
        current.audio_end_dts_ms,
    ) {
        (Some(v_end), Some(last_audio), Some(a_end)) => match next.audio_offset_lower_bound_ms {
            // Advance past `current`'s audio tail whenever placing `next` at
            // `v_end` would collide with or tie `current`'s last audio DTS.
            Some(next_audio_offset) if v_end + next_audio_offset <= last_audio => a_end,
            _ => v_end,
        },
        (Some(v_end), _, _) => v_end,
        (None, _, Some(a_end)) => a_end,
        (None, _, None) => return None,
    };

    let duration_ms =
        (boundary_dts_ms - current.start_time_ms) + (next.start_time_ms - next.first_dts_ms);
    (duration_ms.is_finite() && duration_ms > 0.0).then_some(duration_ms / 1000.0)
}

/// Probes an FLV file's opening and closing media timestamps in O(1) I/O.
///
/// Returns `None` for non-FLV files, truncated/unreadable files, or files
/// whose closing inter-frame cadence cannot be determined reliably so callers
/// can fall back to FFmpeg defaults.
pub(super) fn probe_flv_boundary(path: &Path) -> Option<FlvBoundaryTiming> {
    let mut file = File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let mut header = [0u8; 9];
    file.read_exact(&mut header).ok()?;
    if &header[0..3] != b"FLV" || header[3] != 1 {
        return None;
    }
    let has_video_flag = header[4] & 0x01 != 0;
    let has_audio_flag = header[4] & 0x04 != 0;
    let data_offset = u32::from_be_bytes([header[5], header[6], header[7], header[8]]) as u64;
    if data_offset < FLV_MIN_HEADER_SIZE {
        return None;
    }
    let data_start = data_offset.checked_add(PREV_TAG_SIZE_FIELD_SIZE as u64)?;
    if data_start >= file_len {
        return None;
    }

    let bof = scan_bof(
        &mut file,
        data_start,
        file_len,
        has_video_flag,
        has_audio_flag,
    )?;
    let need_video = bof.first_video_dts.is_some() || (!bof.reached_end && has_video_flag);
    let need_audio = bof.first_audio_dts.is_some() || (!bof.reached_end && has_audio_flag);
    let speculative_audio = bof.first_audio_dts.is_none();
    let eof = scan_eof(
        &mut file,
        data_start,
        file_len,
        bof.aac_sample_rate,
        need_video,
        need_audio,
        speculative_audio,
    )?;

    // Reject incomplete EOF probes so an A/V segment whose tail walk missed
    // video or lacked a valid inter-frame cadence falls back cleanly instead
    // of misclassifying as single-track or emitting a zero-step collision.
    if bof.first_video_dts.is_some() && eof.video_end_dts_ms.is_none() {
        return None;
    }
    if bof.first_audio_dts.is_some() && eof.audio_end_dts_ms.is_none() {
        return None;
    }

    let first_dts = match (bof.first_video_dts, bof.first_audio_dts) {
        (Some(v), Some(a)) => i64::from(v.min(a)),
        (Some(v), None) => i64::from(v),
        (None, Some(a)) => i64::from(a),
        (None, None) => return None,
    };

    let v_start_pts = bof
        .min_initial_video_pts
        .or_else(|| bof.first_video_dts.map(i64::from));
    let a_start_pts = bof.first_audio_dts.map(i64::from);
    let start_time_ms = match (v_start_pts, a_start_pts) {
        (Some(v), Some(a)) => v.min(a) as f64,
        (Some(v), None) => v as f64,
        (None, Some(a)) => a as f64,
        (None, None) => return None,
    };

    let audio_offset_lower_bound_ms = if let Some(first_audio) = bof.first_audio_dts {
        Some((i64::from(first_audio) - first_dts).max(0) as f64)
    } else if !bof.reached_end && (has_audio_flag || eof.last_audio_dts_ms.is_some()) {
        bof.last_scanned_dts
            .map(|ts| (i64::from(ts) - first_dts).max(0) as f64)
    } else {
        None
    };

    Some(FlvBoundaryTiming {
        first_dts_ms: first_dts as f64,
        start_time_ms,
        audio_offset_lower_bound_ms,
        video_end_dts_ms: eof.video_end_dts_ms,
        last_audio_dts_ms: eof.last_audio_dts_ms,
        audio_end_dts_ms: eof.audio_end_dts_ms,
    })
}

struct ParsedHeader {
    tag_type: u8,
    is_filtered: bool,
    data_size: u32,
    timestamp_ms: i32,
}

fn parse_tag_header(raw: [u8; TAG_HEADER_SIZE]) -> Option<ParsedHeader> {
    if raw[0] & 0xC0 != 0 || raw[8..11] != [0, 0, 0] {
        return None;
    }
    let tag_type = raw[0] & 0x1F;
    if !matches!(tag_type, TAG_TYPE_AUDIO | TAG_TYPE_VIDEO | TAG_TYPE_SCRIPT) {
        return None;
    }
    let is_filtered = raw[0] & 0x20 != 0;
    let data_size = ((raw[1] as u32) << 16) | ((raw[2] as u32) << 8) | (raw[3] as u32);
    let timestamp_raw = ((raw[7] as u32) << 24)
        | ((raw[4] as u32) << 16)
        | ((raw[5] as u32) << 8)
        | (raw[6] as u32);
    Some(ParsedHeader {
        tag_type,
        is_filtered,
        data_size,
        timestamp_ms: timestamp_raw as i32,
    })
}

fn read_si24(bytes: &[u8]) -> Option<i32> {
    let [b0, b1, b2] = *bytes.get(..3)? else {
        return None;
    };
    let raw = ((b0 as i32) << 16) | ((b1 as i32) << 8) | (b2 as i32);
    Some((raw << 8) >> 8)
}

fn skip_mod_ex(payload: &[u8], initial_packet_type: u8) -> Option<(u8, usize)> {
    let mut packet_type = initial_packet_type;
    let mut pos = 1usize;
    while packet_type == 7 {
        let mut size = *payload.get(pos)? as usize + 1;
        pos += 1;
        if size == 256 {
            let len_bytes = payload.get(pos..pos + 2)?;
            size = u16::from_be_bytes([len_bytes[0], len_bytes[1]]) as usize + 1;
            pos += 2;
        }
        pos = pos.checked_add(size)?;
        let modifier = *payload.get(pos)?;
        packet_type = modifier & 0x0F;
        pos += 1;
    }
    Some((packet_type, pos))
}

enum VideoPayloadInfo {
    Control,
    Media { cts_ms: i32 },
}

fn inspect_video_payload(payload: &[u8], data_size: usize, is_filtered: bool) -> VideoPayloadInfo {
    if is_filtered || payload.is_empty() {
        return VideoPayloadInfo::Control;
    }
    let first = payload[0];
    let frame_type = (first >> 4) & 0x07;
    if !matches!(frame_type, 1..=4) {
        return VideoPayloadInfo::Control;
    }

    if first & 0x80 != 0 {
        let Some((packet_type, pos)) = skip_mod_ex(payload, first & 0x0F) else {
            return VideoPayloadInfo::Control;
        };
        // Only CodedFrames (1) and CodedFramesX (3) carry single-track decodable media.
        if !matches!(packet_type, 1 | 3) {
            return VideoPayloadInfo::Control;
        }
        let Some(four_cc) = payload.get(pos..pos + 4) else {
            return VideoPayloadInfo::Control;
        };
        let is_avc_hevc = matches!(four_cc, b"avc1" | b"hvc1");
        if !is_avc_hevc && !matches!(four_cc, b"vp08" | b"vp09" | b"av01") {
            return VideoPayloadInfo::Control;
        }
        if packet_type == 3 && !is_avc_hevc {
            return VideoPayloadInfo::Control;
        }
        let payload_offset = pos + 4;
        let cts_size = usize::from(packet_type == 1 && is_avc_hevc) * 3;
        if data_size <= payload_offset + cts_size {
            return VideoPayloadInfo::Control;
        }
        let cts_ms = if cts_size == 3 {
            match payload.get(payload_offset..).and_then(read_si24) {
                Some(cts) => cts,
                None => return VideoPayloadInfo::Control,
            }
        } else {
            0
        };
        VideoPayloadInfo::Media { cts_ms }
    } else {
        let codec_id = first & 0x0F;
        match codec_id {
            // Legacy AVC (7) and Legacy HEVC (12): packet_type (1) + SI24 CTS + NALU bytes.
            7 | 12 => {
                if payload.get(1) != Some(&1) || data_size <= 5 {
                    return VideoPayloadInfo::Control;
                }
                let Some(cts_ms) = payload.get(2..).and_then(read_si24) else {
                    return VideoPayloadInfo::Control;
                };
                VideoPayloadInfo::Media { cts_ms }
            }
            // Sorenson H.263 (2), ScreenVideo (3), On2 VP6 (4), VP6Alpha (5).
            2..=5 if data_size > 1 => VideoPayloadInfo::Media { cts_ms: 0 },
            _ => VideoPayloadInfo::Control,
        }
    }
}

enum AudioPayloadInfo {
    SequenceHeader { aac_sample_rate: Option<f32> },
    Control,
    Media,
}

fn parse_aac_sample_rate(asc: &[u8]) -> Option<f32> {
    let b0 = *asc.first()?;
    let b1 = *asc.get(1)?;
    let obj_type = b0 >> 3;
    let freq_index = if obj_type == 31 {
        // ISO/IEC 14496-3 GetAudioObjectType(): 5-bit escape (31) + 6-bit
        // extension consumes 11 bits (b0[7..0] + b1[7..5]), placing the 4-bit
        // samplingFrequencyIndex in b1[4..1].
        ((b1 >> 1) & 0x0F) as usize
    } else {
        (((b0 & 0x07) << 1) | (b1 >> 7)) as usize
    };
    AAC_SAMPLE_RATES.get(freq_index).copied()
}

fn inspect_audio_payload(payload: &[u8], data_size: usize, is_filtered: bool) -> AudioPayloadInfo {
    if is_filtered || payload.is_empty() {
        return AudioPayloadInfo::Control;
    }
    let sound_format = payload[0] >> 4;
    match sound_format {
        // Legacy AAC: byte 1 == 0 is AudioSpecificConfig, 1 is raw AAC frame.
        10 => match payload.get(1) {
            Some(0) => AudioPayloadInfo::SequenceHeader {
                aac_sample_rate: payload.get(2..).and_then(parse_aac_sample_rate),
            },
            Some(1) if data_size > 2 => AudioPayloadInfo::Media,
            _ => AudioPayloadInfo::Control,
        },
        // Enhanced RTMP audio.
        9 => {
            let Some((packet_type, pos)) = skip_mod_ex(payload, payload[0] & 0x0F) else {
                return AudioPayloadInfo::Control;
            };
            let Some(four_cc) = payload.get(pos..pos + 4) else {
                return AudioPayloadInfo::Control;
            };
            match packet_type {
                0 => {
                    let aac_sample_rate = (four_cc == b"mp4a")
                        .then(|| payload.get(pos + 4..).and_then(parse_aac_sample_rate))
                        .flatten();
                    AudioPayloadInfo::SequenceHeader { aac_sample_rate }
                }
                1 if matches!(
                    four_cc,
                    b"ac-3" | b"ec-3" | b"Opus" | b"mp3 " | b"fLaC" | b"mp4a"
                ) && data_size > pos + 4 =>
                {
                    AudioPayloadInfo::Media
                }
                _ => AudioPayloadInfo::Control,
            }
        }
        // Standard legacy formats (excluding reserved 12/13 and DeviceSpecific 15).
        0..=8 | 11 | 14 if data_size > 1 => AudioPayloadInfo::Media,
        _ => AudioPayloadInfo::Control,
    }
}

struct BofScan {
    first_video_dts: Option<i32>,
    min_initial_video_pts: Option<i64>,
    first_audio_dts: Option<i32>,
    aac_sample_rate: Option<f32>,
    last_scanned_dts: Option<i32>,
    reached_end: bool,
}

struct EofScan {
    video_end_dts_ms: Option<f64>,
    last_audio_dts_ms: Option<f64>,
    audio_end_dts_ms: Option<f64>,
}

fn scan_bof(
    file: &mut File,
    data_start: u64,
    file_len: u64,
    has_video_flag: bool,
    has_audio_flag: bool,
) -> Option<BofScan> {
    file.seek(SeekFrom::Start(data_start)).ok()?;
    let mut reader = BufReader::with_capacity(BOF_BUF_CAPACITY, file);
    let mut cursor = data_start;

    let mut first_video_dts = None;
    let mut min_initial_video_pts: Option<i64> = None;
    let mut video_frames_seen = 0usize;
    let mut first_audio_dts = None;
    let mut audio_frames_seen = 0usize;
    let mut aac_sample_rate = None;
    let mut last_scanned_dts: Option<i32> = None;
    let mut prefix = [0u8; MAX_PROBE_PAYLOAD_BYTES];
    let mut reached_end = false;

    for _ in 0..MAX_BOF_TAGS {
        if cursor.saturating_add(TAG_HEADER_SIZE as u64) > file_len {
            reached_end = true;
            break;
        }
        let mut raw_header = [0u8; TAG_HEADER_SIZE];
        reader.read_exact(&mut raw_header).ok()?;
        let parsed = parse_tag_header(raw_header)?;
        let tag_total = u64::from(parsed.data_size)
            .checked_add(TAG_HEADER_SIZE as u64)?
            .checked_add(PREV_TAG_SIZE_FIELD_SIZE as u64)?;
        let next_cursor = cursor.checked_add(tag_total)?;
        if next_cursor > file_len {
            reached_end = true;
            break;
        }

        let data_size = parsed.data_size as usize;
        let mut read_payload = 0usize;

        match parsed.tag_type {
            TAG_TYPE_VIDEO => {
                read_payload = data_size.min(MAX_PROBE_PAYLOAD_BYTES);
                reader.read_exact(&mut prefix[..read_payload]).ok()?;
                if let VideoPayloadInfo::Media { cts_ms } =
                    inspect_video_payload(&prefix[..read_payload], data_size, parsed.is_filtered)
                {
                    if first_video_dts.is_none() {
                        first_video_dts = Some(parsed.timestamp_ms);
                    }
                    if video_frames_seen < INITIAL_VIDEO_PTS_WINDOW {
                        if cts_ms.unsigned_abs() > MAX_PLAUSIBLE_CTS_MS {
                            return None;
                        }
                        let pts = i64::from(parsed.timestamp_ms) + i64::from(cts_ms);
                        min_initial_video_pts =
                            Some(min_initial_video_pts.map_or(pts, |min| min.min(pts)));
                        video_frames_seen += 1;
                    }
                    last_scanned_dts = Some(parsed.timestamp_ms);
                }
            }
            TAG_TYPE_AUDIO
                if first_audio_dts.is_none()
                    || aac_sample_rate.is_none()
                    || (!has_video_flag && audio_frames_seen < INITIAL_VIDEO_PTS_WINDOW) =>
            {
                read_payload = data_size.min(MAX_PROBE_PAYLOAD_BYTES);
                reader.read_exact(&mut prefix[..read_payload]).ok()?;
                match inspect_audio_payload(&prefix[..read_payload], data_size, parsed.is_filtered)
                {
                    AudioPayloadInfo::SequenceHeader {
                        aac_sample_rate: rate,
                    } => {
                        if aac_sample_rate.is_none() {
                            aac_sample_rate = rate;
                        }
                    }
                    AudioPayloadInfo::Media => {
                        if first_audio_dts.is_none() {
                            first_audio_dts = Some(parsed.timestamp_ms);
                        }
                        audio_frames_seen += 1;
                        last_scanned_dts = Some(parsed.timestamp_ms);
                    }
                    AudioPayloadInfo::Control => {}
                }
            }
            _ => {}
        }

        cursor = next_cursor;
        if cursor == file_len {
            reached_end = true;
            break;
        }

        let video_satisfied = video_frames_seen >= INITIAL_VIDEO_PTS_WINDOW
            || (!has_video_flag
                && first_video_dts.is_none()
                && audio_frames_seen >= INITIAL_VIDEO_PTS_WINDOW);
        let audio_satisfied = first_audio_dts.is_some()
            || (!has_audio_flag && video_frames_seen >= INITIAL_VIDEO_PTS_WINDOW);
        if video_satisfied && audio_satisfied {
            break;
        }

        let skip_bytes = (tag_total - TAG_HEADER_SIZE as u64 - read_payload as u64) as i64;
        reader.seek_relative(skip_bytes).ok()?;
    }

    Some(BofScan {
        first_video_dts,
        min_initial_video_pts,
        first_audio_dts,
        aac_sample_rate,
        last_scanned_dts,
        reached_end,
    })
}

fn average_valid_steps_rev(timestamps_rev: &[i32], max_step_ms: i32) -> Option<f64> {
    let mut sum: i64 = 0;
    let mut count: u32 = 0;
    for pair in timestamps_rev.windows(2) {
        let delta = pair[0].wrapping_sub(pair[1]);
        if delta > 0 && delta <= max_step_ms {
            sum += i64::from(delta);
            count += 1;
        }
    }
    (count > 0).then(|| sum as f64 / f64::from(count))
}

fn scan_eof(
    file: &mut File,
    data_start: u64,
    file_len: u64,
    aac_sample_rate: Option<f32>,
    need_video: bool,
    need_audio: bool,
    speculative_audio: bool,
) -> Option<EofScan> {
    let window_len = (file_len - data_start).min(EOF_TAIL_WINDOW_BYTES);
    let window_start = file_len - window_len;
    let mut tail_window = vec![0u8; window_len as usize];
    file.seek(SeekFrom::Start(window_start)).ok()?;
    file.read_exact(&mut tail_window).ok()?;

    let mut cursor = file_len;
    // Cached `PreviousTagSize` immediately preceding `cursor` when walking
    // outside `tail_window` so each fallback tag takes 1 seek + 1 read.
    let mut cached_prev_size: Option<u64> = None;
    let mut fallback_buf =
        [0u8; PREV_TAG_SIZE_FIELD_SIZE + TAG_HEADER_SIZE + MAX_PROBE_PAYLOAD_BYTES];

    let mut video_dts_rev: Vec<i32> = Vec::with_capacity(EOF_STEP_SAMPLES);
    let mut audio_dts_rev: Vec<i32> = Vec::with_capacity(EOF_STEP_SAMPLES);

    for _ in 0..MAX_EOF_TAGS {
        let Some(prev_field_pos) = cursor.checked_sub(PREV_TAG_SIZE_FIELD_SIZE as u64) else {
            break;
        };
        if prev_field_pos < data_start {
            break;
        }

        let prev_tag_size = if let Some(cached) = cached_prev_size.take() {
            cached
        } else if prev_field_pos >= window_start {
            let off = (prev_field_pos - window_start) as usize;
            let bytes = <[u8; 4]>::try_from(&tail_window[off..off + 4]).ok()?;
            u64::from(u32::from_be_bytes(bytes))
        } else {
            file.seek(SeekFrom::Start(prev_field_pos)).ok()?;
            let mut prev_bytes = [0u8; PREV_TAG_SIZE_FIELD_SIZE];
            file.read_exact(&mut prev_bytes).ok()?;
            u64::from(u32::from_be_bytes(prev_bytes))
        };

        if prev_tag_size < TAG_HEADER_SIZE as u64 {
            break;
        }
        let Some(tag_pos) = prev_field_pos.checked_sub(prev_tag_size) else {
            break;
        };
        if tag_pos < data_start {
            break;
        }

        let (raw_header, prefix_slice): ([u8; TAG_HEADER_SIZE], &[u8]) = if tag_pos >= window_start
        {
            let off = (tag_pos - window_start) as usize;
            let hdr =
                <[u8; TAG_HEADER_SIZE]>::try_from(tail_window.get(off..off + TAG_HEADER_SIZE)?)
                    .ok()?;
            let avail_payload =
                (prev_tag_size as usize - TAG_HEADER_SIZE).min(MAX_PROBE_PAYLOAD_BYTES);
            let payload =
                tail_window.get(off + TAG_HEADER_SIZE..off + TAG_HEADER_SIZE + avail_payload)?;
            (hdr, payload)
        } else {
            // Read `[PrevTagSize(prev)? | TagHeader | PayloadPrefix]` in a single seek+read.
            let read_prev = tag_pos >= data_start + PREV_TAG_SIZE_FIELD_SIZE as u64;
            let lead = if read_prev {
                PREV_TAG_SIZE_FIELD_SIZE
            } else {
                0
            };
            let payload_len =
                (prev_tag_size as usize - TAG_HEADER_SIZE).min(MAX_PROBE_PAYLOAD_BYTES);
            let total_read = lead + TAG_HEADER_SIZE + payload_len;
            file.seek(SeekFrom::Start(tag_pos - lead as u64)).ok()?;
            file.read_exact(&mut fallback_buf[..total_read]).ok()?;
            if read_prev {
                let prev_bytes = <[u8; 4]>::try_from(&fallback_buf[..4]).ok()?;
                cached_prev_size = Some(u64::from(u32::from_be_bytes(prev_bytes)));
            }
            let hdr =
                <[u8; TAG_HEADER_SIZE]>::try_from(&fallback_buf[lead..lead + TAG_HEADER_SIZE])
                    .ok()?;
            (hdr, &fallback_buf[lead + TAG_HEADER_SIZE..total_read])
        };

        let Some(parsed) = parse_tag_header(raw_header) else {
            break;
        };
        if u64::from(parsed.data_size) + TAG_HEADER_SIZE as u64 != prev_tag_size {
            break;
        }

        let data_size = parsed.data_size as usize;
        match parsed.tag_type {
            TAG_TYPE_VIDEO if video_dts_rev.len() < EOF_STEP_SAMPLES => {
                if matches!(
                    inspect_video_payload(prefix_slice, data_size, parsed.is_filtered),
                    VideoPayloadInfo::Media { .. }
                ) {
                    video_dts_rev.push(parsed.timestamp_ms);
                }
            }
            TAG_TYPE_AUDIO if audio_dts_rev.len() < EOF_STEP_SAMPLES => {
                if matches!(
                    inspect_audio_payload(prefix_slice, data_size, parsed.is_filtered),
                    AudioPayloadInfo::Media
                ) {
                    audio_dts_rev.push(parsed.timestamp_ms);
                }
            }
            _ => {}
        }

        cursor = tag_pos;
        let video_done = !need_video || video_dts_rev.len() >= EOF_STEP_SAMPLES;
        // If BOF saw no audio (e.g. a muted stream with a default `0x05`
        // header) and the entire trailing window contained zero audio tags
        // while video already collected its samples, stop instead of seeking
        // backwards through `MAX_EOF_TAGS` video tags.
        let audio_done = !need_audio
            || audio_dts_rev.len() >= EOF_STEP_SAMPLES
            || (speculative_audio
                && audio_dts_rev.is_empty()
                && video_done
                && cursor <= window_start);
        if video_done && audio_done {
            break;
        }
    }

    let video_end_dts_ms = video_dts_rev.first().and_then(|&last| {
        let step = average_valid_steps_rev(&video_dts_rev, MAX_VIDEO_FRAME_STEP_MS)?;
        Some(f64::from(last) + step)
    });
    let last_audio_dts_ms = audio_dts_rev.first().map(|&last| f64::from(last));
    let audio_step = match (
        average_valid_steps_rev(&audio_dts_rev, MAX_AUDIO_FRAME_STEP_MS),
        aac_sample_rate,
    ) {
        (Some(obs), Some(rate)) if rate > 0.0 => {
            let aac_1024 = 1_024_000.0 / f64::from(rate);
            if (obs - aac_1024).abs() <= aac_1024 * 0.25 {
                Some(aac_1024)
            } else {
                Some(obs)
            }
        }
        (Some(obs), _) => Some(obs),
        (None, Some(rate)) if rate > 0.0 && audio_dts_rev.len() == 1 => {
            Some(1_024_000.0 / f64::from(rate))
        }
        (None, _) => None,
    };
    let audio_end_dts_ms = audio_dts_rev
        .first()
        .zip(audio_step)
        .map(|(&last, step)| f64::from(last) + step);

    if (!video_dts_rev.is_empty() && video_end_dts_ms.is_none())
        || (!audio_dts_rev.is_empty() && audio_end_dts_ms.is_none())
        || (video_end_dts_ms.is_none() && audio_end_dts_ms.is_none())
    {
        return None;
    }

    Some(EofScan {
        video_end_dts_ms,
        last_audio_dts_ms,
        audio_end_dts_ms,
    })
}

#[cfg(test)]
pub(super) mod test_helpers {
    use std::io::Write;
    use std::path::Path;

    pub(in super::super) fn write_flv_tag(
        out: &mut impl Write,
        tag_type: u8,
        timestamp_ms: i32,
        payload: &[u8],
    ) {
        let ts = timestamp_ms as u32;
        let size = payload.len() as u32;
        let header = [
            tag_type,
            ((size >> 16) & 0xFF) as u8,
            ((size >> 8) & 0xFF) as u8,
            (size & 0xFF) as u8,
            ((ts >> 16) & 0xFF) as u8,
            ((ts >> 8) & 0xFF) as u8,
            (ts & 0xFF) as u8,
            ((ts >> 24) & 0xFF) as u8,
            0,
            0,
            0,
        ];
        out.write_all(&header).unwrap();
        out.write_all(payload).unwrap();
        out.write_all(&(size + 11).to_be_bytes()).unwrap();
    }

    pub(in super::super) fn write_hevc_aac_flv(
        path: &Path,
        video_dts: &[i32],
        video_cts: i32,
        audio_dts: &[i32],
    ) {
        let mut file = std::fs::File::create(path).unwrap();
        let flags = (u8::from(!audio_dts.is_empty()) << 2) | u8::from(!video_dts.is_empty());
        file.write_all(&[b'F', b'L', b'V', 1, flags, 0, 0, 0, 9, 0, 0, 0, 0])
            .unwrap();
        if !audio_dts.is_empty() {
            // 22050Hz mono AAC sequence header.
            write_flv_tag(&mut file, super::TAG_TYPE_AUDIO, 0, b"\xaf\x00\x13\x88");
        }

        let cts_bytes = video_cts.to_be_bytes();
        let mut vi = 0;
        let mut ai = 0;
        while vi < video_dts.len() || ai < audio_dts.len() {
            let take_video = match (video_dts.get(vi), audio_dts.get(ai)) {
                (Some(v), Some(a)) => v <= a,
                (Some(_), None) => true,
                _ => false,
            };
            if take_video {
                let ts = video_dts[vi];
                let first_byte = if vi == 0 { 0x91 } else { 0xa1 };
                let payload = [
                    first_byte,
                    b'h',
                    b'v',
                    b'c',
                    b'1',
                    cts_bytes[1],
                    cts_bytes[2],
                    cts_bytes[3],
                    0x00,
                ];
                write_flv_tag(&mut file, super::TAG_TYPE_VIDEO, ts, &payload);
                vi += 1;
            } else {
                write_flv_tag(
                    &mut file,
                    super::TAG_TYPE_AUDIO,
                    audio_dts[ai],
                    b"\xaf\x01\x21\x10\x04",
                );
                ai += 1;
            }
        }
        file.flush().unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::test_helpers::write_hevc_aac_flv;
    use super::*;

    #[test]
    fn probes_head_and_tail_and_computes_concat_alignment() {
        let dir = tempfile::tempdir().unwrap();
        let v_dts: Vec<i32> = (0..48).map(|i| (i * 1000) / 24).collect();
        let v_dts_offset: Vec<i32> = (0..48).map(|i| 1000 + (i * 1000) / 24).collect();
        let aac_step = 1_024_000.0 / 22050.0;

        let make_audio = |start: f64, count: usize| -> Vec<i32> {
            (0..count)
                .map(|i| (start + i as f64 * aac_step).round() as i32)
                .collect()
        };

        let cases = [
            // Positive CTS with aligned audio: start_time comes from audio,
            // shift lands on the 2000ms video boundary.
            (
                "positive_cts_aligned",
                v_dts.as_slice(),
                83,
                make_audio(2.0, 43),
                v_dts.as_slice(),
                85,
                make_audio(39.0, 42),
                2.0,
                39.0,
                2000.0,
            ),
            // Pre-existing leaked audio tail in seg0 (0..2740ms) paired with
            // seg1 whose audio starts late at 809ms: seg1 start_time comes from
            // parsed video CTS (81ms) and shift still aligns video at 2000ms.
            (
                "leaked_audio_tail_late_next_audio",
                v_dts.as_slice(),
                83,
                make_audio(0.0, 60),
                v_dts.as_slice(),
                81,
                make_audio(809.0, 25),
                0.0,
                81.0,
                2000.0,
            ),
            // Leaked audio tail in seg0 paired with seg1 audio starting at 0ms:
            // aligning to video end would collide audio, so boundary advances
            // past seg0's audio end (~2786ms).
            (
                "leaked_audio_tail_colliding_next_audio",
                v_dts.as_slice(),
                83,
                make_audio(0.0, 60),
                v_dts.as_slice(),
                81,
                make_audio(0.0, 42),
                0.0,
                0.0,
                2786.0,
            ),
            // Exact audio DTS tie (`last_audio == v_end == 2000ms`, next audio at 0ms)
            // advances to `a_end` instead of colliding on 2000ms.
            (
                "exact_audio_dts_tie",
                v_dts.as_slice(),
                0,
                vec![1907, 1954, 2000],
                v_dts.as_slice(),
                0,
                make_audio(0.0, 42),
                0.0,
                0.0,
                2046.4,
            ),
            // Video-only next segment after leaked audio tail does not invert
            // missing audio to offset 0ms and keeps the 2000ms video boundary.
            (
                "video_only_next_keeps_video_boundary",
                v_dts.as_slice(),
                83,
                make_audio(0.0, 60),
                v_dts.as_slice(),
                81,
                Vec::new(),
                0.0,
                81.0,
                2000.0,
            ),
            // Negative CTS (Open-GOP RASL) and non-zero opening DTS: seg1 starts
            // at DTS=1000ms with CTS=-41ms (start_time=959ms); shift places
            // seg1's first_dts=1000ms onto seg0's v_end=2000ms -> delta=1000ms.
            (
                "negative_cts_and_nonzero_first_dts",
                v_dts.as_slice(),
                -41,
                make_audio(0.0, 43),
                v_dts_offset.as_slice(),
                -41,
                make_audio(1000.0, 42),
                -41.0,
                959.0,
                1000.0,
            ),
        ];

        for (
            name,
            v0,
            cts0,
            a0,
            v1,
            cts1,
            a1,
            expected_t0_start,
            expected_t1_start,
            expected_shift_ms,
        ) in cases
        {
            let seg0 = dir.path().join(format!("{name}_0.flv"));
            let seg1 = dir.path().join(format!("{name}_1.flv"));
            write_hevc_aac_flv(&seg0, v0, cts0, &a0);
            write_hevc_aac_flv(&seg1, v1, cts1, &a1);

            let t0 = probe_flv_boundary(&seg0).unwrap();
            let t1 = probe_flv_boundary(&seg1).unwrap();
            assert_eq!(t0.start_time_ms, expected_t0_start, "{name}");
            assert_eq!(t1.start_time_ms, expected_t1_start, "{name}");

            let dur_secs = concat_duration_secs(&t0, &t1).unwrap();
            let ffmpeg_shift_ms = t0.start_time_ms + dur_secs * 1000.0 - t1.start_time_ms;
            assert!(
                (ffmpeg_shift_ms - expected_shift_ms).abs() <= 2.0,
                "case {name}: expected shift ~{expected_shift_ms}ms, got {ffmpeg_shift_ms}ms (dur={dur_secs}s)"
            );
        }
    }

    #[test]
    fn rejects_zero_cadence_and_parses_extended_aac_and_signed_timestamps() {
        let dir = tempfile::tempdir().unwrap();

        // Single-frame video segment has no derivable video frame cadence and
        // must return None rather than emitting a 0ms step collision.
        let one_frame = dir.path().join("one_frame.flv");
        write_hevc_aac_flv(&one_frame, &[0], 84, &[0]);
        assert!(probe_flv_boundary(&one_frame).is_none());

        // Corrupt SI24-clamped negative CTS (-8_388_608 ms) wraps FFmpeg's
        // unsigned FLV timestamps and must decline rather than emit a ~2.3h
        // concat duration.
        let corrupt_cts = dir.path().join("corrupt_cts.flv");
        let v_ok: Vec<i32> = (0..12).map(|i| i * 40).collect();
        write_hevc_aac_flv(&corrupt_cts, &v_ok, -(1 << 23), &[0, 46, 92]);
        assert!(probe_flv_boundary(&corrupt_cts).is_none());

        // Signed negative opening timestamp (-40ms) is read as SI32, not ~49.7 days.
        let neg_ts = dir.path().join("neg_ts.flv");
        let v_neg: Vec<i32> = (0..12).map(|i| -40 + i * 40).collect();
        write_hevc_aac_flv(&neg_ts, &v_neg, 0, &[]);
        let timing = probe_flv_boundary(&neg_ts).unwrap();
        assert_eq!(timing.first_dts_ms, -40.0);
        assert_eq!(timing.start_time_ms, -40.0);
        assert_eq!(timing.video_end_dts_ms, Some(440.0));

        // Extended AAC object type (31 = 0b11111) + 6-bit ext (0b000010) +
        // 4-bit freq_index 4 (44100 Hz = 0b0100) + 1 trailing bit:
        // b0 = 0b11111_000 = 0xF8, b1 = 0b010_0100_0 = 0x48 (only 2 bytes needed).
        assert_eq!(parse_aac_sample_rate(&[0xF8, 0x48]), Some(44_100.0));

        // Video-only FLV (> 16 frames, header has_audio=false) stops BOF early
        // with `reached_end = false` yet still reports `audio_offset_lower_bound_ms = None`.
        let video_only = dir.path().join("video_only_24.flv");
        let v24: Vec<i32> = (0..24).map(|i| i * 40).collect();
        write_hevc_aac_flv(&video_only, &v24, 80, &[]);
        let vo_timing = probe_flv_boundary(&video_only).unwrap();
        assert_eq!(vo_timing.audio_offset_lower_bound_ms, None);
        assert_eq!(vo_timing.video_end_dts_ms, Some(960.0));

        // Large FLV (> 256 KiB EOF_TAIL_WINDOW_BYTES) exercises the out-of-window
        // 1-seek/1-read fallback, `cached_prev_size` handoff, and `window_start` straddle.
        let large_flv = dir.path().join("large_straddle.flv");
        {
            use std::io::Write;
            let mut file = std::fs::File::create(&large_flv).unwrap();
            file.write_all(&[b'F', b'L', b'V', 1, 0x05, 0, 0, 0, 9, 0, 0, 0, 0])
                .unwrap();
            test_helpers::write_flv_tag(&mut file, TAG_TYPE_AUDIO, 0, b"\xaf\x00\x13\x88");
            // 12 video frames of 32 KiB each (~384 KiB > 256 KiB tail window),
            // interleaved with 12 audio frames.
            let mut video_payload = vec![0u8; 32 * 1024];
            video_payload[1..5].copy_from_slice(b"hvc1");
            video_payload[7] = 84; // +84ms CTS
            for i in 0..12_i32 {
                video_payload[0] = if i == 0 { 0x91 } else { 0xa1 };
                test_helpers::write_flv_tag(&mut file, TAG_TYPE_VIDEO, i * 40, &video_payload);
                test_helpers::write_flv_tag(
                    &mut file,
                    TAG_TYPE_AUDIO,
                    2 + i * 46,
                    b"\xaf\x01\x21\x10\x04",
                );
            }
            file.flush().unwrap();
        }
        let large_timing = probe_flv_boundary(&large_flv).unwrap();
        assert_eq!(large_timing.first_dts_ms, 0.0);
        assert_eq!(large_timing.start_time_ms, 2.0);
        assert_eq!(large_timing.video_end_dts_ms, Some(480.0));
        assert!(
            (large_timing.audio_end_dts_ms.unwrap() - (2.0 + 11.0 * 46.0 + 1_024_000.0 / 22050.0))
                .abs()
                <= 0.5
        );
    }
}
