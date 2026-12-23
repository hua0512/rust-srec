use crate::{Result, TsError};

/// Declares [`StreamType`] with the `stream_type` values and the kind of each
/// variant.
macro_rules! stream_types {
    ($($(#[$doc:meta])+ $($value:literal)|+ => $name:ident, $kind:ident;)+) => {
        /// What an elementary stream carries, from its `stream_type` in the PMT
        /// (H.222.0 table 2-34).
        ///
        /// Values from 0x80 and those in the reserved range below it are not
        /// assigned there. They have the meaning that ATSC, Blu-ray and the
        /// AVS standards give them.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum StreamType {
            $($(#[$doc])+ $name,)+
            /// A value without a known meaning.
            Unknown(u8),
        }

        impl From<u8> for StreamType {
            fn from(value: u8) -> Self {
                match value {
                    $($($value)|+ => Self::$name,)+
                    _ => Self::Unknown(value),
                }
            }
        }

        impl StreamType {
            fn kind(self) -> Kind {
                match self {
                    $(Self::$name => Kind::$kind,)+
                    Self::Unknown(_) => Kind::Other,
                }
            }
        }
    };
}

#[derive(PartialEq)]
enum Kind {
    Video,
    Audio,
    Other,
}

stream_types! {
    /// MPEG-1 video.
    0x01 => Mpeg1Video, Video;
    /// MPEG-2 video.
    0x02 => Mpeg2Video, Video;
    /// MPEG-1 audio.
    0x03 => Mpeg1Audio, Audio;
    /// MPEG-2 audio.
    0x04 => Mpeg2Audio, Audio;
    /// Private sections.
    0x05 => Mpeg2PrivateSections, Other;
    /// PES packets with private data, which descriptors may describe.
    0x06 => Mpeg2PrivatePes, Other;
    /// MHEG (ISO/IEC 13522).
    0x07 => Mheg, Other;
    /// DSM-CC (annex A).
    0x08 => DsmCc, Other;
    /// H.222.1.
    0x09 => H2221, Other;
    /// ISO/IEC 13818-6 type A.
    0x0A => Iso13818_6TypeA, Other;
    /// ISO/IEC 13818-6 type B.
    0x0B => Iso13818_6TypeB, Other;
    /// ISO/IEC 13818-6 type C.
    0x0C => Iso13818_6TypeC, Other;
    /// ISO/IEC 13818-6 type D.
    0x0D => Iso13818_6TypeD, Other;
    /// Auxiliary data.
    0x0E => Mpeg2Auxiliary, Other;
    /// AAC with ADTS framing.
    0x0F => AdtsAac, Audio;
    /// MPEG-4 Visual.
    0x10 => Mpeg4Visual, Video;
    /// AAC with LATM framing.
    0x11 => LatmAac, Audio;
    /// MPEG-4 SL-packetized or FlexMux stream in PES packets.
    0x12 => Mpeg4SlPes, Other;
    /// MPEG-4 SL-packetized or FlexMux stream in sections.
    0x13 => Mpeg4SlSections, Other;
    /// ISO/IEC 13818-6 Synchronized Download Protocol.
    0x14 => Iso13818_6Sdp, Other;
    /// Metadata in PES packets.
    0x15 => MetadataPes, Other;
    /// Metadata in sections.
    0x16 => MetadataSections, Other;
    /// Metadata in a data carousel.
    0x17 => MetadataDataCarousel, Other;
    /// Metadata in an object carousel.
    0x18 => MetadataObjectCarousel, Other;
    /// Metadata in the Synchronized Download Protocol.
    0x19 => MetadataSdp, Other;
    /// Intellectual property management.
    0x1A | 0x7F => Ipmp, Other;
    /// H.264.
    0x1B => H264, Video;
    /// MPEG-4 audio without a transport syntax.
    0x1C => Mpeg4Audio, Audio;
    /// Timed text (ISO/IEC 14496-17).
    0x1D => TimedText, Other;
    /// Auxiliary video, such as a depth map (ISO/IEC 23002-3).
    0x1E => AuxiliaryVideo, Video;
    /// Scalable layers of H.264.
    0x1F => Svc, Video;
    /// Further views of H.264.
    0x20 => Mvc, Video;
    /// JPEG 2000.
    0x21 => Jpeg2000, Video;
    /// Second view of an H.262 stereoscopic service.
    0x22 => H262AdditionalView, Video;
    /// Second view of an H.264 stereoscopic service.
    0x23 => H264AdditionalView, Video;
    /// H.265.
    0x24 => H265, Video;
    /// Higher temporal layers of H.265.
    0x25 => H265Temporal, Video;
    /// Further views of H.264 with depth.
    0x26 => Mvcd, Video;
    /// Timeline and external media information (annex U).
    0x27 => Timeline, Other;
    /// Enhancement layers of H.265 (its annexes G and H).
    0x28 | 0x2A => H265Enhancement, Video;
    /// Higher temporal layers of an H.265 enhancement layer.
    0x29 | 0x2B => H265TemporalEnhancement, Video;
    /// Green metadata (ISO/IEC 23001-11).
    0x2C => GreenMetadata, Other;
    /// MPEG-H 3D Audio, as a main or an auxiliary stream.
    0x2D | 0x2E => MpegHAudio, Audio;
    /// Quality metadata (ISO/IEC 23001-10).
    0x2F => QualityMetadata, Other;
    /// Media orchestration (ISO/IEC 23001-13).
    0x30 => MediaOrchestration, Other;
    /// Motion-constrained tile sets of H.265.
    0x31 => H265Tile, Video;
    /// JPEG XS.
    0x32 => JpegXs, Video;
    /// H.266.
    0x33 => H266, Video;
    /// Higher temporal layers of H.266.
    0x34 => H266Temporal, Video;
    /// EVC.
    0x35 => Evc, Video;
    /// LCEVC.
    0x36 => Lcevc, Video;
    /// AVS video, first generation.
    0x42 => Avs, Video;
    /// AC-3.
    0x81 => Ac3, Audio;
    /// DTS.
    0x82 | 0x8A | 0xA2 => Dts, Audio;
    /// Dolby TrueHD.
    0x83 => TrueHd, Audio;
    /// E-AC-3, with the values of Blu-ray (also for secondary audio) and ATSC.
    0x84 | 0x87 | 0xA1 => EAc3, Audio;
    /// DTS-HD High Resolution Audio.
    0x85 => DtsHd, Audio;
    /// DTS-HD Master Audio. SCTE 35 uses the same value for splice information.
    0x86 => DtsHdMa, Audio;
    /// Dirac.
    0xD1 => Dirac, Video;
    /// AVS2 video.
    0xD2 => Avs2, Video;
    /// AVS3 video.
    0xD4 => Avs3, Video;
    /// VC-1.
    0xEA => Vc1, Video;
}

impl StreamType {
    /// Whether the stream carries video, or a part of it such as a layer.
    pub fn is_video(&self) -> bool {
        self.kind() == Kind::Video
    }

    /// Whether the stream carries audio.
    pub fn is_audio(&self) -> bool {
        self.kind() == Kind::Audio
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ParsedPmtHeader {
    pub table_id: u8,
    pub program_number: u16,
    pub version_number: u8,
    pub current_next_indicator: bool,
    pub section_number: u8,
    pub last_section_number: u8,
    pub pcr_pid: u16,
    pub program_info_offset: usize,
    pub program_info_length: usize,
    pub streams_offset: usize,
    pub streams_end: usize,
}

pub(crate) fn parse_pmt_header(data: &[u8]) -> Result<ParsedPmtHeader> {
    if data.len() < 12 {
        return Err(TsError::InsufficientData {
            expected: 12,
            actual: data.len(),
        });
    }

    let table_id = data[0];
    if table_id != 0x02 {
        return Err(TsError::InvalidTableId {
            expected: 0x02,
            actual: table_id,
        });
    }

    let section_syntax_indicator = (data[1] & 0x80) != 0;
    if !section_syntax_indicator {
        return Err(TsError::ParseError(
            "PMT must have section syntax indicator set".to_string(),
        ));
    }

    let section_length = ((data[1] as u16 & 0x0F) << 8) | data[2] as u16;
    // Minimum PMT section_length is 13: 9-byte fixed header after section_length + 4-byte CRC32.
    if section_length < 13 {
        return Err(TsError::InvalidSectionLength(section_length));
    }

    let section_end = 3 + section_length as usize;
    if data.len() < section_end {
        return Err(TsError::InsufficientData {
            expected: section_end,
            actual: data.len(),
        });
    }

    let program_number = ((data[3] as u16) << 8) | data[4] as u16;
    let version_number = (data[5] >> 1) & 0x1F;
    let current_next_indicator = (data[5] & 0x01) != 0;
    let section_number = data[6];
    let last_section_number = data[7];
    let pcr_pid = ((data[8] as u16 & 0x1F) << 8) | data[9] as u16;
    let program_info_length = (((data[10] as u16) & 0x0F) << 8) as usize | data[11] as usize;

    if (section_length as usize) < 9 + program_info_length + 4 {
        return Err(TsError::InvalidSectionLength(section_length));
    }

    let program_info_offset = 12;
    let streams_offset = program_info_offset + program_info_length;
    let streams_end = section_end - 4;

    Ok(ParsedPmtHeader {
        table_id,
        program_number,
        version_number,
        current_next_indicator,
        section_number,
        last_section_number,
        pcr_pid,
        program_info_offset,
        program_info_length,
        streams_offset,
        streams_end,
    })
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::*;
    use crate::PmtRef;

    /// Values where the standard differs from what the order of the names or
    /// other private assignments suggest.
    #[test]
    fn stream_types_follow_the_standard() {
        for (value, stream_type, video, audio) in [
            (0x1d, StreamType::TimedText, false, false),
            (0x25, StreamType::H265Temporal, true, false),
            (0x27, StreamType::Timeline, false, false),
            (0x34, StreamType::H266Temporal, true, false),
            (0x40, StreamType::Unknown(0x40), false, false),
            (0x87, StreamType::EAc3, false, true),
        ] {
            let parsed = StreamType::from(value);
            assert_eq!(parsed, stream_type);
            assert_eq!((parsed.is_video(), parsed.is_audio()), (video, audio));
        }
    }

    #[test]
    fn test_pmt_invalid_table_id() {
        let data = vec![
            0x01, 0x80, 0x0D, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        assert!(PmtRef::parse(data.into()).is_err());
    }

    #[test]
    fn test_pmt_basic_parsing() {
        // Example PMT with one H.264 video stream
        let data = vec![
            0x02, // Table ID
            0x80, // Section syntax indicator + section length high
            0x12, // Section length low (18 bytes total)
            0x00, 0x01, // Program number
            0x01, // Version 0 + current/next = 1
            0x00, // Section number
            0x00, // Last section number
            0xE1, 0x00, // PCR PID (0x100)
            0x00, 0x00, // Program info length (0)
            // Elementary stream
            0x1B, // Stream type (H.264)
            0xE1, 0x00, // Elementary PID (0x100)
            0x00, 0x00, // ES info length (0)
            // CRC32 placeholder
            0x00, 0x00, 0x00, 0x00,
        ];

        let pmt = PmtRef::parse(data.into()).unwrap();
        assert_eq!(pmt.table_id, 0x02);
        assert_eq!(pmt.program_number, 1);
        assert_eq!(pmt.pcr_pid, 0x100);
        let streams = pmt.streams().collect::<Result<Vec<_>>>().unwrap();
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].stream_type, StreamType::H264);
        assert_eq!(streams[0].elementary_pid, 0x100);
        assert!(streams[0].stream_type.is_video());
    }

    #[test]
    fn test_pmt_rejects_short_section_and_program_info_overlapping_crc() {
        // section_length = 9 (< 13 minimum for 9-byte PMT header + 4-byte CRC32).
        let short_section = [
            0x02, 0x80, 0x09, 0x00, 0x01, 0x01, 0x00, 0x00, 0xE1, 0x00, 0x00, 0x00,
        ];
        assert!(matches!(
            PmtRef::parse(Bytes::copy_from_slice(&short_section)),
            Err(TsError::InvalidSectionLength(9))
        ));

        // section_length = 13 (0 bytes left for descriptors/streams), but program_info_length = 2
        // overlaps the trailing CRC32.
        let overlapping_prog_info = [
            0x02, 0x80, 0x0D, 0x00, 0x01, 0x01, 0x00, 0x00, 0xE1, 0x00, 0x00, 0x02, 0xAA, 0xBB,
            0xCC, 0xDD,
        ];
        assert!(matches!(
            PmtRef::parse(Bytes::copy_from_slice(&overlapping_prog_info)),
            Err(TsError::InvalidSectionLength(13))
        ));
    }
}
