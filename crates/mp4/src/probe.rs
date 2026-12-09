//! Bounded, seek-based ISOBMFF (MP4 / M4V / MOV / fMP4) video geometry probe.
//!
//! Walks only the box hierarchy required to locate the video track's `tkhd`,
//! `mdia/hdlr`, and `mdia/minf/stbl/stsd` boxes, using [`Seek`] to skip over
//! `mdat` and large sample tables (`stsz`, `stco`, `stts`, etc.). This keeps
//! peak memory tiny and probes multi-gigabyte faststart and non-faststart
//! (`moov`-at-EOF) files in a handful of syscalls.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use bytes::Bytes;

use crate::isobmff::{
    TkhdGeometry, VisualStsdGeometry, parse_tkhd_geometry, parse_visual_stsd_geometry,
};
use crate::{Rotation, VideoGeometry};

/// Hard ceiling on total box header steps across the entire file to prevent
/// adversarial inputs with millions of tiny boxes from stalling the probe.
const MAX_BOX_STEPS: usize = 4096;
/// Maximum bytes read for small metadata boxes (`tkhd`, `hdlr`).
const MAX_SMALL_BOX_BYTES: usize = 512;
/// Maximum bytes read for an `stsd` sample-description table.
const MAX_STSD_BYTES: usize = 1024 * 1024;

/// Top-level ISOBMFF box FourCCs recognized at offset 0 of a valid MP4/MOV/fMP4 stream.
const TOP_LEVEL_FOURCCS: &[[u8; 4]] = &[
    *b"ftyp", *b"moov", *b"mdat", *b"free", *b"skip", *b"wide", *b"styp", *b"pdin", *b"meta",
    *b"moof", *b"sidx", *b"prft", *b"emsg", *b"edts", *b"uuid", *b"pnot",
];

#[derive(Debug, Clone, Copy)]
struct StreamBox {
    fourcc: [u8; 4],
    body_start: u64,
    end: u64,
}

struct BoxBudget {
    remaining: usize,
}

impl BoxBudget {
    fn new() -> Self {
        Self {
            remaining: MAX_BOX_STEPS,
        }
    }

    fn take(&mut self) -> bool {
        if self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }
}

/// Checks whether the opening bytes of a file look like an ISOBMFF top-level box.
pub fn looks_like_isobmff_header(prefix: &[u8]) -> bool {
    if prefix.len() < 8 {
        return false;
    }
    let size = u32::from_be_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]);
    let fourcc = [prefix[4], prefix[5], prefix[6], prefix[7]];
    if !TOP_LEVEL_FOURCCS.contains(&fourcc) {
        return false;
    }
    // size == 0 (to EOF), size == 1 (64-bit largesize), or size >= 8.
    size == 0 || size == 1 || size >= 8
}

/// Probes an MP4 / MOV / M4V / fMP4 file on disk for its primary video track's
/// display geometry (coded resolution, SAR from `pasp` or SPS VUI, and `tkhd`
/// rotation).
///
/// Returns `Ok(None)` when the file is not an ISOBMFF stream or contains no
/// recognizable video track, and `Err` on I/O errors opening or reading `path`.
pub fn probe_video_geometry(path: &Path) -> io::Result<Option<VideoGeometry>> {
    let mut file = File::open(path)?;
    probe_video_geometry_from_reader(&mut file)
}

/// Probes an in-memory ISOBMFF buffer (for example an fMP4 initialization
/// segment) for its primary video track's display geometry.
pub fn probe_video_geometry_from_bytes(data: &Bytes) -> Option<VideoGeometry> {
    let mut cursor = io::Cursor::new(data.as_ref());
    probe_video_geometry_from_reader(&mut cursor).ok().flatten()
}

/// Probes any seekable stream for its primary video track's display geometry.
///
/// Seeks past `mdat` and sample tables without reading them, handling both
/// faststart (`moov` at head) and non-faststart (`moov` at tail) MP4/MOV files.
pub fn probe_video_geometry_from_reader<R: Read + Seek>(
    reader: &mut R,
) -> io::Result<Option<VideoGeometry>> {
    let file_len = reader.seek(SeekFrom::End(0))?;
    if file_len < 8 {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(0))?;

    let mut prefix = [0u8; 8];
    reader.read_exact(&mut prefix)?;
    if !looks_like_isobmff_header(&prefix) {
        return Ok(None);
    }

    let mut budget = BoxBudget::new();
    let mut offset = 0u64;
    while offset < file_len {
        let Some(top) = read_box_header_at(reader, offset, file_len, true, &mut budget)? else {
            break;
        };
        if top.fourcc == *b"moov" {
            return probe_moov(reader, top.body_start, top.end, &mut budget);
        }
        offset = top.end;
    }

    Ok(None)
}

fn read_box_header_at<R: Read + Seek>(
    reader: &mut R,
    offset: u64,
    parent_end: u64,
    allow_open_ended: bool,
    budget: &mut BoxBudget,
) -> io::Result<Option<StreamBox>> {
    if !budget.take() || parent_end.saturating_sub(offset) < 8 {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(offset))?;
    let mut hdr = [0u8; 8];
    reader.read_exact(&mut hdr)?;

    let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let fourcc = [hdr[4], hdr[5], hdr[6], hdr[7]];

    let (box_size, mut header_size) = match size32 {
        0 => {
            if !allow_open_ended {
                return Ok(None);
            }
            (parent_end - offset, 8u64)
        }
        1 => {
            if parent_end.saturating_sub(offset) < 16 {
                return Ok(None);
            }
            let mut ext = [0u8; 8];
            reader.read_exact(&mut ext)?;
            (u64::from_be_bytes(ext), 16u64)
        }
        n => (u64::from(n), 8u64),
    };

    if fourcc == *b"uuid" {
        header_size = header_size.saturating_add(16);
    }
    if box_size < header_size {
        return Ok(None);
    }
    let Some(end) = offset.checked_add(box_size) else {
        return Ok(None);
    };
    if end > parent_end {
        return Ok(None);
    }

    Ok(Some(StreamBox {
        fourcc,
        body_start: offset + header_size,
        end,
    }))
}

fn read_bounded_body<R: Read + Seek>(
    reader: &mut R,
    body_start: u64,
    body_end: u64,
    max_bytes: usize,
) -> io::Result<Option<Bytes>> {
    let len_u64 = body_end.saturating_sub(body_start);
    let Ok(len) = usize::try_from(len_u64) else {
        return Ok(None);
    };
    if len > max_bytes {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(body_start))?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(Some(Bytes::from(buf)))
}

struct TrackProbeResult {
    geometry: VideoGeometry,
    primary: bool,
}

fn probe_moov<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    end: u64,
    budget: &mut BoxBudget,
) -> io::Result<Option<VideoGeometry>> {
    let mut fallback: Option<VideoGeometry> = None;
    let mut offset = start;

    while offset < end {
        let Some(child) = read_box_header_at(reader, offset, end, false, budget)? else {
            break;
        };
        if child.fourcc == *b"trak"
            && let Some(track) = probe_trak(reader, child.body_start, child.end, budget)?
        {
            if track.primary {
                return Ok(Some(track.geometry));
            }
            if fallback.is_none() {
                fallback = Some(track.geometry);
            }
        }
        offset = child.end;
    }

    Ok(fallback)
}

fn probe_trak<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    end: u64,
    budget: &mut BoxBudget,
) -> io::Result<Option<TrackProbeResult>> {
    let mut tkhd: Option<TkhdGeometry> = None;
    let mut mdia_range: Option<(u64, u64)> = None;
    let mut offset = start;

    while offset < end {
        let Some(child) = read_box_header_at(reader, offset, end, false, budget)? else {
            break;
        };
        match &child.fourcc {
            b"tkhd" => {
                if let Some(body) =
                    read_bounded_body(reader, child.body_start, child.end, MAX_SMALL_BOX_BYTES)?
                {
                    tkhd = parse_tkhd_geometry(&body);
                }
            }
            b"mdia" => {
                mdia_range = Some((child.body_start, child.end));
            }
            _ => {}
        }
        offset = child.end;
    }

    let Some((mdia_start, mdia_end)) = mdia_range else {
        return Ok(None);
    };

    let Some(stsd_geom) = probe_mdia(reader, mdia_start, mdia_end, budget)? else {
        return Ok(None);
    };

    let rotation = tkhd.map_or(Rotation::Deg0, |t| t.rotation);
    let enabled = tkhd.is_none_or(|t| t.enabled);
    let coded = stsd_geom
        .coded
        .or_else(|| tkhd.and_then(|t| t.display_size));
    let Some(coded) = coded else {
        return Ok(None);
    };
    if coded.width == 0 || coded.height == 0 {
        return Ok(None);
    }

    let geometry = VideoGeometry::new(coded.width, coded.height)
        .with_sar(stsd_geom.sar)
        .with_rotation(rotation);
    let primary = enabled && !stsd_geom.is_still_image;

    Ok(Some(TrackProbeResult { geometry, primary }))
}

fn probe_mdia<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    end: u64,
    budget: &mut BoxBudget,
) -> io::Result<Option<VisualStsdGeometry>> {
    let mut handler_type: Option<[u8; 4]> = None;
    let mut minf_range: Option<(u64, u64)> = None;
    let mut offset = start;

    while offset < end {
        let Some(child) = read_box_header_at(reader, offset, end, false, budget)? else {
            break;
        };
        match &child.fourcc {
            b"hdlr" => {
                // ISO/IEC 14496-12 §8.4.3: 4 fullbox + 4 pre_defined + 4 handler_type.
                if child.end.saturating_sub(child.body_start) >= 12 {
                    reader.seek(SeekFrom::Start(child.body_start + 8))?;
                    let mut h = [0u8; 4];
                    reader.read_exact(&mut h)?;
                    if h != *b"vide" {
                        return Ok(None);
                    }
                    handler_type = Some(h);
                }
            }
            b"minf" => {
                minf_range = Some((child.body_start, child.end));
            }
            _ => {}
        }
        offset = child.end;
    }

    let Some((minf_start, minf_end)) = minf_range else {
        return Ok(None);
    };
    let assume_video_track = handler_type == Some(*b"vide");
    probe_minf(reader, minf_start, minf_end, assume_video_track, budget)
}

fn probe_minf<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    end: u64,
    assume_video_track: bool,
    budget: &mut BoxBudget,
) -> io::Result<Option<VisualStsdGeometry>> {
    let mut offset = start;
    while offset < end {
        let Some(child) = read_box_header_at(reader, offset, end, false, budget)? else {
            break;
        };
        if child.fourcc == *b"stbl" {
            return probe_stbl(
                reader,
                child.body_start,
                child.end,
                assume_video_track,
                budget,
            );
        }
        offset = child.end;
    }
    Ok(None)
}

fn probe_stbl<R: Read + Seek>(
    reader: &mut R,
    start: u64,
    end: u64,
    assume_video_track: bool,
    budget: &mut BoxBudget,
) -> io::Result<Option<VisualStsdGeometry>> {
    let mut offset = start;
    while offset < end {
        let Some(child) = read_box_header_at(reader, offset, end, false, budget)? else {
            break;
        };
        if child.fourcc == *b"stsd" {
            let Some(body) =
                read_bounded_body(reader, child.body_start, child.end, MAX_STSD_BYTES)?
            else {
                return Ok(None);
            };
            return Ok(parse_visual_stsd_geometry(&body, assume_video_track));
        }
        offset = child.end;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{make_box, make_fullbox_body, make_visual_sample_entry};
    use crate::{Resolution, SampleAspectRatio};

    fn make_tkhd_v0(flags: u32, matrix: [i32; 9], width_px: u16, height_px: u16) -> Vec<u8> {
        let mut body = Vec::with_capacity(84);
        body.extend_from_slice(&(flags & 0x00ff_ffff).to_be_bytes());
        body.extend_from_slice(&[0u8; 36]); // creation..reserved before matrix
        for entry in matrix {
            body.extend_from_slice(&entry.to_be_bytes());
        }
        body.extend_from_slice(&(u32::from(width_px) << 16).to_be_bytes());
        body.extend_from_slice(&(u32::from(height_px) << 16).to_be_bytes());
        make_box(b"tkhd", &body)
    }

    fn make_hdlr(handler_type: &[u8; 4]) -> Vec<u8> {
        let mut body = vec![0u8; 24];
        body[8..12].copy_from_slice(handler_type);
        make_box(b"hdlr", &body)
    }

    fn make_visual_entry_with_size(
        fourcc: &[u8; 4],
        width: u16,
        height: u16,
        children: &[u8],
    ) -> Vec<u8> {
        let mut entry = make_visual_sample_entry(fourcc, children);
        // Header (8) + VisualSampleEntry offset 24..28 = bytes 32..36.
        entry[32..34].copy_from_slice(&width.to_be_bytes());
        entry[34..36].copy_from_slice(&height.to_be_bytes());
        entry
    }

    fn make_trak(tkhd: &[u8], handler_type: &[u8; 4], sample_entry: &[u8]) -> Vec<u8> {
        let mut stsd_content = 1u32.to_be_bytes().to_vec();
        stsd_content.extend_from_slice(sample_entry);
        let stsd = make_box(b"stsd", &make_fullbox_body(&stsd_content));
        let stbl = make_box(b"stbl", &stsd);
        let minf = make_box(b"minf", &stbl);
        let mut mdia_body = make_hdlr(handler_type);
        mdia_body.extend_from_slice(&minf);
        let mdia = make_box(b"mdia", &mdia_body);
        let mut trak_body = tkhd.to_vec();
        trak_body.extend_from_slice(&mdia);
        make_box(b"trak", &trak_body)
    }

    #[test]
    fn probes_non_faststart_mp4_with_pasp_sar_and_tkhd_rotation() {
        let pasp = make_box(b"pasp", &[0, 0, 0, 4, 0, 0, 0, 3]); // 4:3 SAR
        let sample_entry = make_visual_entry_with_size(b"vp09", 1440, 1080, &pasp);
        // 90° clockwise rotation matrix [0, 1, 0, -1, 0, 0, 0, 0, 1] in 16.16 fixed-point.
        const ONE: i32 = 1 << 16;
        let tkhd_rot90 = make_tkhd_v0(1, [0, ONE, 0, -ONE, 0, 0, 0, 0, 1 << 30], 1920, 1080);
        let video_trak = make_trak(&tkhd_rot90, b"vide", &sample_entry);

        // Precede the video track with an audio track (rotated 0°) and a cover-art JPEG track.
        let identity = [ONE, 0, 0, 0, ONE, 0, 0, 0, 1 << 30];
        let audio_trak = make_trak(
            &make_tkhd_v0(1, identity, 0, 0),
            b"soun",
            &make_box(b"mp4a", &[0u8; 28]),
        );
        let cover_trak = make_trak(
            &make_tkhd_v0(1, identity, 600, 600),
            b"vide",
            &make_visual_entry_with_size(b"jpeg", 600, 600, &[]),
        );

        let mut moov_body = Vec::new();
        moov_body.extend_from_slice(&audio_trak);
        moov_body.extend_from_slice(&cover_trak);
        moov_body.extend_from_slice(&video_trak);
        let moov = make_box(b"moov", &moov_body);

        // Place a large `mdat` before `moov` (non-faststart layout).
        let mut mp4 = make_box(b"ftyp", b"isom\0\0\x02\0isommp41");
        mp4.extend_from_slice(&make_box(b"mdat", &vec![0u8; 64 * 1024]));
        mp4.extend_from_slice(&moov);

        let geom = probe_video_geometry_from_reader(&mut io::Cursor::new(mp4))
            .unwrap()
            .expect("should probe video track");
        assert_eq!(geom.coded, Resolution::new(1440, 1080));
        assert_eq!(geom.sar, SampleAspectRatio::new(4, 3));
        assert_eq!(geom.rotation, Rotation::Deg90);
        assert_eq!(geom.display_resolution(), Some(Resolution::new(1080, 1920)));
    }

    #[test]
    fn non_isobmff_bytes_return_none_without_error() {
        let bogus = b"\x1A\x45\xDF\xA3matroska-header-bytes";
        assert_eq!(
            probe_video_geometry_from_reader(&mut io::Cursor::new(bogus)).unwrap(),
            None
        );
    }
}
