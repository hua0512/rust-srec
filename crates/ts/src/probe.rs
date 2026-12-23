//! MPEG-TS (188-byte TS, 192-byte M2TS/BDAV, 204-byte TS) video geometry probe.
//!
//! Provides both:
//! - [`StreamingVideoProbe`], an incremental per-packet detector suitable for
//!   streaming segment analysis (used by `hls` and file probing alike).
//! - [`probe_video_geometry_from_reader`], a bounded stream probe that stops as
//!   soon as PAT/PMT and the first H.264, H.265 or H.266 SPS NAL unit are
//!   decoded.

use std::cell::RefCell;
use std::io::{self, Read};

use bytes::BytesMut;
use h26x::{Error, Partial, nal_units};
use media_types::{ColourInfo, Resolution, VideoGeometry};
use memchr::memchr_iter;

use crate::{ContinuityMode, PesHeader, PmtRef, StreamType, TsPacketRef, TsParser};

/// Maximum bytes read when probing an MPEG-TS stream (enough to reach an IDR
/// keyframe SPS even in high-bitrate recordings).
const MAX_TS_PROBE_BYTES: usize = 8 * 1024 * 1024;
/// Read chunk size (64 KiB) used while streaming a file into `TsParser`.
const TS_PROBE_CHUNK_BYTES: usize = 64 * 1024;
/// Maximum initial offset searched for sync bytes (`0x47`) at stream start.
const MAX_INITIAL_SYNC_SEARCH: usize = 1024;

/// Checks whether the opening bytes contain a valid MPEG-TS / M2TS sync pattern
/// and returns `(start_offset, packet_size)` (`188`, `192`, or `204`).
pub fn detect_packet_stride(data: &[u8]) -> Option<(usize, usize)> {
    const FORMATS: [(usize, usize); 3] = [(188, 0), (192, 4), (204, 0)];

    let search_end = data.len().min(MAX_INITIAL_SYNC_SEARCH);
    for sync_pos in memchr_iter(0x47, &data[..search_end]) {
        for &(packet_size, sync_offset) in &FORMATS {
            if sync_pos < sync_offset {
                continue;
            }
            let start = sync_pos - sync_offset;
            if start + packet_size > data.len() {
                continue;
            }
            if start + packet_size * 3 <= data.len() {
                if data[sync_pos + packet_size] == 0x47 && data[sync_pos + packet_size * 2] == 0x47
                {
                    return Some((start, packet_size));
                }
            } else if start + packet_size * 2 <= data.len() {
                if data[sync_pos + packet_size] == 0x47 {
                    return Some((start, packet_size));
                }
            } else if start == 0 {
                return Some((0, packet_size));
            }
        }
    }
    None
}

/// Probes an MPEG-TS stream from any [`Read`] source for its video geometry.
pub fn probe_video_geometry_from_reader<R: Read>(
    reader: &mut R,
) -> io::Result<Option<VideoGeometry>> {
    let mut buf = BytesMut::with_capacity(TS_PROBE_CHUNK_BYTES);
    let mut scratch = [0u8; 16 * 1024];
    let mut total_read = 0usize;

    // Fill an initial window to detect TS/M2TS packet stride cleanly.
    while buf.len() < TS_PROBE_CHUNK_BYTES && total_read < MAX_TS_PROBE_BYTES {
        let to_read = (TS_PROBE_CHUNK_BYTES - buf.len())
            .min(MAX_TS_PROBE_BYTES - total_read)
            .min(scratch.len());
        match reader.read(&mut scratch[..to_read]) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&scratch[..n]);
                total_read += n;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }

    let Some((start, packet_size)) = detect_packet_stride(&buf) else {
        return Ok(None);
    };
    if start > 0 {
        let _ = buf.split_to(start);
    }

    let mut parser = TsParser::new().with_continuity_mode(ContinuityMode::Disabled);
    let probe = RefCell::new(StreamingVideoProbe::new());

    loop {
        let aligned_len = (buf.len() / packet_size) * packet_size;
        if aligned_len > 0 {
            let chunk = buf.split_to(aligned_len).freeze();
            let _ = parser.parse_packets(
                chunk,
                |_| Ok(()),
                |pmt: PmtRef| {
                    let mut p = probe.borrow_mut();
                    for stream in pmt.streams().flatten() {
                        p.add_video_stream(stream.elementary_pid, stream.stream_type);
                    }
                    Ok(())
                },
                Some(|packet: &TsPacketRef| {
                    probe.borrow_mut().push_packet(packet);
                    Ok(())
                }),
            );

            if probe.borrow().format().is_some() {
                return Ok(probe.into_inner().finish().map(|format| format.geometry));
            }
        }

        if total_read >= MAX_TS_PROBE_BYTES {
            break;
        }

        let mut got_bytes = false;
        while buf.len() < TS_PROBE_CHUNK_BYTES && total_read < MAX_TS_PROBE_BYTES {
            let to_read = (TS_PROBE_CHUNK_BYTES - buf.len())
                .min(MAX_TS_PROBE_BYTES - total_read)
                .min(scratch.len());
            match reader.read(&mut scratch[..to_read]) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&scratch[..n]);
                    total_read += n;
                    got_bytes = true;
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
        if !got_bytes {
            break;
        }
    }

    Ok(probe.into_inner().finish().map(|format| format.geometry))
}

/// What the SPS of a video stream says about its pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoFormat {
    /// Cropped picture size and sample aspect ratio.
    pub geometry: VideoGeometry,
    /// Colour properties, or `None` when the SPS does not have any. Those of
    /// H.266 are not read.
    pub colour: Option<ColourInfo>,
}

/// Incremental MPEG-TS video format detector.
///
/// Extracts the video dimensions, sample aspect ratio and colours from H.264,
/// H.265 and H.266 SPS NAL units found in MPEG-TS packets using two fast
/// strategies:
/// 1. Direct SIMD (`memchr`) scanning of individual TS packet payloads.
/// 2. Bounded PES reassembly across packet boundaries (stopping as soon as a
///    VCL slice NAL unit is reached, because SPS always precedes VCL slices).
#[derive(Debug, Default)]
pub struct StreamingVideoProbe {
    probes: Vec<VideoPidProbe>,
    format: Option<VideoFormat>,
}

#[derive(Debug)]
struct VideoPidProbe {
    pid: u16,
    stream_type: StreamType,
    current_pes: BytesMut,
    expected_pes_len: Option<usize>,
    pes_scan_offset: usize,
    in_pes: bool,
}

impl StreamingVideoProbe {
    const MAX_PES_PROBE_BYTES: usize = 256 * 1024;

    /// Create a new incremental video format probe.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a video elementary stream PID discovered from a PMT.
    pub fn add_video_stream(&mut self, pid: u16, stream_type: StreamType) {
        if !matches!(
            stream_type,
            StreamType::H264 | StreamType::H265 | StreamType::H266
        ) {
            return;
        }

        // A PMT update can reuse a PID for a different codec. Discard its
        // partial PES only on a codec change, preserving repeated declarations.
        if let Some(probe) = self.probes.iter_mut().find(|probe| probe.pid == pid) {
            if probe.stream_type != stream_type {
                probe.stream_type = stream_type;
                probe.reset_pes();
            }
            return;
        }

        self.probes.push(VideoPidProbe {
            pid,
            stream_type,
            current_pes: BytesMut::with_capacity(4096),
            expected_pes_len: None,
            pes_scan_offset: 0,
            in_pes: false,
        });
    }

    /// Inspect a single parsed TS packet.
    ///
    /// Becomes a fast no-op once the format has been resolved.
    pub fn push_packet(&mut self, packet: &TsPacketRef) {
        if self.format.is_some() {
            return;
        }

        let format = self
            .probes
            .iter_mut()
            .find(|probe| probe.pid == packet.pid)
            .and_then(|probe| probe.push_packet(packet));
        if format.is_some() {
            self.format = format;
        }
    }

    /// Returns the already-resolved video format without consuming buffered state.
    pub fn format(&self) -> Option<VideoFormat> {
        self.format
    }

    /// Flush any pending buffered PES prefix and return the resolved video format.
    pub fn finish(mut self) -> Option<VideoFormat> {
        if self.format.is_some() {
            return self.format;
        }

        self.probes.iter_mut().find_map(VideoPidProbe::finish)
    }

    /// Convenience helper returning only the coded cropped [`Resolution`].
    pub fn finish_resolution(self) -> Option<Resolution> {
        self.finish().map(|format| format.geometry.coded)
    }
}

impl VideoPidProbe {
    fn push_packet(&mut self, packet: &TsPacketRef) -> Option<VideoFormat> {
        let payload = packet.payload_slice()?;
        if let Some(format) = SpsScanner::scan_packet(payload, self.stream_type) {
            return Some(format);
        }

        if packet.payload_unit_start_indicator {
            let previous = self.finish();
            self.in_pes = true;
            self.expected_pes_len = Self::expected_pes_len(payload);
            self.append_payload(payload);
            if previous.is_some() {
                return previous;
            }
        } else if self.in_pes {
            self.append_payload(payload);
        }

        if self.in_pes {
            // SPS NAL units always precede VCL slice data within an access unit
            // (H.264 7.4.1.2.3, H.265 7.4.2.4.4, H.266 7.4.2.4.4). Once a VCL
            // start code or the probe byte cap is reached, inspect the prefix
            // collected so far and stop buffering the rest of this PES packet.
            if self.reached_vcl_slice()
                || self.current_pes.len() >= StreamingVideoProbe::MAX_PES_PROBE_BYTES
                || self
                    .expected_pes_len
                    .is_some_and(|expected| self.current_pes.len() >= expected)
            {
                return self.finish();
            }
        }

        None
    }

    fn reached_vcl_slice(&mut self) -> bool {
        let Ok(header) = PesHeader::parse(&self.current_pes) else {
            return false;
        };
        if header.payload_offset >= self.current_pes.len() {
            return false;
        }

        let scan_from = self.pes_scan_offset.max(header.payload_offset);
        if SpsScanner::contains_vcl_nalu(&self.current_pes[scan_from..], self.stream_type) {
            return true;
        }
        // Retain up to 5 trailing bytes so a 4-byte start code plus 2-byte HEVC
        // NAL unit header split across TS packets is examined on the next push.
        self.pes_scan_offset = self
            .current_pes
            .len()
            .saturating_sub(5)
            .max(header.payload_offset);
        false
    }

    fn append_payload(&mut self, payload: &[u8]) {
        let remaining =
            StreamingVideoProbe::MAX_PES_PROBE_BYTES.saturating_sub(self.current_pes.len());
        let copy_len = remaining.min(payload.len());
        self.current_pes.extend_from_slice(&payload[..copy_len]);
    }

    fn expected_pes_len(payload: &[u8]) -> Option<usize> {
        if payload.len() < 6 || payload[..3] != [0, 0, 1] {
            return None;
        }

        let packet_len = u16::from_be_bytes([payload[4], payload[5]]) as usize;
        (packet_len > 0).then_some(packet_len + 6)
    }

    fn finish(&mut self) -> Option<VideoFormat> {
        let format = (self.in_pes && self.current_pes.len() >= 9)
            .then(|| SpsScanner::try_parse_pes(&self.current_pes, self.stream_type))
            .flatten();
        self.reset_pes();
        format
    }

    fn reset_pes(&mut self) {
        self.current_pes.clear();
        self.expected_pes_len = None;
        self.pes_scan_offset = 0;
        self.in_pes = false;
    }
}

struct SpsScanner;

impl SpsScanner {
    /// The format in the first SPS of a packet's part of an elementary stream.
    /// One that ends inside the SPS does not count, because the rest may follow
    /// in the next packet.
    fn scan_packet(payload: &[u8], stream_type: StreamType) -> Option<VideoFormat> {
        Self::formats(payload, stream_type)
            .find(|format| format.error != Some(Error::UnexpectedEnd))
            .map(|format| format.value)
    }

    /// The format in the first SPS of an access unit, which keeps its size when
    /// the rest of it is damaged.
    fn scan_access_unit(data: &[u8], stream_type: StreamType) -> Option<VideoFormat> {
        Self::formats(data, stream_type)
            .next()
            .map(|format| format.value)
    }

    fn formats(data: &[u8], stream_type: StreamType) -> impl Iterator<Item = Partial<VideoFormat>> {
        nal_units(data).filter_map(move |nal| Self::format(nal, stream_type).ok())
    }

    /// Reads a NAL unit, where any but a usable SPS is an error.
    fn format(nal: &[u8], stream_type: StreamType) -> h26x::Result<Partial<VideoFormat>> {
        Ok(match stream_type {
            StreamType::H264 => h264::Sps::parse_partial(nal)?.map(|sps| VideoFormat {
                geometry: sps.geometry(),
                colour: sps.colour(),
            }),
            StreamType::H265 => h265::Sps::parse_partial(nal)?.map(|sps| VideoFormat {
                geometry: sps.geometry(),
                colour: sps.colour(),
            }),
            StreamType::H266 => Partial {
                value: VideoFormat {
                    geometry: h266::Sps::parse(nal)?.geometry(),
                    colour: None,
                },
                error: None,
            },
            _ => return Err(Error::Invalid("video stream type")),
        })
    }

    #[inline]
    fn try_parse_pes(pes_data: &[u8], stream_type: StreamType) -> Option<VideoFormat> {
        Self::extract_elementary_stream_from_pes(pes_data)
            .and_then(|es| Self::scan_access_unit(es, stream_type))
    }

    #[inline]
    fn extract_elementary_stream_from_pes(pes_data: &[u8]) -> Option<&[u8]> {
        let header = PesHeader::parse(pes_data).ok()?;
        if header.payload_offset < pes_data.len() {
            Some(&pes_data[header.payload_offset..])
        } else {
            None
        }
    }

    /// Whether an Annex B elementary-stream slice contains a coded slice.
    fn contains_vcl_nalu(data: &[u8], stream_type: StreamType) -> bool {
        nal_units(data).any(|nal| match stream_type {
            StreamType::H264 => h264::NalUnitType::of(nal).is_some_and(h264::NalUnitType::is_slice),
            StreamType::H265 => h265::NalUnitType::of(nal).is_some_and(h265::NalUnitType::is_slice),
            StreamType::H266 => h266::NalUnitType::of(nal).is_some_and(h266::NalUnitType::is_slice),
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEVC_SPS: &[u8] = b"\x42\x01\x01\x01\x40\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x78\xa0\x03\xc0\x80\x11\x07\xcb\x96\xb4\xa4\x25\x92\xe3\x01\x6a\x02\x02\x02\x08\x00\x00\x03\x00\x08\x00\x00\x03\x00\xf3\x00\x2e\xf2\x88\x00\x02\x62\x5a\x00\x00\x13\x12\xd0\x20";

    fn ts_packet(pid: u16, pusi: bool, counter: u8, payload: &[u8]) -> Vec<u8> {
        assert!(payload.len() <= 184);
        let mut pkt = vec![0xffu8; 188];
        let pusi_bit = if pusi { 0x40 } else { 0x00 };
        let adaptation_len = 184 - payload.len();
        pkt[0] = 0x47;
        pkt[1] = pusi_bit | ((pid >> 8) as u8 & 0x1f);
        pkt[2] = pid as u8;
        if adaptation_len == 0 {
            pkt[3] = 0x10 | (counter & 0x0f);
            pkt[4..].copy_from_slice(payload);
        } else {
            pkt[3] = 0x30 | (counter & 0x0f);
            pkt[4] = (adaptation_len - 1) as u8;
            if adaptation_len > 1 {
                pkt[5] = 0x00;
            }
            pkt[4 + adaptation_len..].copy_from_slice(payload);
        }
        pkt
    }

    fn pat_packet(pmt_pid: u16) -> Vec<u8> {
        let mut section = vec![
            0x00, // pointer field
            0x00, // table_id = PAT
            0xB0,
            0x0D, // section_syntax_indicator + length 13
            0x00,
            0x01, // transport_stream_id
            0xC1, // version 0, current_next = 1
            0x00,
            0x00, // section / last_section
            0x00,
            0x01, // program_number = 1
            0xE0 | ((pmt_pid >> 8) as u8 & 0x1F),
            pmt_pid as u8,
        ];
        let crc = crate::mpeg2_crc32(&section[1..]);
        section.extend_from_slice(&crc.to_be_bytes());
        ts_packet(0x0000, true, 0, &section)
    }

    fn pmt_packet(pmt_pid: u16, video_pid: u16, stream_type: u8) -> Vec<u8> {
        let mut section = vec![
            0x00, // pointer field
            0x02, // table_id = PMT
            0xB0,
            0x12, // section_syntax_indicator + length 18
            0x00,
            0x01, // program_number = 1
            0xC1, // version 0, current_next = 1
            0x00,
            0x00, // section / last_section
            0xE0 | ((video_pid >> 8) as u8 & 0x1F),
            video_pid as u8, // PCR_PID
            0xF0,
            0x00, // program_info_length = 0
            stream_type,
            0xE0 | ((video_pid >> 8) as u8 & 0x1F),
            video_pid as u8,
            0xF0,
            0x00, // ES_info_length = 0
        ];
        let crc = crate::mpeg2_crc32(&section[1..]);
        section.extend_from_slice(&crc.to_be_bytes());
        ts_packet(pmt_pid, true, 0, &section)
    }

    #[test]
    fn probes_ts_and_m2ts_streams_from_reader() {
        let mut pes = vec![0x00, 0x00, 0x01, 0xE0, 0x00, 0x00, 0x80, 0x00, 0x00];
        pes.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        pes.extend_from_slice(HEVC_SPS);

        let p0 = pat_packet(0x1000);
        let p1 = pmt_packet(0x1000, 0x0100, 0x24); // HEVC
        let p2 = ts_packet(0x0100, true, 0, &pes);

        // 188-byte TS
        let mut ts_stream = Vec::new();
        ts_stream.extend_from_slice(&p0);
        ts_stream.extend_from_slice(&p1);
        ts_stream.extend_from_slice(&p2);
        let geom = probe_video_geometry_from_reader(&mut io::Cursor::new(&ts_stream))
            .unwrap()
            .expect("should probe 188-byte HEVC TS");
        assert_eq!(geom.coded, Resolution::new(1920, 1080));

        // 192-byte M2TS/BDAV (4-byte arrival time stamp prefix per packet)
        let mut m2ts_stream = Vec::new();
        for pkt in [&p0, &p1, &p2] {
            m2ts_stream.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
            m2ts_stream.extend_from_slice(pkt);
        }
        let m2ts_geom = probe_video_geometry_from_reader(&mut io::Cursor::new(&m2ts_stream))
            .unwrap()
            .expect("should probe 192-byte HEVC M2TS");
        assert_eq!(m2ts_geom.coded, Resolution::new(1920, 1080));

        // Non-TS bytes return Ok(None) immediately.
        assert_eq!(
            probe_video_geometry_from_reader(&mut io::Cursor::new(b"\x1A\x45\xDF\xA3webm"))
                .unwrap(),
            None
        );
    }

    #[test]
    fn hevc_probe_handles_a_reused_pid_and_split_start_code() {
        let mut pes = vec![0, 0, 1, 0xe0, 0, 0, 0x80, 0, 0, 0, 0, 1];
        pes.extend_from_slice(HEVC_SPS);
        // Split the prefix, two-byte HEVC header or SPS body between packets.
        for split in [10, 11, 12, 13, 30] {
            let mut probe = StreamingVideoProbe::new();
            probe.add_video_stream(256, StreamType::H264);
            let partial = ts_packet(
                256,
                true,
                15,
                &[0, 0, 1, 0xe0, 0, 0, 0x80, 0, 0, 0, 0, 1, 0x67, 0x42],
            );
            probe.push_packet(&TsPacketRef::parse(partial.into()).unwrap());
            probe.add_video_stream(256, StreamType::H265);
            for (counter, data) in [&pes[..split], &pes[split..]].into_iter().enumerate() {
                let packet = ts_packet(256, counter == 0, counter as u8, data);
                probe.push_packet(&TsPacketRef::parse(packet.into()).unwrap());
            }
            let format = probe.finish().unwrap();
            assert_eq!(
                format.geometry.coded,
                Resolution::new(1920, 1080),
                "split at {split}"
            );
            let colour = format.colour.unwrap();
            assert_eq!((colour.transfer, colour.is_hdr()), (1, false));
        }
    }

    #[test]
    fn finds_sps_after_sei_payload_with_isolated_zero_bytes() {
        let avc = [
            0x67, 0x42, 0xc0, 0x1e, 0xda, 0x02, 0x80, 0xb6, 0xc0, 0x44, 0x00, 0x00, 0x03, 0x00,
            0x04, 0x00, 0x00, 0x03, 0x00, 0xc8, 0x3c, 0x58, 0xba, 0x80,
        ];
        let vvc = b"\x00\x79\x00\x75\x43\x53\xa0\x00\x00\x03\x00\x16\x96\x96\x96\x96\x81\xa0\xa0\x33\x43\x02\x12\x34\x56\x78\x9a\xbc\xde\xf0\xc0\x03\xc0\x40\x04\x40\xc4\x84\x4a\x36";
        for (codec, sps, sei_header, resolution) in [
            (
                StreamType::H264,
                avc.as_slice(),
                &[6][..],
                Resolution::new(640, 352),
            ),
            (
                StreamType::H265,
                HEVC_SPS,
                &[0x4e, 1][..],
                Resolution::new(1920, 1080),
            ),
            (
                StreamType::H266,
                vvc.as_slice(),
                &[0, 0xb9][..],
                Resolution::new(3792, 2160),
            ),
        ] {
            for prefix in [&[0, 0, 1][..], &[0, 0, 0, 1][..]] {
                let mut payload = prefix.to_vec();
                payload.extend_from_slice(sei_header);
                payload.extend_from_slice(&[5, 16]);
                payload.extend((0..16).map(|value| value * 17));
                payload.push(0x80);
                payload.extend_from_slice(&[0, 0, 0, 1]);
                payload.extend_from_slice(sps);
                assert_eq!(
                    SpsScanner::scan_packet(&payload, codec).map(|format| format.geometry.coded),
                    Some(resolution)
                );
            }
        }
    }

    #[test]
    fn capped_unbounded_pes_parses_the_retained_prefix() {
        let sps = [
            0x67, 0x64, 0x00, 0x1f, 0xac, 0xd9, 0x40, 0x78, 0x02, 0x27, 0xe5, 0xc0, 0x44, 0x00,
            0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xca, 0x3c, 0x48, 0x96, 0x11, 0x80,
        ];
        let mut complete_sps = vec![0, 0, 1];
        complete_sps.extend_from_slice(&sps);
        let expected = SpsScanner::scan_packet(&complete_sps, StreamType::H264)
            .expect("test SPS should be parseable");

        let split_at = 8;
        let remaining_sps = &sps[split_at..];
        let first_len = StreamingVideoProbe::MAX_PES_PROBE_BYTES - remaining_sps.len();
        let mut first_payload = vec![0x00, 0x00, 0x01, 0xE0, 0x00, 0x00, 0x80, 0x00, 0x00];
        first_payload.resize(first_len - 3 - split_at, 0xFF);
        first_payload.extend_from_slice(&[0, 0, 1]);
        first_payload.extend_from_slice(&sps[..split_at]);
        let mut second_payload = remaining_sps.to_vec();
        second_payload.push(0xFF);

        let mut probe = VideoPidProbe {
            pid: 256,
            stream_type: StreamType::H264,
            current_pes: BytesMut::new(),
            expected_pes_len: None,
            pes_scan_offset: 0,
            in_pes: true,
        };
        probe.append_payload(&first_payload);
        probe.append_payload(&second_payload);

        assert_eq!(
            probe.current_pes.len(),
            StreamingVideoProbe::MAX_PES_PROBE_BYTES
        );
        assert_eq!(probe.finish(), Some(expected));
    }

    #[test]
    fn video_probe_stops_buffering_pes_once_vcl_slice_is_reached() {
        let mut probe = VideoPidProbe {
            pid: 0x0100,
            stream_type: StreamType::H264,
            current_pes: BytesMut::with_capacity(4096),
            expected_pes_len: None,
            pes_scan_offset: 0,
            in_pes: false,
        };

        // Non-IDR PES: PES header + AUD (type 9) + non-IDR slice (type 1 = 0x41).
        let mut p_frame_start = vec![0x00, 0x00, 0x01, 0xE0, 0x00, 0x00, 0x80, 0x00, 0x00];
        p_frame_start.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x09, 0xF0]);
        p_frame_start.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x41, 0x9A, 0x24]);
        let pkt1 = TsPacketRef::parse(bytes::Bytes::from(ts_packet(
            0x0100,
            true,
            0,
            &p_frame_start,
        )))
        .unwrap();
        assert_eq!(probe.push_packet(&pkt1), None);
        assert!(!probe.in_pes);
        assert!(probe.current_pes.is_empty());

        // Subsequent slice continuation packets are not copied into current_pes.
        let pkt2 = TsPacketRef::parse(bytes::Bytes::from(ts_packet(
            0x0100,
            false,
            1,
            &[0xAB; 184],
        )))
        .unwrap();
        assert_eq!(probe.push_packet(&pkt2), None);
        assert!(probe.current_pes.is_empty());

        // Fragmented SPS before an IDR slice (type 5 = 0x65) is still reassembled and parsed.
        let sps = [
            0x67, 0x42, 0xc0, 0x1e, 0xda, 0x02, 0x80, 0xb6, 0xc0, 0x44, 0x00, 0x00, 0x03, 0x00,
            0x04, 0x00, 0x00, 0x03, 0x00, 0xc8, 0x3c, 0x58, 0xba, 0x80,
        ];
        let mut idr_part1 = vec![0x00, 0x00, 0x01, 0xE0, 0x00, 0x00, 0x80, 0x00, 0x00];
        idr_part1.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        idr_part1.extend_from_slice(&sps[..6]);

        let mut idr_part2 = sps[6..].to_vec();
        idr_part2.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x3C, 0x80]);
        idr_part2.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84]);

        let idr_pkt1 =
            TsPacketRef::parse(bytes::Bytes::from(ts_packet(0x0100, true, 2, &idr_part1))).unwrap();
        assert_eq!(probe.push_packet(&idr_pkt1), None);
        assert!(probe.in_pes);

        let idr_pkt2 =
            TsPacketRef::parse(bytes::Bytes::from(ts_packet(0x0100, false, 3, &idr_part2)))
                .unwrap();
        assert_eq!(
            probe
                .push_packet(&idr_pkt2)
                .map(|format| format.geometry.coded),
            Some(Resolution::new(640, 352))
        );
        assert!(!probe.in_pes);
    }
}
