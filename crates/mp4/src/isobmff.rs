//! Minimal ISOBMFF (ISO Base Media File Format) box parsing for fMP4 init segments.
//!
//! This module provides just enough parsing to detect codec types from fMP4
//! initialization segments used in HLS/CMAF delivery. It walks the box tree
//! to find sample entries in the `stsd` box and identifies codecs by FourCC.

use bytes::Bytes;
use media_types::{AudioCodecInfo, VideoCodecInfo};
use tracing::debug;

use crate::box_utils::{box_at, find_first_box_payload};
use crate::{Resolution, Rotation, SampleAspectRatio, VideoGeometry};

#[cfg(test)]
use crate::box_utils::read_box_header;

/// Well-known ISOBMFF container box FourCCs that we descend into.
const CONTAINER_BOXES: &[[u8; 4]] = &[*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl"];

/// Bytes of a visual sample entry body before its child boxes begin
/// (ISO/IEC 14496-12 §8.5.2.2 SampleEntry and §12.1.3 VisualSampleEntry):
///   6 reserved + 2 data_reference_index + 16 pre-defined/reserved +
///   2 width + 2 height + 4 horiz_res + 4 vert_res + 4 reserved +
///   2 frame_count + 32 compressor_name + 2 depth + 2 pre-defined = 78 bytes,
/// counted from the end of the box header.
const VISUAL_SAMPLE_ENTRY_HEADER: usize = 78;

/// Bytes of an audio sample entry body before its child boxes begin
/// (ISO/IEC 14496-12 §8.5.2.2 SampleEntry and §12.2.3 AudioSampleEntry):
///   6 reserved + 2 data_reference_index + 8 reserved +
///   2 channelcount + 2 samplesize + 4 pre-defined/reserved +
///   4 samplerate (16.16 fixed-point) = 28 bytes,
/// counted from the end of the box header.
const AUDIO_SAMPLE_ENTRY_HEADER: usize = 28;

/// Extra header bytes in QuickTime SoundDescription v1 (version == 1).
const QUICKTIME_AUDIO_V1_EXTRA: usize = 16;

/// ISO/IEC 14496-3 Table 1.22 standard AAC sampling frequencies indexed by the
/// 4-bit `samplingFrequencyIndex`.
const AAC_SAMPLE_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

/// Options for parsing and profiling fMP4 init segments.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParseOptions {
    /// If `true`, attempt to parse codec configuration data to populate
    /// [`InitSegmentInfo::video_resolution`].
    pub include_resolution: bool,
}

/// Result of parsing an fMP4 init segment for codec information.
#[derive(Debug, Clone, Default)]
pub struct InitSegmentInfo {
    pub has_av1: bool,
    pub has_h264: bool,
    pub has_h265: bool,
    pub has_aac: bool,
    pub has_ac3: bool,
    /// Raw `av1C` box payload (`AV1CodecConfigurationRecord` bytes), if found.
    pub av1c_data: Option<Bytes>,
    /// Raw `avcC` box payload (`AVCDecoderConfigurationRecord` bytes), if found.
    pub avcc_data: Option<Bytes>,
    /// Raw `hvcC` box payload (`HEVCDecoderConfigurationRecord` bytes), if found.
    pub hvcc_data: Option<Bytes>,
    /// Best-effort video resolution extracted from codec configuration (falling
    /// back to `VisualSampleEntry` width/height), if available.
    pub video_resolution: Option<Resolution>,
    /// Sample aspect ratio extracted from `pasp` or codec VUI parameters, if available.
    pub video_sar: Option<SampleAspectRatio>,
    /// Clockwise display rotation parsed from the video track's `tkhd` matrix.
    pub video_rotation: Rotation,
    /// Fallback video resolution read from `VisualSampleEntry` width/height.
    sample_entry_resolution: Option<Resolution>,
    /// Container-level `pasp` sample aspect ratio from `VisualSampleEntry`.
    pasp_sar: Option<SampleAspectRatio>,
    /// Normalized audio codec identifier (`"AAC"`, `"AC3"`, `"EAC3"`, `"Opus"`).
    pub audio_codec: Option<&'static str>,
    /// Best-effort audio sample rate in Hz.
    pub audio_sample_rate: Option<u32>,
    /// Best-effort audio channel count.
    pub audio_channels: Option<u8>,
    /// Raw codec-specific audio configuration bytes (`AudioSpecificConfig`
    /// extracted from `esds`, or `dac3`/`dec3`/`dOps` payload).
    pub audio_config_data: Option<Bytes>,
}

/// Parse an fMP4 init segment.
///
/// This API is intentionally minimal and uses `Bytes` throughout to allow
/// zero-copy slicing of codec configuration boxes.
pub fn parse_init_segment(data: &Bytes) -> InitSegmentInfo {
    parse_init_segment_with_options(data, ParseOptions::default())
}

/// Parse an fMP4 init segment with options.
pub fn parse_init_segment_with_options(data: &Bytes, options: ParseOptions) -> InitSegmentInfo {
    let mut info = InitSegmentInfo::default();
    walk_boxes_bytes(data, 0, data.len(), &mut info);
    if options.include_resolution {
        let codec_geom = info.video_geometry_from_codec_config();
        info.video_resolution = codec_geom
            .map(|(res, _)| res)
            .or(info.sample_entry_resolution);
        info.video_sar = info.pasp_sar.or(codec_geom.and_then(|(_, sar)| sar));
    } else {
        info.video_sar = info.pasp_sar;
    }
    info
}

fn walk_boxes_bytes(data: &Bytes, start: usize, end: usize, info: &mut InitSegmentInfo) {
    let mut offset = start;
    while offset < end {
        let Some(parsed) = box_at(data, offset, end) else {
            break;
        };

        if parsed.fourcc == *b"trak" {
            walk_trak_bytes(data, parsed.body_start, parsed.body_end, info);
        } else if CONTAINER_BOXES.contains(&parsed.fourcc) {
            walk_boxes_bytes(data, parsed.body_start, parsed.body_end, info);
        } else if parsed.fourcc == *b"stsd" {
            parse_stsd_bytes(data, parsed.body_start, parsed.body_end, info);
        }

        offset = parsed.end;
    }
}

fn walk_trak_bytes(data: &Bytes, start: usize, end: usize, info: &mut InitSegmentInfo) {
    let had_video_before = info.has_video_track();
    let mut trak_rotation: Option<Rotation> = None;
    let mut offset = start;
    while offset < end {
        let Some(parsed) = box_at(data, offset, end) else {
            break;
        };

        if parsed.fourcc == *b"tkhd" {
            if let Some(tkhd) = parse_tkhd_geometry(&data[parsed.body_start..parsed.body_end]) {
                trak_rotation = Some(tkhd.rotation);
            }
        } else if CONTAINER_BOXES.contains(&parsed.fourcc) {
            walk_boxes_bytes(data, parsed.body_start, parsed.body_end, info);
        } else if parsed.fourcc == *b"stsd" {
            parse_stsd_bytes(data, parsed.body_start, parsed.body_end, info);
        }

        offset = parsed.end;
    }

    if !had_video_before
        && info.has_video_track()
        && let Some(rotation) = trak_rotation
    {
        info.video_rotation = rotation;
    }
}

/// Parse the `stsd` (Sample Description) box to identify codec sample entries.
///
/// `stsd` is a FullBox: 4 bytes (version + flags) + 4 bytes (entry_count),
/// followed by sample entry boxes.
fn parse_stsd_bytes(data: &Bytes, start: usize, end: usize, info: &mut InitSegmentInfo) {
    if end - start < 8 {
        return;
    }

    let header = &data[start..end];
    let entry_count = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let mut offset = start + 8;

    for _ in 0..entry_count {
        if offset + 8 > end {
            break;
        }

        let Some(parsed) = box_at(data, offset, end) else {
            break;
        };

        debug!(
            "Found sample entry: {} (size: {})",
            fourcc_to_string(&parsed.fourcc),
            parsed.size
        );

        match &parsed.fourcc {
            b"av01" => {
                info.has_av1 = true;
                parse_visual_entry_dimensions(data, parsed.body_start, parsed.body_end, info);
                let inner_offset = parsed.header_size + VISUAL_SAMPLE_ENTRY_HEADER;
                if inner_offset < parsed.size {
                    let inner_start = offset + inner_offset;
                    let inner_end = parsed.end;
                    info.av1c_data = find_first_box_payload(data, inner_start, inner_end, *b"av1C");
                    if let Some(pasp) =
                        find_first_box_payload(data, inner_start, inner_end, *b"pasp")
                    {
                        info.pasp_sar = parse_pasp_box(&pasp);
                    }
                }
            }
            b"avc1" | b"avc3" => {
                info.has_h264 = true;
                parse_visual_entry_dimensions(data, parsed.body_start, parsed.body_end, info);
                let inner_offset = parsed.header_size + VISUAL_SAMPLE_ENTRY_HEADER;
                if inner_offset < parsed.size {
                    let inner_start = offset + inner_offset;
                    let inner_end = parsed.end;
                    info.avcc_data = find_first_box_payload(data, inner_start, inner_end, *b"avcC");
                    if let Some(pasp) =
                        find_first_box_payload(data, inner_start, inner_end, *b"pasp")
                    {
                        info.pasp_sar = parse_pasp_box(&pasp);
                    }
                }
            }
            b"hvc1" | b"hev1" => {
                info.has_h265 = true;
                parse_visual_entry_dimensions(data, parsed.body_start, parsed.body_end, info);
                let inner_offset = parsed.header_size + VISUAL_SAMPLE_ENTRY_HEADER;
                if inner_offset < parsed.size {
                    let inner_start = offset + inner_offset;
                    let inner_end = parsed.end;
                    info.hvcc_data = find_first_box_payload(data, inner_start, inner_end, *b"hvcC");
                    if let Some(pasp) =
                        find_first_box_payload(data, inner_start, inner_end, *b"pasp")
                    {
                        info.pasp_sar = parse_pasp_box(&pasp);
                    }
                }
            }
            b"mp4a" => {
                info.has_aac = true;
                info.audio_codec = Some("AAC");
                parse_audio_sample_entry(data, parsed.body_start, parsed.body_end, *b"esds", info);
                if let Some(esds) = info.audio_config_data.clone()
                    && let Some(asc) = extract_asc_from_esds(&esds)
                {
                    if let Some((sr, ch)) = parse_audio_specific_config(&asc) {
                        info.audio_sample_rate = Some(sr);
                        if let Some(ch) = ch {
                            info.audio_channels = Some(ch);
                        }
                    }
                    info.audio_config_data = Some(asc);
                }
            }
            b"ac-3" => {
                info.has_ac3 = true;
                info.audio_codec = Some("AC3");
                parse_audio_sample_entry(data, parsed.body_start, parsed.body_end, *b"dac3", info);
            }
            b"ec-3" => {
                info.has_ac3 = true;
                info.audio_codec = Some("EAC3");
                parse_audio_sample_entry(data, parsed.body_start, parsed.body_end, *b"dec3", info);
            }
            b"Opus" => {
                info.audio_codec = Some("Opus");
                parse_audio_sample_entry(data, parsed.body_start, parsed.body_end, *b"dOps", info);
                if let Some(dops) = info.audio_config_data.as_ref()
                    && dops.len() >= 8
                {
                    // Opus in ISOBMFF §4.3.2: byte 1 is OutputChannelCount,
                    // bytes 4..8 are InputSampleRate (Opus decodes at 48 kHz).
                    if dops[1] > 0 {
                        info.audio_channels = Some(dops[1]);
                    }
                    let input_sr = u32::from_be_bytes([dops[4], dops[5], dops[6], dops[7]]);
                    info.audio_sample_rate = Some(if input_sr > 0 { input_sr } else { 48_000 });
                }
            }
            _ => {
                debug!(
                    "Unknown sample entry FourCC: {}",
                    fourcc_to_string(&parsed.fourcc)
                );
            }
        }

        offset = parsed.end;
    }
}

/// Extract fallback `width`/`height` from `VisualSampleEntry` (ISO/IEC 14496-12 §12.1.3).
fn parse_visual_entry_dimensions(
    data: &Bytes,
    body_start: usize,
    body_end: usize,
    info: &mut InitSegmentInfo,
) {
    if body_end.saturating_sub(body_start) < 28 {
        return;
    }
    let body = &data[body_start..body_end];
    let width = u16::from_be_bytes([body[24], body[25]]) as u32;
    let height = u16::from_be_bytes([body[26], body[27]]) as u32;
    if width > 0 && height > 0 {
        info.sample_entry_resolution = Some(Resolution::new(width, height));
    }
}

/// Extract `channelcount`, `samplerate`, and codec-specific child box from
/// `AudioSampleEntry` (ISO/IEC 14496-12 §12.2.3).
fn parse_audio_sample_entry(
    data: &Bytes,
    body_start: usize,
    body_end: usize,
    config_fourcc: [u8; 4],
    info: &mut InitSegmentInfo,
) {
    if body_end.saturating_sub(body_start) < AUDIO_SAMPLE_ENTRY_HEADER {
        return;
    }
    let body = &data[body_start..body_end];
    let entry_version = u16::from_be_bytes([body[8], body[9]]);
    let channels = u16::from_be_bytes([body[16], body[17]]);
    if channels > 0
        && let Ok(ch) = u8::try_from(channels)
    {
        info.audio_channels = Some(ch);
    }
    let sr_fixed = u32::from_be_bytes([body[24], body[25], body[26], body[27]]);
    let sample_rate = sr_fixed >> 16;
    if sample_rate > 0 {
        info.audio_sample_rate = Some(sample_rate);
    }

    let inner_start = body_start + AUDIO_SAMPLE_ENTRY_HEADER;
    let mut cfg = find_first_box_payload(data, inner_start, body_end, config_fourcc);
    if cfg.is_none() && entry_version == 1 && inner_start + QUICKTIME_AUDIO_V1_EXTRA < body_end {
        cfg = find_first_box_payload(
            data,
            inner_start + QUICKTIME_AUDIO_V1_EXTRA,
            body_end,
            config_fourcc,
        );
    }
    info.audio_config_data = cfg;
}

/// Read an ISO/IEC 14496-1 §8.3.3 expandable descriptor size (up to 4 bytes).
fn read_descriptor_len(data: &[u8], mut pos: usize) -> Option<(usize, usize)> {
    let mut len = 0usize;
    for _ in 0..4 {
        let byte = *data.get(pos)?;
        pos += 1;
        len = (len << 7) | usize::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some((len, pos));
        }
    }
    None
}

/// Extract `DecoderSpecificInfo` (`AudioSpecificConfig`) bytes from an `esds`
/// FullBox payload (ISO/IEC 14496-14 §5.6 & ISO/IEC 14496-1 §7.2.6.5).
fn extract_asc_from_esds(esds: &Bytes) -> Option<Bytes> {
    // Skip 4-byte FullBox version/flags.
    let mut pos = 4usize;
    let data = esds.as_ref();
    // Optional ES_DescrTag (0x03).
    if data.get(pos) == Some(&0x03) {
        pos += 1;
        let (es_len, next) = read_descriptor_len(data, pos)?;
        let es_end = next.checked_add(es_len)?.min(data.len());
        pos = next;
        // 2-byte ES_ID + 1-byte flags.
        let flags = *data.get(pos.checked_add(2)?)?;
        pos += 3;
        if flags & 0x80 != 0 {
            pos = pos.checked_add(2)?;
        }
        if flags & 0x40 != 0 {
            let url_len = usize::from(*data.get(pos)?);
            pos = pos.checked_add(1)?.checked_add(url_len)?;
        }
        if flags & 0x20 != 0 {
            pos = pos.checked_add(2)?;
        }
        if pos > es_end {
            return None;
        }
    }
    // DecoderConfigDescrTag (0x04).
    if data.get(pos) != Some(&0x04) {
        return None;
    }
    pos += 1;
    let (dc_len, next) = read_descriptor_len(data, pos)?;
    let dc_end = next.checked_add(dc_len)?.min(data.len());
    // 13-byte DecoderConfigDescriptor header.
    pos = next.checked_add(13)?;
    while pos < dc_end {
        let tag = *data.get(pos)?;
        pos += 1;
        let (desc_len, payload_start) = read_descriptor_len(data, pos)?;
        let payload_end = payload_start.checked_add(desc_len)?;
        if payload_end > dc_end {
            return None;
        }
        if tag == 0x05 {
            return Some(esds.slice(payload_start..payload_end));
        }
        pos = payload_end;
    }
    None
}

/// Parse `sampling_frequency` and `channel_configuration` from an AAC
/// `AudioSpecificConfig` (ISO/IEC 14496-3 §1.6.2.1 Table 1.19).
fn parse_audio_specific_config(asc: &[u8]) -> Option<(u32, Option<u8>)> {
    let read_bits = |bit_offset: &mut usize, count: usize| -> Option<u32> {
        let mut val = 0u32;
        for _ in 0..count {
            let byte_idx = *bit_offset / 8;
            let bit_in_byte = 7 - (*bit_offset % 8);
            let bit = u32::from((*asc.get(byte_idx)? >> bit_in_byte) & 1);
            val = (val << 1) | bit;
            *bit_offset += 1;
        }
        Some(val)
    };

    let mut bit_offset = 0usize;
    let object_type = read_bits(&mut bit_offset, 5)?;
    if object_type == 31 {
        let _ext = read_bits(&mut bit_offset, 6)?;
    }
    let freq_index = read_bits(&mut bit_offset, 4)? as usize;
    let sample_rate = if freq_index == 0x0F {
        read_bits(&mut bit_offset, 24)?
    } else {
        *AAC_SAMPLE_RATES.get(freq_index)?
    };
    if sample_rate == 0 {
        return None;
    }
    let ch_cfg = read_bits(&mut bit_offset, 4)? as u8;
    let channels = match ch_cfg {
        1..=6 => Some(ch_cfg),
        7 => Some(8),
        _ => None,
    };
    Some((sample_rate, channels))
}

fn fourcc_to_string(fourcc: &[u8; 4]) -> String {
    fourcc
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

impl InitSegmentInfo {
    /// Raw video codec configuration bytes (`av1C` / `hvcC` / `avcC`) for the
    /// primary recognized video codec, if present.
    pub fn video_config_bytes(&self) -> Option<&[u8]> {
        if self.has_av1 {
            self.av1c_data.as_deref()
        } else if self.has_h265 {
            self.hvcc_data.as_deref()
        } else if self.has_h264 {
            self.avcc_data.as_deref()
        } else {
            None
        }
    }

    /// Raw audio codec configuration bytes (`AudioSpecificConfig` / `dac3` /
    /// `dec3` / `dOps`), if present.
    pub fn audio_config_bytes(&self) -> Option<&[u8]> {
        self.audio_config_data.as_deref()
    }

    /// Build a [`VideoCodecInfo`] snapshot from this parsed init segment.
    ///
    /// Uses normalized codec family names (`"AVC"`, `"HEVC"`, `"AV1"`) matching
    /// `flv-fix`. Callers supply the CRC32 `signature` of [`Self::video_config_bytes`].
    pub fn video_codec_info(&self, signature: u32) -> Option<VideoCodecInfo> {
        let (codec, profile, level) = if self.has_av1 {
            let (p, l) = self
                .av1c_data
                .as_deref()
                .filter(|b| b.len() >= 2)
                .map(|b| (Some((b[1] >> 5) & 0x07), Some(b[1] & 0x1F)))
                .unwrap_or((None, None));
            ("AV1", p, l)
        } else if self.has_h265 {
            let (p, l) = self
                .hvcc_data
                .as_deref()
                .filter(|b| b.len() >= 13)
                .map(|b| (Some(b[1] & 0x1F), Some(b[12])))
                .unwrap_or((None, None));
            ("HEVC", p, l)
        } else if self.has_h264 {
            let (p, l) = self
                .avcc_data
                .as_deref()
                .filter(|b| b.len() >= 4)
                .map(|b| (Some(b[1]), Some(b[3])))
                .unwrap_or((None, None));
            ("AVC", p, l)
        } else {
            return None;
        };

        let resolution = self.video_resolution.or(self.sample_entry_resolution);
        Some(VideoCodecInfo {
            codec: codec.to_string(),
            profile,
            level,
            width: resolution.map(|r| r.width),
            height: resolution.map(|r| r.height),
            signature,
        })
    }

    /// Build an [`AudioCodecInfo`] snapshot from this parsed init segment.
    ///
    /// Callers supply the CRC32 `signature` of [`Self::audio_config_bytes`].
    pub fn audio_codec_info(&self, signature: u32) -> Option<AudioCodecInfo> {
        let codec = self.audio_codec?;
        Some(AudioCodecInfo {
            codec: codec.to_string(),
            sample_rate: self.audio_sample_rate,
            channels: self.audio_channels,
            signature,
        })
    }

    fn has_video_track(&self) -> bool {
        self.has_av1 || self.has_h264 || self.has_h265 || self.sample_entry_resolution.is_some()
    }

    /// Best-effort video display geometry (coded dimensions, SAR, and `tkhd`
    /// rotation) extracted from this init segment.
    ///
    /// Populates codec-level resolution and VUI SAR when parsed with
    /// `ParseOptions { include_resolution: true }`, falling back to the
    /// container `VisualSampleEntry` dimensions otherwise.
    pub fn video_geometry(&self) -> Option<VideoGeometry> {
        let coded = self.video_resolution.or(self.sample_entry_resolution)?;
        if coded.width == 0 || coded.height == 0 {
            return None;
        }
        Some(
            VideoGeometry::new(coded.width, coded.height)
                .with_sar(self.video_sar.or(self.pasp_sar))
                .with_rotation(self.video_rotation),
        )
    }

    fn video_geometry_from_codec_config(&self) -> Option<(Resolution, Option<SampleAspectRatio>)> {
        decode_codec_geometry(
            self.has_av1.then_some(self.av1c_data.as_ref()).flatten(),
            self.has_h265.then_some(self.hvcc_data.as_ref()).flatten(),
            self.has_h264.then_some(self.avcc_data.as_ref()).flatten(),
        )
    }
}

/// Geometry parsed from an ISOBMFF `tkhd` box (ISO/IEC 14496-12 §8.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TkhdGeometry {
    pub(crate) enabled: bool,
    pub(crate) rotation: Rotation,
    pub(crate) display_size: Option<Resolution>,
}

/// Geometry parsed from a visual track's `stsd` box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VisualStsdGeometry {
    pub(crate) coded: Option<Resolution>,
    pub(crate) sar: Option<SampleAspectRatio>,
    pub(crate) is_still_image: bool,
}

/// Parse a `pasp` (PixelAspectRatioBox, ISO/IEC 14496-12 §12.1.4.2).
pub(crate) fn parse_pasp_box(payload: &[u8]) -> Option<SampleAspectRatio> {
    if payload.len() < 8 {
        return None;
    }
    let h_spacing = u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
    let v_spacing = u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]);
    SampleAspectRatio::new(h_spacing, v_spacing)
}

/// Parse track enable flag, transformation matrix rotation, and fallback 16.16
/// display dimensions from a `tkhd` FullBox body (ISO/IEC 14496-12 §8.3.2).
pub(crate) fn parse_tkhd_geometry(body: &[u8]) -> Option<TkhdGeometry> {
    if body.len() < 4 {
        return None;
    }
    let version = body[0];
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    let enabled = (flags & 0x0000_0001) != 0;

    let matrix_offset = match version {
        0 => 40usize,
        1 => 52usize,
        _ => return None,
    };
    let size_offset = matrix_offset + 36;
    if body.len() < size_offset + 8 {
        return None;
    }

    let read_i32 =
        |off: usize| i32::from_be_bytes([body[off], body[off + 1], body[off + 2], body[off + 3]]);
    // 3x3 row-major matrix [a, b, u, c, d, v, tx, ty, w]; (a, b, c, d) are 16.16 fixed-point.
    let a = f64::from(read_i32(matrix_offset)) / 65536.0;
    let b = f64::from(read_i32(matrix_offset + 4)) / 65536.0;
    let c = f64::from(read_i32(matrix_offset + 12)) / 65536.0;
    let d = f64::from(read_i32(matrix_offset + 16)) / 65536.0;

    let scale_x = a.hypot(c);
    let scale_y = b.hypot(d);
    let rotation = if scale_x.is_finite() && scale_y.is_finite() && scale_x > 0.0 && scale_y > 0.0 {
        let deg = (b / scale_y).atan2(a / scale_x).to_degrees();
        Rotation::from_degrees_approx(deg).unwrap_or(Rotation::Deg0)
    } else {
        Rotation::Deg0
    };

    let raw_w = u32::from_be_bytes([
        body[size_offset],
        body[size_offset + 1],
        body[size_offset + 2],
        body[size_offset + 3],
    ]);
    let raw_h = u32::from_be_bytes([
        body[size_offset + 4],
        body[size_offset + 5],
        body[size_offset + 6],
        body[size_offset + 7],
    ]);
    let w = raw_w.saturating_add(0x8000) >> 16;
    let h = raw_h.saturating_add(0x8000) >> 16;
    let display_size = (w > 0 && h > 0).then_some(Resolution::new(w, h));

    Some(TkhdGeometry {
        enabled,
        rotation,
        display_size,
    })
}

/// Extract coded resolution and VUI SAR from `av1C` / `hvcC` / `avcC` payloads.
pub(crate) fn decode_codec_geometry(
    av1c: Option<&Bytes>,
    hvcc: Option<&Bytes>,
    avcc: Option<&Bytes>,
) -> Option<(Resolution, Option<SampleAspectRatio>)> {
    if let Some(av1c) = av1c
        && let Ok(config_obu) = av1::AV1CodecConfigurationRecord::config_obu_bytes(av1c)
        && !config_obu.is_empty()
    {
        let mut obu_cursor = std::io::Cursor::new(config_obu);
        if let Ok(header) = av1::ObuHeader::parse(&mut obu_cursor)
            && let Ok(seq) = av1::seq::SequenceHeaderObu::parse(header, &mut obu_cursor)
            && let (Ok(w), Ok(h)) = (
                u32::try_from(seq.max_frame_width),
                u32::try_from(seq.max_frame_height),
            )
            && w > 0
            && h > 0
        {
            return Some((Resolution::new(w, h), None));
        }
    }

    if let Some(hvcc) = hvcc
        && let Ok(sps_bytes) = h265::HEVCDecoderConfigurationRecord::first_sps_nalu_bytes(hvcc)
        && let Ok(sps) = h265::SpsNALUnit::parse(std::io::Cursor::new(sps_bytes.as_ref()))
        && let (Ok(w), Ok(h)) = (
            u32::try_from(sps.rbsp.cropped_width()),
            u32::try_from(sps.rbsp.cropped_height()),
        )
        && w > 0
        && h > 0
    {
        let sar = sps
            .rbsp
            .sar()
            .and_then(|(n, d)| SampleAspectRatio::new(n, d));
        return Some((Resolution::new(w, h), sar));
    }

    if let Some(avcc) = avcc
        && let Ok(sps_bytes) = h264::AVCDecoderConfigurationRecord::first_sps_nalu_bytes(avcc)
        && let Ok(sps) =
            h264::Sps::parse_with_emulation_prevention(std::io::Cursor::new(sps_bytes.as_ref()))
        && let (Ok(w), Ok(h)) = (u32::try_from(sps.width()), u32::try_from(sps.height()))
        && w > 0
        && h > 0
    {
        let sar = sps.sar().and_then(|(n, d)| SampleAspectRatio::new(n, d));
        return Some((Resolution::new(w, h), sar));
    }

    None
}

/// Extract visual geometry from an `stsd` FullBox body (ISO/IEC 14496-12 §8.5.2).
///
/// When `assume_video_track` is `true` (confirmed via `hdlr == "vide"`), any
/// visual sample entry (including VP9, MPEG-4, ProRes, or encrypted `encv`) is
/// inspected for `VisualSampleEntry` dimensions, `pasp`, and nested codec
/// configuration boxes.
pub(crate) fn parse_visual_stsd_geometry(
    data: &Bytes,
    assume_video_track: bool,
) -> Option<VisualStsdGeometry> {
    if data.len() < 8 {
        return None;
    }

    let entry_count = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
    let mut offset = 8usize;
    let end = data.len();
    let mut fallback: Option<VisualStsdGeometry> = None;

    for _ in 0..entry_count.min(64) {
        if offset + 8 > end {
            break;
        }
        let Some(parsed) = box_at(data, offset, end) else {
            break;
        };

        let is_known_video = matches!(
            &parsed.fourcc,
            b"av01"
                | b"avc1"
                | b"avc2"
                | b"avc3"
                | b"avc4"
                | b"hvc1"
                | b"hev1"
                | b"dvh1"
                | b"dvhe"
                | b"vp08"
                | b"vp09"
                | b"mp4v"
                | b"encv"
        );
        let is_still_image = matches!(&parsed.fourcc, b"jpeg" | b"png " | b"mjp2");

        let body_len = parsed.body_end.saturating_sub(parsed.body_start);
        if (is_known_video && body_len >= 28)
            || (assume_video_track && body_len >= VISUAL_SAMPLE_ENTRY_HEADER)
        {
            let body = &data[parsed.body_start..parsed.body_end];
            let entry_w = u16::from_be_bytes([body[24], body[25]]) as u32;
            let entry_h = u16::from_be_bytes([body[26], body[27]]) as u32;
            let sample_entry_res =
                (entry_w > 0 && entry_h > 0).then_some(Resolution::new(entry_w, entry_h));

            let inner_start = parsed.body_start.saturating_add(VISUAL_SAMPLE_ENTRY_HEADER);
            let inner_end = parsed.body_end;
            let (av1c, hvcc, avcc, pasp_sar) = if inner_start < inner_end {
                let av1c = find_first_box_payload(data, inner_start, inner_end, *b"av1C");
                let hvcc = find_first_box_payload(data, inner_start, inner_end, *b"hvcC");
                let avcc = find_first_box_payload(data, inner_start, inner_end, *b"avcC");
                let pasp = find_first_box_payload(data, inner_start, inner_end, *b"pasp")
                    .and_then(|p| parse_pasp_box(&p));
                (av1c, hvcc, avcc, pasp)
            } else {
                (None, None, None, None)
            };

            let codec_geom = decode_codec_geometry(av1c.as_ref(), hvcc.as_ref(), avcc.as_ref());
            let coded = codec_geom.map(|(res, _)| res).or(sample_entry_res);
            let sar = pasp_sar.or(codec_geom.and_then(|(_, s)| s));

            let entry_geom = VisualStsdGeometry {
                coded,
                sar,
                is_still_image,
            };
            if entry_geom.coded.is_some() {
                return Some(entry_geom);
            }
            if fallback.is_none() {
                fallback = Some(entry_geom);
            }
        }

        offset = parsed.end;
    }

    fallback
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;
    use crate::test_support::{make_box, make_fullbox_body, make_visual_sample_entry};

    macro_rules! fixture {
        ($path:literal) => {
            Bytes::from_static(include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/",
                $path
            )))
        };
    }

    /// Encoder-produced initialization segments: the codec configuration box
    /// follows the full 78-byte visual sample entry fields, and the
    /// resolution comes from the parameter sets inside it.
    #[test]
    fn real_init_segments_yield_codec_configuration_and_resolution() {
        let options = ParseOptions {
            include_resolution: true,
        };
        let h264 = parse_init_segment_with_options(&fixture!("init/h264-112x64.mp4"), options);
        assert!(h264.has_h264 && h264.avcc_data.is_some());
        assert_eq!(h264.video_resolution, Some(Resolution::new(112, 64)));

        let h265 = parse_init_segment_with_options(&fixture!("init/hevc-96x48.mp4"), options);
        assert!(h265.has_h265 && h265.hvcc_data.is_some());
        assert_eq!(h265.video_resolution, Some(Resolution::new(96, 48)));

        let av1 = parse_init_segment_with_options(&fixture!("init/av1-80x64.mp4"), options);
        assert!(av1.has_av1 && av1.av1c_data.is_some());
        assert_eq!(av1.video_resolution, Some(Resolution::new(80, 64)));

        let aac = parse_init_segment(&fixture!("init/aac-mono.mp4"));
        assert!(aac.has_aac && !aac.has_h264);
        let aac_info = aac.audio_codec_info(0x1234).expect("aac info");
        assert_eq!(aac_info.codec, "AAC");
        assert_eq!(aac_info.sample_rate, Some(48_000));
        assert_eq!(aac_info.channels, Some(1));
        assert_eq!(
            aac.audio_config_bytes(),
            Some(&[0x11, 0x88, 0x56, 0xe5, 0x00][..])
        );

        let h264_info = h264.video_codec_info(0xabcd).expect("h264 info");
        assert_eq!(h264_info.codec, "AVC");
        assert_eq!((h264_info.profile, h264_info.level), (Some(100), Some(10)));
        assert_eq!((h264_info.width, h264_info.height), (Some(112), Some(64)));

        let h265_info = h265.video_codec_info(0).expect("h265 info");
        assert_eq!(h265_info.codec, "HEVC");
        assert_eq!((h265_info.profile, h265_info.level), (Some(1), Some(30)));

        let av1_info = av1.video_codec_info(0).expect("av1 info");
        assert_eq!(av1_info.codec, "AV1");
        assert_eq!((av1_info.profile, av1_info.level), (Some(0), Some(0)));
    }

    #[test]
    fn test_read_box_header_extended_size() {
        let mut data = vec![0x00, 0x00, 0x00, 0x01, b'm', b'o', b'o', b'v'];
        data.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 24]);
        data.extend_from_slice(&[0u8; 8]);
        let (size, fourcc, header_size) = read_box_header(&data).unwrap();
        assert_eq!(size, 24);
        assert_eq!(&fourcc, b"moov");
        assert_eq!(header_size, 16);
    }

    #[test]
    fn test_read_box_header_size_zero() {
        let data = [0x00, 0x00, 0x00, 0x00, b't', b'e', b's', b't', 1, 2, 3];
        let (size, fourcc, header_size) = read_box_header(&data).unwrap();
        assert_eq!(size, 11);
        assert_eq!(&fourcc, b"test");
        assert_eq!(header_size, 8);
    }

    #[test]
    fn test_read_box_header_too_short() {
        assert!(read_box_header(&[0; 7]).is_none());
        assert!(read_box_header(&[]).is_none());
    }

    #[test]
    fn test_parse_init_segment_with_h264() {
        let sample_entry = make_visual_sample_entry(b"avc1", &[]);
        let stsd_body = make_fullbox_body(&{
            let mut content = 1u32.to_be_bytes().to_vec();
            content.extend_from_slice(&sample_entry);
            content
        });
        let stsd = make_box(b"stsd", &stsd_body);
        let stbl = make_box(b"stbl", &stsd);
        let minf = make_box(b"minf", &stbl);
        let mdia = make_box(b"mdia", &minf);
        let trak = make_box(b"trak", &mdia);
        let moov = make_box(b"moov", &trak);

        let data = Bytes::from(moov);
        let info = parse_init_segment(&data);
        assert!(info.has_h264);
        assert!(!info.has_av1);
        assert!(!info.has_h265);
        assert!(info.avcc_data.is_none());
    }

    #[test]
    fn test_parse_init_segment_with_h265() {
        let sample_entry = make_visual_sample_entry(b"hvc1", &[]);
        let stsd_body = make_fullbox_body(&{
            let mut content = 1u32.to_be_bytes().to_vec();
            content.extend_from_slice(&sample_entry);
            content
        });
        let stsd = make_box(b"stsd", &stsd_body);
        let stbl = make_box(b"stbl", &stsd);
        let minf = make_box(b"minf", &stbl);
        let mdia = make_box(b"mdia", &minf);
        let trak = make_box(b"trak", &mdia);
        let moov = make_box(b"moov", &trak);

        let data = Bytes::from(moov);
        let info = parse_init_segment(&data);
        assert!(info.has_h265);
        assert!(!info.has_av1);
        assert!(!info.has_h264);
        assert!(info.hvcc_data.is_none());
    }

    #[test]
    fn test_parse_init_segment_with_options_resolution_opt_in_h264() {
        let avcc_payload = Bytes::from_static(
            b"\x01d\0\x1f\xff\xe1\0\x19\x67\x64\x00\x1F\xAC\xD9\x41\xE0\x6D\xF9\xE6\xA0\x20\x20\x28\x00\x00\x03\x00\x08\x00\x00\x03\x01\xE0\x01\0\x06h\xeb\xe3\xcb\"\xc0\xfd\xf8\xf8\0",
        );
        let avcc_box = make_box(b"avcC", avcc_payload.as_ref());
        let sample_entry = make_visual_sample_entry(b"avc1", &avcc_box);
        let stsd_body = make_fullbox_body(&{
            let mut content = 1u32.to_be_bytes().to_vec();
            content.extend_from_slice(&sample_entry);
            content
        });
        let stsd = make_box(b"stsd", &stsd_body);
        let stbl = make_box(b"stbl", &stsd);
        let minf = make_box(b"minf", &stbl);
        let mdia = make_box(b"mdia", &minf);
        let trak = make_box(b"trak", &mdia);
        let moov = make_box(b"moov", &trak);

        let data = Bytes::from(moov);
        let fast = parse_init_segment_with_options(
            &data,
            ParseOptions {
                include_resolution: false,
            },
        );
        assert!(fast.video_resolution.is_none());

        let full = parse_init_segment_with_options(
            &data,
            ParseOptions {
                include_resolution: true,
            },
        );
        assert!(full.video_resolution.is_some());

        let avcc = h264::AVCDecoderConfigurationRecord::parse(&mut std::io::Cursor::new(
            avcc_payload.clone(),
        ))
        .unwrap();
        let sps =
            h264::Sps::parse_with_emulation_prevention(std::io::Cursor::new(avcc.sps[0].as_ref()))
                .unwrap();
        assert_eq!(
            full.video_resolution.unwrap(),
            Resolution::new(sps.width() as u32, sps.height() as u32)
        );
    }

    #[test]
    fn test_parse_init_segment_with_options_resolution_opt_in_h265() {
        let hvcc_payload = Bytes::from_static(
            b"\x01\x01@\0\0\0\x90\0\0\0\0\0\x99\xf0\0\xfc\xfd\xf8\xf8\0\0\x0f\x03 \0\x01\0\x18@\x01\x0c\x01\xff\xff\x01@\0\0\x03\0\x90\0\0\x03\0\0\x03\0\x99\x95@\x90!\0\x01\0=B\x01\x01\x01@\0\0\x03\0\x90\0\0\x03\0\0\x03\0\x99\xa0\x01@ \x05\xa1e\x95R\x90\x84d_\xf8\xc0Z\x80\x80\x80\x82\0\0\x03\0\x02\0\0\x03\x01 \xc0\x0b\xbc\xa2\0\x02bX\0\x011-\x08\"\0\x01\0\x07D\x01\xc0\x93|\x0c\xc9",
        );
        let hvcc_box = make_box(b"hvcC", hvcc_payload.as_ref());
        let sample_entry = make_visual_sample_entry(b"hvc1", &hvcc_box);
        let stsd_body = make_fullbox_body(&{
            let mut content = 1u32.to_be_bytes().to_vec();
            content.extend_from_slice(&sample_entry);
            content
        });
        let stsd = make_box(b"stsd", &stsd_body);
        let stbl = make_box(b"stbl", &stsd);
        let minf = make_box(b"minf", &stbl);
        let mdia = make_box(b"mdia", &minf);
        let trak = make_box(b"trak", &mdia);
        let moov = make_box(b"moov", &trak);

        let data = Bytes::from(moov);
        let fast = parse_init_segment_with_options(
            &data,
            ParseOptions {
                include_resolution: false,
            },
        );
        assert!(fast.video_resolution.is_none());

        let full = parse_init_segment_with_options(
            &data,
            ParseOptions {
                include_resolution: true,
            },
        );
        assert!(full.video_resolution.is_some());

        let hvcc = h265::HEVCDecoderConfigurationRecord::demux(&mut std::io::Cursor::new(
            hvcc_payload.clone(),
        ))
        .unwrap();
        let sps_array = hvcc
            .arrays
            .iter()
            .find(|a| a.nal_unit_type == h265::NALUnitType::SpsNut)
            .unwrap();
        let sps =
            h265::SpsNALUnit::parse(std::io::Cursor::new(sps_array.nalus[0].as_ref())).unwrap();
        assert_eq!(
            full.video_resolution.unwrap(),
            Resolution::new(
                sps.rbsp.cropped_width() as u32,
                sps.rbsp.cropped_height() as u32
            )
        );
    }
}
