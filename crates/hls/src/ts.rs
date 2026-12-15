use bytes::Bytes;
use std::cell::RefCell;
use std::collections::HashMap;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use tracing::warn;
use ts::descriptor::{
    TAG_ISO_639_LANGUAGE, TAG_REGISTRATION, parse_iso639_language, parse_registration_descriptor,
};
use ts::{PatRef, PesHeader, PmtRef, SpliceInfoSection, StreamType, TsPacketRef, TsParser};

use crate::playlist::MediaSegment;

use crate::profile::{SegmentType, StreamProfile, StreamProfileOptions};
use crate::resolution::{Resolution, StreamingVideoProbe};

#[derive(Debug, Default)]
struct TsAnalysisCache {
    base: OnceLock<Result<Arc<TsAnalysis>, ts::TsError>>,
    with_resolution: OnceLock<Result<Arc<TsAnalysis>, ts::TsError>>,
    #[cfg(test)]
    parse_count: AtomicUsize,
}

#[derive(Debug)]
pub struct TsAnalysis {
    pub stream_info: TsStreamInfo,
    pub has_psi: bool,
    pub has_random_access: bool,
    /// Every declared video/audio track starts at a PES boundary after its
    /// program tables (with a random-access indicator on the first video PES),
    /// and any ancillary stream emitting packets in this segment also starts
    /// at a unit boundary after the program tables.
    pub independent_start: bool,
    pub resolution: Option<Resolution>,
}

impl TsAnalysis {
    pub fn stream_profile(&self) -> StreamProfile {
        let mut has_video = false;
        let mut has_audio = false;
        let mut has_h264 = false;
        let mut has_h265 = false;
        let mut has_aac = false;
        let mut has_ac3 = false;
        let mut video_count = 0usize;
        let mut audio_count = 0usize;

        for program in &self.stream_info.programs {
            if !program.video_streams.is_empty() {
                has_video = true;
                video_count += program.video_streams.len();
                for stream in &program.video_streams {
                    match stream.stream_type {
                        StreamType::H264 => has_h264 = true,
                        StreamType::H265 => has_h265 = true,
                        _ => {}
                    }
                }
            }
            if !program.audio_streams.is_empty() {
                has_audio = true;
                audio_count += program.audio_streams.len();
                for stream in &program.audio_streams {
                    match stream.stream_type {
                        StreamType::AdtsAac | StreamType::LatmAac => has_aac = true,
                        StreamType::Ac3 | StreamType::EAc3 => has_ac3 = true,
                        _ => {}
                    }
                }
            }
        }

        let mut summary_parts = Vec::new();
        if video_count > 0 {
            summary_parts.push(format!("{video_count} video stream(s)"));
        }
        if audio_count > 0 {
            summary_parts.push(format!("{audio_count} audio stream(s)"));
        }

        StreamProfile {
            has_video,
            has_audio,
            has_h264,
            has_h265,
            has_av1: false,
            has_aac,
            has_ac3,
            resolution: self.resolution,
            summary: if summary_parts.is_empty() {
                "No recognized streams".to_string()
            } else {
                summary_parts.join(", ")
            },
        }
    }
}

// Packet and PMT parsers decode 13-bit PIDs. Keep hot per-packet state
// dense and the infrequently accessed PTS values sparse.
const PID_COUNT: usize = 1 << 13;
const STREAM: u8 = 1 << 0;
const PCR: u8 = 1 << 1;
const SEEN_PAYLOAD: u8 = 1 << 2;
const START_AFTER_TABLES: u8 = 1 << 3;
const FIRST_RANDOM_ACCESS: u8 = 1 << 4;

struct TsAnalysisBuilder {
    has_pat: bool,
    pid_flags: [u8; PID_COUNT],
    transport_stream_id: u16,
    program_count: usize,
    programs: Vec<ProgramInfo>,
    scte35_events: Vec<SpliceInfoSection>,
    first_pts_by_pid: HashMap<u16, u64>,
    first_pcr: Option<f64>,
    last_pcr: Option<f64>,
    has_psi: bool,
    has_random_access: bool,
    resolution_detector: Option<StreamingVideoProbe>,
}

impl TsAnalysisBuilder {
    fn new(include_resolution: bool) -> Self {
        Self {
            has_pat: false,
            pid_flags: [0; PID_COUNT],
            transport_stream_id: 0,
            program_count: 0,
            programs: Vec::new(),
            scte35_events: Vec::new(),
            first_pts_by_pid: HashMap::new(),
            first_pcr: None,
            last_pcr: None,
            has_psi: false,
            has_random_access: false,
            resolution_detector: include_resolution.then(StreamingVideoProbe::new),
        }
    }

    fn update_program(&mut self, program: ProgramInfo) {
        // PMT versions replace one program. Preserve the first payload
        // observations even for PIDs that arrived before their declaration.
        if let Some(previous) = self
            .programs
            .iter_mut()
            .find(|p| p.program_number == program.program_number)
        {
            self.pid_flags[usize::from(previous.pcr_pid)] &= !PCR;
            for stream in previous.streams() {
                self.pid_flags[usize::from(stream.pid)] &= !STREAM;
            }
            *previous = program;
        } else {
            self.programs.push(program);
        }

        // Another program may still reference a PID the old PMT removed.
        for program in &self.programs {
            self.pid_flags[usize::from(program.pcr_pid)] |= PCR;
            for stream in program.streams() {
                self.pid_flags[usize::from(stream.pid)] |= STREAM;
            }
        }
    }

    fn finish(mut self) -> TsAnalysis {
        for program in &mut self.programs {
            for stream in program
                .video_streams
                .iter_mut()
                .chain(program.audio_streams.iter_mut())
                .chain(program.other_streams.iter_mut())
            {
                stream.first_pts = self.first_pts_by_pid.get(&stream.pid).copied();
            }
        }

        let resolution = self
            .resolution_detector
            .take()
            .and_then(StreamingVideoProbe::finish_resolution);

        let independent_start = self.has_pat
            && !self.programs.is_empty()
            && self.programs.iter().all(|program| {
                (!program.video_streams.is_empty() || !program.audio_streams.is_empty())
                    && program.video_streams.iter().all(|stream| {
                        let required = START_AFTER_TABLES | FIRST_RANDOM_ACCESS;
                        self.pid_flags[usize::from(stream.pid)] & required == required
                    })
                    && program.audio_streams.iter().all(|stream| {
                        self.pid_flags[usize::from(stream.pid)] & START_AFTER_TABLES != 0
                    })
                    && program.other_streams.iter().all(|stream| {
                        let flags = self.pid_flags[usize::from(stream.pid)];
                        flags & SEEN_PAYLOAD == 0 || flags & START_AFTER_TABLES != 0
                    })
            });
        TsAnalysis {
            independent_start,
            stream_info: TsStreamInfo {
                transport_stream_id: self.transport_stream_id,
                program_count: self.program_count,
                programs: self.programs,
                scte35_events: self.scte35_events,
                first_pcr: self.first_pcr,
                last_pcr: self.last_pcr,
            },
            has_psi: self.has_psi,
            has_random_access: self.has_random_access,
            resolution,
        }
    }
}

/// Transport Stream segment data
#[derive(Debug, Clone)]
pub struct TsSegmentData {
    pub segment: MediaSegment,
    data: Bytes,
    /// Whether to validate CRC-32/MPEG-2 on PAT/PMT sections
    validate_crc: bool,
    /// Continuity counter handling mode
    continuity_mode: ts::ContinuityMode,
    analysis_cache: Arc<TsAnalysisCache>,
}

impl TsSegmentData {
    pub fn new(segment: MediaSegment, data: Bytes) -> Self {
        Self {
            segment,
            data,
            validate_crc: false,
            continuity_mode: ts::ContinuityMode::Warn,
            analysis_cache: Arc::default(),
        }
    }

    fn invalidate_analysis(&mut self) {
        self.analysis_cache = Arc::default();
    }

    pub fn analysis(&self, options: StreamProfileOptions) -> Result<Arc<TsAnalysis>, ts::TsError> {
        if options.include_resolution {
            return self
                .analysis_cache
                .with_resolution
                .get_or_init(|| self.compute_analysis(true).map(Arc::new))
                .clone();
        }

        if let Some(analysis) = self.analysis_cache.with_resolution.get() {
            return analysis.clone();
        }

        self.analysis_cache
            .base
            .get_or_init(|| self.compute_analysis(false).map(Arc::new))
            .clone()
    }

    #[cfg(test)]
    fn parser_run_count(&self) -> usize {
        self.analysis_cache.parse_count.load(Ordering::Relaxed)
    }

    /// Enable or disable CRC-32/MPEG-2 validation on PAT/PMT sections.
    pub fn with_crc_validation(mut self, enable: bool) -> Self {
        self.validate_crc = enable;
        self.invalidate_analysis();
        self
    }

    /// Enable or disable continuity counter checking.
    pub fn with_continuity_check(mut self, enable: bool) -> Self {
        self.continuity_mode = if enable {
            ts::ContinuityMode::Warn
        } else {
            ts::ContinuityMode::Disabled
        };
        self.invalidate_analysis();
        self
    }

    /// Enable or disable strict continuity handling (fail on discontinuity).
    pub fn with_strict_continuity(mut self, enable: bool) -> Self {
        if enable {
            self.continuity_mode = ts::ContinuityMode::Strict;
        } else if self.continuity_mode == ts::ContinuityMode::Strict {
            self.continuity_mode = ts::ContinuityMode::Warn;
        }
        self.invalidate_analysis();
        self
    }

    /// Set continuity counter handling mode.
    pub fn with_continuity_mode(mut self, mode: ts::ContinuityMode) -> Self {
        self.continuity_mode = mode;
        self.invalidate_analysis();
        self
    }

    #[inline]
    pub fn segment_type(&self) -> SegmentType {
        SegmentType::Ts
    }

    #[inline]
    pub fn data(&self) -> &Bytes {
        &self.data
    }

    #[inline]
    pub fn data_mut(&mut self) -> &mut Bytes {
        self.invalidate_analysis();
        &mut self.data
    }

    #[inline]
    pub fn media_segment(&self) -> Option<&MediaSegment> {
        Some(&self.segment)
    }

    fn make_parser(&self) -> TsParser {
        #[cfg(test)]
        self.analysis_cache
            .parse_count
            .fetch_add(1, Ordering::Relaxed);

        let mut parser = TsParser::new();
        if self.validate_crc {
            parser = parser.with_crc_validation(true);
        }
        parser = parser.with_continuity_mode(self.continuity_mode);
        parser
    }

    fn compute_analysis(&self, include_resolution: bool) -> Result<TsAnalysis, ts::TsError> {
        let mut parser = self.make_parser();
        let builder = RefCell::new(TsAnalysisBuilder::new(include_resolution));

        parser.parse_packets_with_scte35(
            self.data.clone(),
            |pat: PatRef| {
                let mut builder = builder.borrow_mut();
                builder.has_pat = true;
                builder.has_psi = true;
                builder.transport_stream_id = pat.transport_stream_id;
                builder.program_count = pat.program_count();
                Ok(())
            },
            |pmt: PmtRef| {
                let mut program_info = ProgramInfo {
                    program_number: pmt.program_number,
                    pcr_pid: pmt.pcr_pid,
                    video_streams: Vec::new(),
                    audio_streams: Vec::new(),
                    other_streams: Vec::new(),
                    scte35_pids: Vec::new(),
                };
                Self::fill_program_streams(&mut program_info, pmt);

                let mut builder = builder.borrow_mut();
                builder.has_psi = true;
                if let Some(detector) = &mut builder.resolution_detector {
                    for stream in &program_info.video_streams {
                        detector.add_video_stream(stream.pid, stream.stream_type);
                    }
                }
                builder.update_program(program_info);
                Ok(())
            },
            Some(|packet: &TsPacketRef| {
                let builder = &mut *builder.borrow_mut();
                let flags = &mut builder.pid_flags[usize::from(packet.pid)];
                if *flags & SEEN_PAYLOAD == 0 && packet.payload_slice().is_some() {
                    *flags |= SEEN_PAYLOAD;
                    if builder.has_pat
                        && *flags & STREAM != 0
                        && packet.payload_unit_start_indicator
                    {
                        *flags |= START_AFTER_TABLES;
                    }
                    if packet.has_random_access_indicator() {
                        *flags |= FIRST_RANDOM_ACCESS;
                    }
                }
                builder.has_random_access =
                    builder.has_random_access || packet.has_random_access_indicator();
                if let Some(detector) = &mut builder.resolution_detector {
                    detector.push_packet(packet);
                }

                if *flags & PCR != 0
                    && let Some(adaptation_field) = packet.parse_adaptation_field()
                    && let Some(pcr) = adaptation_field.pcr()
                {
                    let seconds = pcr.as_seconds();
                    if builder.first_pcr.is_none() {
                        builder.first_pcr = Some(seconds);
                    }
                    builder.last_pcr = Some(seconds);
                }

                if packet.payload_unit_start_indicator
                    && *flags & STREAM != 0
                    && !builder.first_pts_by_pid.contains_key(&packet.pid)
                    && let Some(payload) = packet.payload_slice()
                    && let Ok(pes) = PesHeader::parse(payload)
                    && let Some(pts) = pes.pts
                {
                    builder.first_pts_by_pid.insert(packet.pid, pts);
                }

                Ok(())
            }),
            |scte35_ref| {
                builder
                    .borrow_mut()
                    .scte35_events
                    .push(scte35_ref.inner.clone());
                Ok(())
            },
        )?;

        self.report_continuity_warnings(&parser);
        Ok(builder.into_inner().finish())
    }

    fn report_continuity_warnings(&self, parser: &TsParser) {
        if self.continuity_mode == ts::ContinuityMode::Warn {
            let issues = parser.continuity_issue_count();
            if issues > 0 {
                warn!(
                    issues,
                    duplicate = parser.continuity_duplicate_count(),
                    discontinuity = parser.continuity_discontinuity_count(),
                    segment_uri = %self.segment.uri,
                    "TS continuity issues detected"
                );
            }
        }
    }

    fn fill_program_streams(program_info: &mut ProgramInfo, pmt: PmtRef) {
        let mut program_has_cuei = false;
        let mut program_has_hdmv = false;
        for desc in pmt.program_descriptors() {
            if desc.tag == TAG_REGISTRATION
                && let Some(id) = parse_registration_descriptor(&desc.data)
            {
                if &id == b"CUEI" {
                    program_has_cuei = true;
                } else if &id == b"HDMV" {
                    program_has_hdmv = true;
                }
            }
        }

        for stream in pmt.streams().flatten() {
            let mut language = None;
            let mut es_has_cuei = false;
            let mut es_has_hdmv = false;

            for desc in stream.descriptors() {
                if desc.tag == TAG_ISO_639_LANGUAGE {
                    let entries = parse_iso639_language(&desc.data);
                    if let Some(entry) = entries.first() {
                        language = Some(String::from_utf8_lossy(&entry.language_code).into_owned());
                    }
                }

                if desc.tag == TAG_REGISTRATION
                    && let Some(id) = parse_registration_descriptor(&desc.data)
                {
                    if &id == b"CUEI" {
                        es_has_cuei = true;
                    } else if &id == b"HDMV" {
                        es_has_hdmv = true;
                    }
                }
            }

            // Stream type 0x86 is user-private in ISO/IEC 13818-1: ANSI/SCTE 35
            // uses it for splice_info_section in broadcast/HLS TS, whereas
            // Blu-ray M2TS uses it for DTS-HD MA alongside an "HDMV" descriptor.
            let is_scte35 = es_has_cuei
                || (stream.stream_type == StreamType::from(0x86)
                    && (program_has_cuei || (!program_has_hdmv && !es_has_hdmv)));

            if is_scte35 {
                program_info.scte35_pids.push(stream.elementary_pid);
            }

            let stream_entry = StreamEntry {
                pid: stream.elementary_pid,
                stream_type: stream.stream_type,
                language,
                first_pts: None,
            };

            if is_scte35 {
                program_info.other_streams.push(stream_entry);
            } else if stream.stream_type.is_video() {
                program_info.video_streams.push(stream_entry);
            } else if stream.stream_type.is_audio() {
                program_info.audio_streams.push(stream_entry);
            } else {
                program_info.other_streams.push(stream_entry);
            }
        }
    }

    /// Parse TS segments returning stream information only (without packet capture).
    pub fn parse_stream_info_only(&self) -> Result<TsStreamInfo, ts::TsError> {
        self.analysis(StreamProfileOptions {
            include_resolution: false,
        })
        .map(|analysis| analysis.stream_info.clone())
    }

    /// Parse TS segments returning lightweight stream information
    pub fn parse_psi_tables(&self) -> Result<TsStreamInfo, ts::TsError> {
        self.parse_stream_info_only()
    }

    /// Check if this segment contains PAT/PMT tables
    pub fn has_psi_tables(&self) -> bool {
        self.analysis(StreamProfileOptions {
            include_resolution: false,
        })
        .is_ok_and(|analysis| analysis.has_psi)
    }
}

/// Lightweight stream information extracted with zero-copy parsing
#[derive(Debug, Clone, Default)]
pub struct TsStreamInfo {
    pub transport_stream_id: u16,
    pub program_count: usize,
    pub programs: Vec<ProgramInfo>,
    /// SCTE-35 splice events found in this segment
    pub scte35_events: Vec<SpliceInfoSection>,
    /// First PCR value in seconds, if found
    pub first_pcr: Option<f64>,
    /// Last PCR value in seconds, if found
    pub last_pcr: Option<f64>,
}

impl TsStreamInfo {
    /// Get the first video stream found, if any
    pub fn first_video_stream(&self) -> Option<(u16, StreamType)> {
        for program in &self.programs {
            if let Some(stream) = program.video_streams.first() {
                return Some((stream.pid, stream.stream_type));
            }
        }
        None
    }
}

/// Information about a program
#[derive(Debug, Clone)]
pub struct ProgramInfo {
    pub program_number: u16,
    pub pcr_pid: u16,
    pub video_streams: Vec<StreamEntry>,
    pub audio_streams: Vec<StreamEntry>,
    pub other_streams: Vec<StreamEntry>,
    /// PIDs carrying SCTE-35 splice information (detected via "CUEI" registration descriptor)
    pub scte35_pids: Vec<u16>,
}

impl ProgramInfo {
    fn streams(&self) -> impl Iterator<Item = &StreamEntry> {
        self.video_streams
            .iter()
            .chain(&self.audio_streams)
            .chain(&self.other_streams)
    }
}

/// Lightweight stream entry with optional descriptor-derived metadata
#[derive(Debug, Clone)]
pub struct StreamEntry {
    pub pid: u16,
    pub stream_type: StreamType,
    /// ISO 639 language code (e.g., "eng", "fra"), extracted from descriptors
    pub language: Option<String>,
    /// First PTS value on this PID (90kHz ticks), if found
    pub first_pts: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn psi(pid: u16, section: &[u8], counter: u8) -> Vec<u8> {
        let mut packet = vec![0xff; 188];
        packet[..5].copy_from_slice(&[0x47, 0x40 | (pid >> 8) as u8, pid as u8, 0x10 | counter, 0]);
        packet[5..5 + section.len()].copy_from_slice(section);
        let crc = ts::mpeg2_crc32(section);
        packet[5 + section.len()..9 + section.len()].copy_from_slice(&crc.to_be_bytes());
        packet
    }

    #[test]
    fn pmt_versions_replace_the_program_definition() {
        let pat = psi(0, &[0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0], 0);
        let old_pmt = psi(
            0x1000,
            &[
                2, 0xb0, 18, 0, 1, 0xc1, 0, 0, 0xe1, 0, 0xf0, 0, 0x1b, 0xe1, 0, 0xf0, 0,
            ],
            0,
        );
        let new_pmt = psi(
            0x1000,
            &[
                2, 0xb0, 18, 0, 1, 0xc3, 0, 0, 0xe1, 2, 0xf0, 0, 0x24, 0xe1, 2, 0xf0, 0,
            ],
            1,
        );
        // Only the new PID may supply the clock and the first video RAI.
        let timed_video = |pid_low, ticks: u32, random_access: bool| {
            let mut packet = vec![0xff; 188];
            let flags = if random_access { 0x50 } else { 0x10 };
            packet[..6].copy_from_slice(&[0x47, 0x41, pid_low, 0x30, 7, flags]);
            packet[6..10].copy_from_slice(&(ticks >> 1).to_be_bytes());
            packet[10..12].copy_from_slice(&[0x7e, 0]);
            packet[12..21].copy_from_slice(&[0, 0, 1, 0xe0, 0, 0, 0x80, 0, 0]);
            packet
        };
        let analyze = |new_rai: bool| {
            let packets = [
                pat.clone(),
                old_pmt.clone(),
                new_pmt.clone(),
                timed_video(0, 0, !new_rai),
                timed_video(2, 90_000, new_rai),
            ];
            TsSegmentData::new(make_media_segment(), packets.concat().into())
                .with_crc_validation(true)
                .with_strict_continuity(true)
                .analysis(StreamProfileOptions {
                    include_resolution: false,
                })
                .unwrap()
        };
        assert!(!analyze(false).independent_start);
        let analysis = analyze(true);
        assert_eq!(analysis.stream_info.first_pcr, Some(1.0));
        assert!(analysis.independent_start);
        assert_eq!(analysis.stream_info.program_count, 1);
        assert_eq!(analysis.stream_info.programs.len(), 1);
        let program = &analysis.stream_info.programs[0];
        assert_eq!(program.program_number, 1);
        assert_eq!(program.pcr_pid, 0x102);
        assert_eq!(program.video_streams.len(), 1);
        assert_eq!(program.video_streams[0].pid, 0x102);
        assert_eq!(program.video_streams[0].stream_type, StreamType::H265);
        let profile = analysis.stream_profile();
        assert!(profile.has_h265 && !profile.has_h264);
    }

    #[test]
    fn manual_cut_requires_program_tables_and_random_access_on_the_first_video_pes() {
        fn video(random_access: bool, counter: u8) -> Vec<u8> {
            let mut packet = vec![0xff; 188];
            packet[..6].copy_from_slice(&[
                0x47,
                0x41,
                0,
                0x30 | counter,
                1,
                if random_access { 0x40 } else { 0 },
            ]);
            packet[6..15].copy_from_slice(&[0, 0, 1, 0xe0, 0, 0, 0x80, 0, 0]);
            packet
        }
        let pat = psi(0, &[0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0], 0);
        let pmt = psi(
            0x1000,
            &[
                2, 0xb0, 18, 0, 1, 0xc1, 0, 0, 0xe1, 0, 0xf0, 0, 0x1b, 0xe1, 0, 0xf0, 0,
            ],
            0,
        );
        for (packets, expected) in [
            (vec![pat.clone(), pmt.clone(), video(true, 0)], true),
            (
                vec![pat.clone(), pmt.clone(), video(false, 0), video(true, 1)],
                false,
            ),
            (
                vec![video(true, 0), pat.clone(), pmt.clone(), video(true, 1)],
                false,
            ),
            (vec![video(true, 0)], false),
        ] {
            let segment = TsSegmentData::new(make_media_segment(), packets.concat().into())
                .with_crc_validation(true)
                .with_strict_continuity(true);
            let analysis = segment
                .analysis(StreamProfileOptions {
                    include_resolution: false,
                })
                .unwrap();
            assert_eq!(analysis.independent_start, expected);
        }
    }

    #[test]
    fn independent_start_allows_silent_id3_scte35_and_private_tracks_and_checks_active_ones() {
        fn pes_packet(pid: u16, pusi: bool, random_access: bool, counter: u8) -> Vec<u8> {
            let mut packet = vec![0xff; 188];
            let pusi_bit = if pusi { 0x40 } else { 0x00 };
            packet[..6].copy_from_slice(&[
                0x47,
                pusi_bit | ((pid >> 8) as u8 & 0x1f),
                pid as u8,
                0x30 | (counter & 0x0f),
                1,
                if random_access { 0x40 } else { 0x00 },
            ]);
            packet[6..15].copy_from_slice(&[0, 0, 1, 0xbd, 0, 0, 0x80, 0, 0]);
            packet
        }

        let pat = psi(0, &[0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0], 0);
        // PMT declaring H.264 (0x1b), ADTS AAC (0x0f), ID3 (0x15),
        // SCTE-35 (0x86 + CUEI descriptor), and private PES/captions (0x06).
        let pmt = psi(
            0x1000,
            &[
                2, 0xb0, 44, 0, 1, 0xc1, 0, 0, 0xe1, 0, 0xf0, 0, // header
                0x1b, 0xe1, 0x00, 0xf0, 0, // H.264 video on 0x0100
                0x0f, 0xe1, 0x01, 0xf0, 0, // ADTS AAC audio on 0x0101
                0x15, 0xe1, 0x02, 0xf0, 0, // ID3 timed metadata on 0x0102
                0x86, 0xe1, 0x03, 0xf0, 6, 0x05, 4, b'C', b'U', b'E',
                b'I', // SCTE-35 on 0x0103
                0x06, 0xe1, 0x04, 0xf0, 0, // private PES on 0x0104
            ],
            0,
        );

        let silent_ancillary = TsSegmentData::new(
            make_media_segment(),
            [
                pat.clone(),
                pmt.clone(),
                pes_packet(0x0100, true, true, 0),
                pes_packet(0x0101, true, false, 0),
            ]
            .concat()
            .into(),
        )
        .with_crc_validation(true)
        .with_strict_continuity(true);
        let analysis = silent_ancillary
            .analysis(StreamProfileOptions {
                include_resolution: false,
            })
            .unwrap();
        assert!(analysis.independent_start);
        let program = &analysis.stream_info.programs[0];
        assert_eq!(program.video_streams.len(), 1);
        assert_eq!(program.audio_streams.len(), 1);
        assert_eq!(program.other_streams.len(), 3);
        assert_eq!(program.scte35_pids, vec![0x0103]);

        // Active ID3 packet starting cleanly at a PES boundary after PAT/PMT stays independent.
        let active_id3_clean = TsSegmentData::new(
            make_media_segment(),
            [
                pat.clone(),
                pmt.clone(),
                pes_packet(0x0100, true, true, 0),
                pes_packet(0x0101, true, false, 0),
                pes_packet(0x0102, true, false, 0),
            ]
            .concat()
            .into(),
        )
        .with_crc_validation(true)
        .with_strict_continuity(true);
        assert!(
            active_id3_clean
                .analysis(StreamProfileOptions {
                    include_resolution: false,
                })
                .unwrap()
                .independent_start
        );

        // Mid-packet continuation or pre-PMT ancillary payload disqualifies independent_start.
        for packets in [
            vec![
                pat.clone(),
                pmt.clone(),
                pes_packet(0x0100, true, true, 0),
                pes_packet(0x0101, true, false, 0),
                pes_packet(0x0102, false, false, 0),
            ],
            vec![
                pes_packet(0x0102, true, false, 0),
                pat,
                pmt,
                pes_packet(0x0100, true, true, 0),
                pes_packet(0x0101, true, false, 0),
            ],
        ] {
            let segment = TsSegmentData::new(make_media_segment(), packets.concat().into())
                .with_crc_validation(true)
                .with_strict_continuity(true);
            assert!(
                !segment
                    .analysis(StreamProfileOptions {
                        include_resolution: false,
                    })
                    .unwrap()
                    .independent_start
            );
        }
    }

    fn make_media_segment() -> MediaSegment {
        MediaSegment {
            uri: "test.ts".to_string(),
            duration: 6.0,
            ..Default::default()
        }
    }

    #[test]
    fn test_has_psi_tables_non_ts() {
        let segment = TsSegmentData::new(
            make_media_segment(),
            Bytes::from_static(b"this is not ts data"),
        )
        .with_continuity_mode(ts::ContinuityMode::Disabled);
        assert!(!segment.has_psi_tables());
    }

    #[test]
    fn analysis_is_shared_across_segment_clones() {
        let segment =
            TsSegmentData::new(make_media_segment(), Bytes::new()).with_continuity_check(false);
        let cloned = segment.clone();

        let first = segment
            .analysis(crate::StreamProfileOptions {
                include_resolution: false,
            })
            .unwrap();
        let second = cloned
            .analysis(crate::StreamProfileOptions {
                include_resolution: false,
            })
            .unwrap();

        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(segment.parser_run_count(), 1);
    }

    #[test]
    fn public_queries_reuse_cached_analysis() {
        let segment =
            TsSegmentData::new(make_media_segment(), Bytes::new()).with_continuity_check(false);

        segment
            .analysis(crate::StreamProfileOptions {
                include_resolution: false,
            })
            .unwrap();
        assert!(!segment.has_psi_tables());
        assert!(
            segment
                .parse_stream_info_only()
                .unwrap()
                .programs
                .is_empty()
        );

        assert_eq!(segment.parser_run_count(), 1);
    }

    #[test]
    fn resolution_enabled_analysis_is_not_satisfied_by_base_cache() {
        let segment =
            TsSegmentData::new(make_media_segment(), Bytes::new()).with_continuity_check(false);

        segment
            .analysis(crate::StreamProfileOptions {
                include_resolution: false,
            })
            .unwrap();
        segment
            .analysis(crate::StreamProfileOptions {
                include_resolution: true,
            })
            .unwrap();

        assert_eq!(segment.parser_run_count(), 2);
    }

    #[test]
    fn resolution_enabled_analysis_serves_later_base_queries() {
        let segment =
            TsSegmentData::new(make_media_segment(), Bytes::new()).with_continuity_check(false);

        segment
            .analysis(crate::StreamProfileOptions {
                include_resolution: true,
            })
            .unwrap();
        assert!(!segment.has_psi_tables());
        assert!(
            segment
                .parse_stream_info_only()
                .unwrap()
                .programs
                .is_empty()
        );

        assert_eq!(segment.parser_run_count(), 1);
    }

    #[test]
    fn mutating_segment_data_invalidates_cached_analysis() {
        let mut segment =
            TsSegmentData::new(make_media_segment(), Bytes::new()).with_continuity_check(false);
        let first = segment
            .analysis(crate::StreamProfileOptions {
                include_resolution: false,
            })
            .unwrap();

        *segment.data_mut() =
            Bytes::from_static(include_bytes!("../tests/fixtures/avc-640x352.ts"));
        let second = segment
            .analysis(crate::StreamProfileOptions {
                include_resolution: false,
            })
            .unwrap();

        assert!(!Arc::ptr_eq(&first, &second));
        assert!(!first.has_psi);
        assert!(second.has_psi);
        assert_eq!(second.stream_info.programs.len(), 1);
    }
}
