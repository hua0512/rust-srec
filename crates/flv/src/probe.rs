//! Bounded O(1) FLV video geometry probe.
//!
//! Reads only the FLV file header and a bounded prefix of opening tags,
//! stopping as soon as the first video sequence header (AVC / HEVC / Enhanced
//! RTMP AV1, including H.264/H.265 VUI SAR) is parsed, with fallback to
//! `onMetaData` `width`/`height` when no codec sequence header appears within
//! the probe window. Audio tags and coded video frame payloads are skipped
//! without heap allocation.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

use amf0::Amf0Value;
use bytes::Bytes;
use media_types::VideoGeometry;

use crate::framing;
use crate::header::FlvHeader;
use crate::script::ScriptData;
use crate::tag::{FlvTag, FlvTagType};
use crate::video::{EnhancedPacketType, VideoCodecId};

const PROBE_BUF_CAPACITY: usize = 64 * 1024;
const MAX_PROBE_TAGS: usize = 256;
const MAX_PROBE_BYTES: usize = 4 * 1024 * 1024;
const MAX_CANDIDATE_TAG_BYTES: usize = 256 * 1024;

/// Checks whether the opening bytes look like an FLV v1 header (`"FLV\x01"`).
pub fn looks_like_flv_header(prefix: &[u8]) -> bool {
    prefix.len() >= 4 && &prefix[0..3] == b"FLV" && prefix[3] == 1
}

/// Probes an FLV file on disk for its video geometry in bounded O(1) I/O.
///
/// Prefers codec sequence-header geometry (coded cropped dimensions plus VUI
/// SAR for AVC/HEVC, or AV1 sequence header OBU dimensions) and falls back to
/// `onMetaData` `width`/`height` if no sequence header is present.
///
/// Returns `Ok(None)` when the file is not an FLV stream or contains no video
/// dimension metadata, and `Err` on I/O errors opening or reading `path`.
pub fn probe_video_geometry(path: &Path) -> io::Result<Option<VideoGeometry>> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(PROBE_BUF_CAPACITY, file);
    probe_video_geometry_from_reader(&mut reader)
}

/// Probes an FLV byte stream for its video geometry in bounded I/O.
pub fn probe_video_geometry_from_reader<R: Read>(
    reader: &mut R,
) -> io::Result<Option<VideoGeometry>> {
    match FlvHeader::parse(reader) {
        Ok(_) => {}
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
            ) =>
        {
            return Ok(None);
        }
        Err(err) => return Err(err),
    }

    let mut metadata_fallback: Option<VideoGeometry> = None;
    let mut bytes_scanned = 0usize;

    for _ in 0..MAX_PROBE_TAGS {
        if bytes_scanned >= MAX_PROBE_BYTES {
            break;
        }

        let mut prev_tag = [0u8; framing::PREV_TAG_SIZE_FIELD_SIZE];
        if !read_exact_or_eof(reader, &mut prev_tag)? {
            break;
        }

        let mut hdr_bytes = [0u8; framing::TAG_HEADER_SIZE];
        if !read_exact_or_eof(reader, &mut hdr_bytes)? {
            break;
        }

        let Ok(header) = framing::parse_tag_header_bytes(hdr_bytes) else {
            break;
        };
        let data_size = header.data_size as usize;
        bytes_scanned = bytes_scanned.saturating_add(
            framing::PREV_TAG_SIZE_FIELD_SIZE + framing::TAG_HEADER_SIZE + data_size,
        );

        match header.tag_type {
            FlvTagType::Video
                if !header.is_filtered && (5..=MAX_CANDIDATE_TAG_BYTES).contains(&data_size) =>
            {
                let mut lead = [0u8; 2];
                if !read_exact_or_eof(reader, &mut lead)? {
                    break;
                }
                let remaining = data_size - lead.len();
                if is_sequence_header_candidate(lead) {
                    let mut payload = vec![0u8; data_size];
                    payload[..2].copy_from_slice(&lead);
                    if !read_exact_or_eof(reader, &mut payload[2..])? {
                        break;
                    }
                    let tag = FlvTag::new(
                        header.timestamp_ms,
                        header.stream_id,
                        header.tag_type,
                        header.is_filtered,
                        Bytes::from(payload),
                    );
                    if let Some(geom) = tag.video_geometry() {
                        return Ok(Some(geom));
                    }
                } else if !discard_exact(reader, remaining)? {
                    break;
                }
            }
            FlvTagType::ScriptData
                if !header.is_filtered
                    && metadata_fallback.is_none()
                    && (1..=MAX_CANDIDATE_TAG_BYTES).contains(&data_size) =>
            {
                let mut payload = vec![0u8; data_size];
                if !read_exact_or_eof(reader, &mut payload)? {
                    break;
                }
                if let Some(geom) = parse_metadata_geometry(Bytes::from(payload)) {
                    metadata_fallback = Some(geom);
                }
            }
            _ => {
                if !discard_exact(reader, data_size)? {
                    break;
                }
            }
        }
    }

    Ok(metadata_fallback)
}

/// Fast pre-check on the opening two bytes of an FLV video tag payload so
/// audio tags and coded video frames are skipped without heap allocation.
fn is_sequence_header_candidate(lead: [u8; 2]) -> bool {
    let is_enhanced = (lead[0] & 0x80) != 0;
    if is_enhanced {
        matches!(
            EnhancedPacketType(lead[0] & 0x0F),
            EnhancedPacketType::SEQUENCE_START
                | EnhancedPacketType::MPEG2_SEQUENCE_START
                | EnhancedPacketType::MULTITRACK
                | EnhancedPacketType::MOD_EX
        )
    } else {
        let codec_id = lead[0] & 0x0F;
        (codec_id == VideoCodecId::Avc as u8 || codec_id == VideoCodecId::LegacyHevc as u8)
            && lead[1] == 0
    }
}

fn parse_metadata_geometry(payload: Bytes) -> Option<VideoGeometry> {
    let mut cursor = io::Cursor::new(payload);
    let script = ScriptData::demux(&mut cursor).ok()?;
    if script.name != "onMetaData" {
        return None;
    }

    for value in &script.data {
        let entries = match value {
            Amf0Value::Object(entries) | Amf0Value::EcmaArray(entries) => entries.as_ref(),
            _ => continue,
        };
        let mut width: Option<u32> = None;
        let mut height: Option<u32> = None;
        for (key, val) in entries {
            let Amf0Value::Number(num) = val else {
                continue;
            };
            if !num.is_finite() || *num < 1.0 || *num > f64::from(u32::MAX) {
                continue;
            }
            let rounded = num.round() as u32;
            match key.as_ref() {
                "width" => width = Some(rounded),
                "height" => height = Some(rounded),
                _ => {}
            }
        }
        if let (Some(w), Some(h)) = (width, height)
            && w > 0
            && h > 0
        {
            return Some(VideoGeometry::new(w, h));
        }
    }
    None
}

/// Reads exactly `buf.len()` bytes, returning `Ok(false)` on clean/truncated EOF.
fn read_exact_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<bool> {
    let mut read_total = 0usize;
    while read_total < buf.len() {
        match reader.read(&mut buf[read_total..]) {
            Ok(0) => return Ok(false),
            Ok(n) => read_total += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

/// Skips `len` bytes without heap allocation, returning `Ok(false)` on EOF.
fn discard_exact<R: Read>(reader: &mut R, mut remaining: usize) -> io::Result<bool> {
    let mut scratch = [0u8; 8192];
    while remaining > 0 {
        let to_read = remaining.min(scratch.len());
        match reader.read(&mut scratch[..to_read]) {
            Ok(0) => return Ok(false),
            Ok(n) => remaining -= n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use amf0::Amf0Encoder;
    use media_types::{Resolution, SampleAspectRatio};

    use super::*;
    use crate::writer::FlvWriter;

    #[test]
    fn probes_h264_sequence_header_and_prefers_sps_over_stale_metadata() {
        // Stale onMetaData claims 1920x1080 while the real AVC SPS is 1280x720 (square SAR).
        let mut script_payload = Vec::new();
        Amf0Encoder::encode_string(&mut script_payload, "onMetaData").unwrap();
        Amf0Encoder::encode_object(
            &mut script_payload,
            &[
                (Cow::Borrowed("width"), Amf0Value::Number(1920.0)),
                (Cow::Borrowed("height"), Amf0Value::Number(1080.0)),
            ],
        )
        .unwrap();

        let avcc = b"\x01d\0\x1f\xff\xe1\0\x19\x67\x64\x00\x1F\xAC\xD9\x41\xE0\x6D\xF9\xE6\xA0\x20\x20\x28\x00\x00\x03\x00\x08\x00\x00\x03\x01\xE0\x01\0\x06h\xeb\xe3\xcb\"\xc0\xfd\xf8\xf8\0";
        let mut video_seq_hdr = vec![0x17, 0x00, 0x00, 0x00, 0x00]; // KeyFrame + AVC + SeqHdr + CTS 0
        video_seq_hdr.extend_from_slice(avcc);

        let mut cursor = io::Cursor::new(Vec::new());
        let mut writer = FlvWriter::new(&mut cursor).unwrap();
        writer.write_header(&FlvHeader::new(true, true)).unwrap();
        writer
            .write_tag(FlvTagType::ScriptData, &script_payload, 0)
            .unwrap();
        // Audio tag that should be skipped without blocking sequence-header discovery.
        writer
            .write_tag(FlvTagType::Audio, &[0xAF, 0x00, 0x12, 0x10], 0)
            .unwrap();
        writer
            .write_tag(FlvTagType::Video, &video_seq_hdr, 0)
            .unwrap();
        let flv_bytes = cursor.into_inner();

        let geom = probe_video_geometry_from_reader(&mut io::Cursor::new(flv_bytes))
            .unwrap()
            .expect("should parse AVC SPS from FLV");
        let expected_sps =
            h264::Sps::parse_with_emulation_prevention(io::Cursor::new(&avcc[8..8 + 25])).unwrap();
        assert_eq!(
            geom.coded,
            Resolution::new(expected_sps.width() as u32, expected_sps.height() as u32)
        );
        assert_eq!(
            geom.sar,
            expected_sps
                .sar()
                .and_then(|(n, d)| SampleAspectRatio::new(n, d))
        );
    }

    #[test]
    fn falls_back_to_on_metadata_when_no_sequence_header_present() {
        let mut script_payload = Vec::new();
        Amf0Encoder::encode_string(&mut script_payload, "onMetaData").unwrap();
        Amf0Encoder::encode_object(
            &mut script_payload,
            &[
                (Cow::Borrowed("width"), Amf0Value::Number(720.0)),
                (Cow::Borrowed("height"), Amf0Value::Number(1280.0)),
            ],
        )
        .unwrap();

        let mut cursor = io::Cursor::new(Vec::new());
        let mut writer = FlvWriter::new(&mut cursor).unwrap();
        writer.write_header(&FlvHeader::new(false, true)).unwrap();
        writer
            .write_tag(FlvTagType::ScriptData, &script_payload, 0)
            .unwrap();
        let flv_bytes = cursor.into_inner();

        let geom = probe_video_geometry_from_reader(&mut io::Cursor::new(flv_bytes))
            .unwrap()
            .expect("should fall back to onMetaData");
        assert_eq!(geom, VideoGeometry::new(720, 1280));
    }

    #[test]
    fn non_flv_bytes_return_none_without_error() {
        assert_eq!(
            probe_video_geometry_from_reader(&mut io::Cursor::new(b"\x00\x00\x00\x18ftypisom"))
                .unwrap(),
            None
        );
    }
}
