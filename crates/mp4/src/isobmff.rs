//! Minimal ISOBMFF (ISO Base Media File Format) box parsing for fMP4 init segments.
//!
//! This module provides just enough parsing to detect codec types from fMP4
//! initialization segments used in HLS/CMAF delivery. It walks the box tree
//! to find sample entries in the `stsd` box and identifies codecs by FourCC.

use aac::AudioSpecificConfig;
use bytes::Bytes;
use codecs::{VideoCodec, VideoConfig};
use media_types::{AudioCodecInfo, ColourInfo, VideoCodecInfo};
use tracing::debug;

use crate::box_utils::{box_at, find_first_box_payload};
use crate::{Resolution, Rotation, SampleAspectRatio};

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

/// Options for parsing and profiling fMP4 init segments.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParseOptions {
    /// If `true`, attempt to parse codec configuration data to populate
    /// [`InitSegmentInfo::video_resolution`], and the sample aspect ratio and
    /// colours that no box of their own gives.
    pub include_resolution: bool,
}

/// Result of parsing an fMP4 init segment for codec information.
#[derive(Debug, Clone, Default)]
pub struct InitSegmentInfo {
    /// Codec of the first video sample entry with a known one.
    pub video_codec: Option<VideoCodec>,
    /// Decoder configuration record in the `avcC`, `hvcC`, `vvcC` or `av1C`
    /// box of that sample entry.
    pub video_config_data: Option<Bytes>,
    /// Best-effort video resolution extracted from codec configuration (falling
    /// back to `VisualSampleEntry` width/height), if available.
    pub video_resolution: Option<Resolution>,
    /// Sample aspect ratio extracted from `pasp` or codec VUI parameters, if available.
    pub video_sar: Option<SampleAspectRatio>,
    /// Colour properties from the `colr` box or else the codec configuration,
    /// if available.
    pub video_colour: Option<ColourInfo>,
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
        let config = info
            .video_codec
            .zip(info.video_config_data.as_deref())
            .and_then(|(codec, record)| VideoConfig::parse(codec, record).ok());
        let codec_geom = config.and_then(|config| config.geometry);
        info.video_resolution = codec_geom
            .map(|geometry| geometry.coded)
            .or(info.sample_entry_resolution);
        info.video_sar = info
            .pasp_sar
            .or(codec_geom.and_then(|geometry| geometry.sar));
        // ISO/IEC 14496-12 §12.1.5: the box overrides the bitstream.
        info.video_colour = info
            .video_colour
            .or(config.and_then(|config| config.colour));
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
    let had_video_before = info.video_codec.is_some();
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
        && info.video_codec.is_some()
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
            fourcc if let Some(codec) = video_codec(fourcc) => {
                if info.video_codec.is_none() {
                    let entry = VisualSampleEntry::parse(data, parsed.body_start, parsed.body_end);
                    info.video_codec = Some(codec);
                    info.video_config_data = entry
                        .config
                        .filter(|(config_codec, _)| *config_codec == codec)
                        .map(|(_, record)| record);
                    info.sample_entry_resolution = entry.size;
                    info.pasp_sar = entry.sar;
                    info.video_colour = entry.colour;
                }
            }
            b"mp4a" => {
                info.audio_codec = Some("AAC");
                parse_audio_sample_entry(data, parsed.body_start, parsed.body_end, *b"esds", info);
                if let Some(esds) = info.audio_config_data.clone()
                    && let Some(asc) = extract_asc_from_esds(&esds)
                {
                    if let Ok(config) = AudioSpecificConfig::parse(&asc) {
                        info.audio_sample_rate = Some(config.sampling_frequency);
                        info.audio_channels = config.channels().or(info.audio_channels);
                    }
                    info.audio_config_data = Some(asc);
                }
            }
            b"ac-3" => {
                info.audio_codec = Some("AC3");
                parse_audio_sample_entry(data, parsed.body_start, parsed.body_end, *b"dac3", info);
            }
            b"ec-3" => {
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

/// The codec of a video sample entry (ISO/IEC 14496-15, AV1-ISOBMFF 2.2), which
/// the Dolby Vision entries share with the ones they are derived from.
fn video_codec(sample_entry: &[u8; 4]) -> Option<VideoCodec> {
    match sample_entry {
        b"avc1" | b"avc2" | b"avc3" | b"avc4" | b"dva1" | b"dvav" => Some(VideoCodec::H264),
        b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" => Some(VideoCodec::H265),
        b"vvc1" | b"vvi1" => Some(VideoCodec::H266),
        b"av01" | b"dav1" => Some(VideoCodec::Av1),
        _ => None,
    }
}

/// The parts of a `VisualSampleEntry` (ISO/IEC 14496-12 §12.1.3) that describe
/// the picture.
#[derive(Default)]
struct VisualSampleEntry {
    size: Option<Resolution>,
    /// From the `pasp` box.
    sar: Option<SampleAspectRatio>,
    /// From a `colr` box.
    colour: Option<ColourInfo>,
    /// The first decoder configuration record, with the codec its box is for.
    config: Option<(VideoCodec, Bytes)>,
}

impl VisualSampleEntry {
    /// Reads the body of a sample entry in `[start..end)`. What a short entry
    /// leaves out is `None`.
    fn parse(data: &Bytes, start: usize, end: usize) -> Self {
        let mut entry = Self::default();
        let Some(&[w0, w1, h0, h1]) = data
            .get(start..end)
            .and_then(|body| body.get(24..28)?.as_array())
        else {
            return entry;
        };
        let width = u32::from(u16::from_be_bytes([w0, w1]));
        let height = u32::from(u16::from_be_bytes([h0, h1]));
        entry.size = (width > 0 && height > 0).then(|| Resolution::new(width, height));

        let mut offset = start + VISUAL_SAMPLE_ENTRY_HEADER;
        while let Some(child) = box_at(data, offset, end) {
            let codec = match &child.fourcc {
                b"avcC" => Some(VideoCodec::H264),
                b"hvcC" => Some(VideoCodec::H265),
                b"vvcC" => Some(VideoCodec::H266),
                b"av1C" => Some(VideoCodec::Av1),
                _ => None,
            };
            if let Some(codec) = codec
                && entry.config.is_none()
            {
                // `vvcC` is a FullBox, so its version and flags come first.
                let skipped = if codec == VideoCodec::H266 { 4 } else { 0 };
                let body = child.body_start..child.body_end;
                if skipped <= body.len() {
                    let record = data.slice(body.start + skipped..body.end);
                    entry.config = Some((codec, record));
                }
            } else if child.fourcc == *b"pasp" && entry.sar.is_none() {
                entry.sar = parse_pasp_box(&data[child.body_start..child.body_end]);
            } else if child.fourcc == *b"colr" && entry.colour.is_none() {
                entry.colour = parse_colr_box(&data[child.body_start..child.body_end]);
            }
            offset = child.end;
        }
        entry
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
    /// Raw video codec configuration bytes, if present: the decoder
    /// configuration record of [`Self::video_codec`].
    pub fn video_config_bytes(&self) -> Option<&[u8]> {
        self.video_config_data.as_deref()
    }

    /// Raw audio codec configuration bytes (`AudioSpecificConfig` / `dac3` /
    /// `dec3` / `dOps`), if present.
    pub fn audio_config_bytes(&self) -> Option<&[u8]> {
        self.audio_config_data.as_deref()
    }

    /// Build a [`VideoCodecInfo`] snapshot from this parsed init segment.
    ///
    /// Uses the names of [`VideoCodec::name`], as `flv-fix` does. Callers supply
    /// the CRC32 `signature` of [`Self::video_config_bytes`].
    pub fn video_codec_info(&self, signature: u32) -> Option<VideoCodecInfo> {
        let codec = self.video_codec?;
        let config = self
            .video_config_bytes()
            .and_then(|record| VideoConfig::parse(codec, record).ok());
        let resolution = self.video_resolution.or(self.sample_entry_resolution);
        Some(VideoCodecInfo {
            codec: codec.name().to_string(),
            profile: config.and_then(|config| config.profile),
            level: config.and_then(|config| config.level),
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

/// Parse the `nclx` form of a `colr` box (ISO/IEC 14496-12 §12.1.5). The other
/// forms hold an ICC profile.
fn parse_colr_box(payload: &[u8]) -> Option<ColourInfo> {
    let &[b'n', b'c', b'l', b'x', p0, p1, t0, t1, m0, m1, range, ..] = payload else {
        return None;
    };
    let code_point = |bytes| u8::try_from(u16::from_be_bytes(bytes)).ok();
    Some(ColourInfo {
        primaries: code_point([p0, p1])?,
        transfer: code_point([t0, t1])?,
        matrix: code_point([m0, m1])?,
        full_range: range & 0x80 != 0,
    })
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

        let is_known_video = video_codec(&parsed.fourcc).is_some()
            || matches!(&parsed.fourcc, b"vp08" | b"vp09" | b"mp4v" | b"encv");
        let is_still_image = matches!(&parsed.fourcc, b"jpeg" | b"png " | b"mjp2");

        let body_len = parsed.body_end.saturating_sub(parsed.body_start);
        if (is_known_video && body_len >= 28)
            || (assume_video_track && body_len >= VISUAL_SAMPLE_ENTRY_HEADER)
        {
            let entry = VisualSampleEntry::parse(data, parsed.body_start, parsed.body_end);
            let codec_geom = entry
                .config
                .and_then(|(codec, record)| VideoConfig::parse(codec, &record).ok()?.geometry);
            let coded = codec_geom.map(|geometry| geometry.coded).or(entry.size);
            let sar = entry.sar.or(codec_geom.and_then(|geometry| geometry.sar));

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
        assert_eq!(h264.video_codec, Some(VideoCodec::H264));
        assert_eq!(h264.video_resolution, Some(Resolution::new(112, 64)));

        let h265 = parse_init_segment_with_options(&fixture!("init/hevc-96x48.mp4"), options);
        assert_eq!(h265.video_codec, Some(VideoCodec::H265));
        assert_eq!(h265.video_resolution, Some(Resolution::new(96, 48)));

        let av1 = parse_init_segment_with_options(&fixture!("init/av1-80x64.mp4"), options);
        assert_eq!(av1.video_codec, Some(VideoCodec::Av1));
        assert_eq!(av1.video_resolution, Some(Resolution::new(80, 64)));

        let aac = parse_init_segment(&fixture!("init/aac-mono.mp4"));
        assert_eq!(aac.video_codec, None);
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

    /// A `moov` box with one track that has these sample entries.
    fn make_moov(sample_entries: &[Vec<u8>]) -> Bytes {
        let mut content = (sample_entries.len() as u32).to_be_bytes().to_vec();
        content.extend(sample_entries.concat());
        let mut moov = make_box(b"stsd", &make_fullbox_body(&content));
        for container in [b"stbl", b"minf", b"mdia", b"trak", b"moov"] {
            moov = make_box(container, &moov);
        }
        moov.into()
    }

    const AVCC: &[u8] = b"\x01d\0\x1f\xff\xe1\0\x19\x67\x64\x00\x1F\xAC\xD9\x41\xE0\x6D\xF9\xE6\xA0\x20\x20\x28\x00\x00\x03\x00\x08\x00\x00\x03\x01\xE0\x01\0\x06h\xeb\xe3\xcb\"\xc0\xfd\xf8\xf8\0";
    const HVCC: &[u8] = b"\x01\x01@\0\0\0\x90\0\0\0\0\0\x99\xf0\0\xfc\xfd\xf8\xf8\0\0\x0f\x03 \0\x01\0\x18@\x01\x0c\x01\xff\xff\x01@\0\0\x03\0\x90\0\0\x03\0\0\x03\0\x99\x95@\x90!\0\x01\0=B\x01\x01\x01@\0\0\x03\0\x90\0\0\x03\0\0\x03\0\x99\xa0\x01@ \x05\xa1e\x95R\x90\x84d_\xf8\xc0Z\x80\x80\x80\x82\0\0\x03\0\x02\0\0\x03\x01 \xc0\x0b\xbc\xa2\0\x02bX\0\x011-\x08\"\0\x01\0\x07D\x01\xc0\x93|\x0c\xc9";
    /// Version and flags, then a record without profile information.
    const VVCC: &[u8] = b"\0\0\0\0\xfe\x01\x0f\0\x01\0\x28\x00\x79\x00\x75\x43\x53\xa0\x00\x00\x03\x00\x16\x96\x96\x96\x96\x81\xa0\xa0\x33\x43\x02\x12\x34\x56\x78\x9a\xbc\xde\xf0\xc0\x03\xc0\x40\x04\x40\xc4\x84\x4a\x36";

    #[test]
    fn configuration_records_give_the_resolution_when_asked() {
        for (name, config_name, payload, record, resolution) in [
            (b"avc1", b"avcC", AVCC, AVCC, Resolution::new(480, 852)),
            (b"hvc1", b"hvcC", HVCC, HVCC, Resolution::new(2560, 1440)),
            (b"dvh1", b"hvcC", HVCC, HVCC, Resolution::new(2560, 1440)),
            (
                b"vvc1",
                b"vvcC",
                VVCC,
                &VVCC[4..],
                Resolution::new(3792, 2160),
            ),
        ] {
            let entry = make_visual_sample_entry(name, &make_box(config_name, payload));
            let data = make_moov(&[entry]);
            let fast = parse_init_segment(&data);
            assert_eq!(fast.video_resolution, None);
            assert_eq!(fast.video_config_bytes(), Some(record));

            let options = ParseOptions {
                include_resolution: true,
            };
            let full = parse_init_segment_with_options(&data, options);
            assert_eq!(full.video_resolution, Some(resolution));
            let info = full.video_codec_info(0).unwrap();
            assert_eq!(
                (info.width, info.height),
                (Some(resolution.width), Some(resolution.height))
            );
        }
    }

    #[test]
    fn a_colr_box_overrides_the_colours_of_the_codec_configuration() {
        let colour = |children: &[Vec<u8>], include_resolution| {
            let children = [&[make_box(b"avcC", AVCC)], children].concat().concat();
            let data = make_moov(&[make_visual_sample_entry(b"avc1", &children)]);
            parse_init_segment_with_options(&data, ParseOptions { include_resolution }).video_colour
        };
        let bt709 = ColourInfo {
            primaries: 1,
            transfer: 1,
            matrix: 1,
            full_range: false,
        };
        let pq = ColourInfo {
            primaries: 9,
            transfer: 16,
            matrix: 9,
            full_range: true,
        };
        let icc = make_box(b"colr", b"profICC profile");
        let nclx = make_box(b"colr", b"nclx\0\x09\0\x10\0\x09\x80");
        assert_eq!(colour(&[], false), None);
        assert_eq!(colour(&[], true), Some(bt709));
        assert_eq!(colour(std::slice::from_ref(&icc), true), Some(bt709));
        for include_resolution in [false, true] {
            let found = colour(&[icc.clone(), nclx.clone()], include_resolution);
            assert_eq!(found, Some(pq));
        }
    }

    #[test]
    fn the_first_video_sample_entry_describes_the_segment() {
        let data = make_moov(&[
            make_visual_sample_entry(b"hvc1", &make_box(b"hvcC", HVCC)),
            make_visual_sample_entry(b"avc1", &make_box(b"avcC", AVCC)),
        ]);
        let info = parse_init_segment(&data);
        assert_eq!(info.video_codec, Some(VideoCodec::H265));
        assert_eq!(info.video_config_bytes(), Some(HVCC));
    }
}
