use av1::{Av1CodecConfigurationRecord, ObuType, SequenceHeader};
use h264::AvcDecoderConfigurationRecord;
use h265::HevcDecoderConfigurationRecord;
use h266::VvcDecoderConfigurationRecord;
use media_types::{ColourInfo, VideoGeometry};

use crate::Result;

/// A video codec with a decoder configuration record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    /// H.264, also known as AVC.
    H264,
    /// H.265, also known as HEVC.
    H265,
    /// H.266, also known as VVC.
    H266,
    /// AV1.
    Av1,
}

impl VideoCodec {
    /// The name that [`media_types::VideoCodecInfo`] uses for the codec.
    pub const fn name(self) -> &'static str {
        match self {
            Self::H264 => "AVC",
            Self::H265 => "HEVC",
            Self::H266 => "VVC",
            Self::Av1 => "AV1",
        }
    }
}

/// What a decoder configuration record says about its stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoConfig {
    /// The codec the record belongs to.
    pub codec: VideoCodec,
    /// The codec's profile number, unless a `vvcC` leaves it out.
    pub profile: Option<u8>,
    /// The codec's level number, unless a `vvcC` leaves it out.
    pub level: Option<u8>,
    /// Geometry from the first sequence parameter set or sequence header.
    /// `None` when the record has none or it is malformed, in which case the
    /// frames may still carry a usable one.
    pub geometry: Option<VideoGeometry>,
    /// Colour properties from the same header, if it has any. Those of H.266
    /// are not read.
    pub colour: Option<ColourInfo>,
}

impl VideoConfig {
    /// Reads the payload of an `avcC`, `hvcC`, `vvcC` or `av1C` box, which FLV
    /// sequence headers carry too.
    ///
    /// `vvcC` is a FullBox, so `record` starts after its version and flags.
    pub fn parse(codec: VideoCodec, record: &[u8]) -> Result<Self> {
        Ok(match codec {
            VideoCodec::H264 => {
                (&AvcDecoderConfigurationRecord::parse_partial(record)?.value).into()
            }
            VideoCodec::H265 => {
                (&HevcDecoderConfigurationRecord::parse_partial(record)?.value).into()
            }
            VideoCodec::H266 => {
                (&VvcDecoderConfigurationRecord::parse_partial(record)?.value).into()
            }
            VideoCodec::Av1 => (&Av1CodecConfigurationRecord::parse(record)?).into(),
        })
    }
}

impl From<&AvcDecoderConfigurationRecord<'_>> for VideoConfig {
    fn from(record: &AvcDecoderConfigurationRecord) -> Self {
        let sps = record
            .sps
            .first()
            .and_then(|nal| h264::Sps::parse_partial(nal).ok())
            .map(|partial| partial.value);
        Self {
            codec: VideoCodec::H264,
            profile: Some(record.profile_indication),
            level: Some(record.level_indication),
            geometry: sps.as_ref().map(h264::Sps::geometry),
            colour: sps.as_ref().and_then(h264::Sps::colour),
        }
    }
}

impl From<&HevcDecoderConfigurationRecord<'_>> for VideoConfig {
    fn from(record: &HevcDecoderConfigurationRecord) -> Self {
        let sps = record
            .first_unit(h265::NalUnitType::SPS)
            .and_then(|nal| h265::Sps::parse_partial(nal).ok())
            .map(|partial| partial.value);
        Self {
            codec: VideoCodec::H265,
            profile: Some(record.profile_tier_level.profile_idc),
            level: Some(record.profile_tier_level.level_idc),
            geometry: sps.as_ref().map(h265::Sps::geometry),
            colour: sps.as_ref().and_then(h265::Sps::colour),
        }
    }
}

impl From<&VvcDecoderConfigurationRecord<'_>> for VideoConfig {
    fn from(record: &VvcDecoderConfigurationRecord) -> Self {
        let ptl = record
            .native_ptl
            .as_ref()
            .map(|native| &native.profile_tier_level);
        Self {
            codec: VideoCodec::H266,
            profile: ptl.map(|ptl| ptl.profile_idc),
            level: ptl.map(|ptl| ptl.level_idc),
            geometry: record
                .first_unit(h266::NalUnitType::SPS)
                .and_then(|nal| h266::Sps::parse(nal).ok())
                .map(|sps| sps.geometry()),
            colour: None,
        }
    }
}

impl From<&Av1CodecConfigurationRecord<'_>> for VideoConfig {
    fn from(record: &Av1CodecConfigurationRecord) -> Self {
        let header = record
            .first_unit(ObuType::SEQUENCE_HEADER)
            .and_then(|obu| SequenceHeader::parse_partial(obu.payload).ok());
        Self {
            codec: VideoCodec::Av1,
            profile: Some(record.seq_profile),
            level: Some(record.seq_level_idx_0),
            geometry: header.as_ref().map(|header| header.value.geometry()),
            // The colours are at the end, so a damaged header has none.
            colour: header
                .filter(|header| header.error.is_none())
                .map(|header| header.value.color_config.colour),
        }
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    /// x264 with an HLG colour description, and its PPS.
    const H264_SPS: &str = "6764000aacd9420bf9701f70912094000003000400000300503c489658";
    const H264_PPS: &str = "68ebe3cb22c0";
    /// x265 Main 10 with an HLG colour description.
    const H265_SPS: &str = "42010102200000030090000003000003001ea0102049365959a4932bc07dc2448241\
        0000030001000003000a08";
    /// 1280x720 with the profile and level in the VPS.
    const H266_SPS: &str = "0079010c000a0200b450";
    /// Main at level 5.1 with BT.709 colours.
    const AV1_RECORD: &str = "810d0c000a0f0000006aefbfe1bc02199010101040";

    fn hex(digits: &str) -> Vec<u8> {
        let (pairs, odd) = digits.as_bytes().as_chunks::<2>();
        assert!(odd.is_empty());
        let digit = |byte: u8| (byte as char).to_digit(16).unwrap() as u8;
        pairs
            .iter()
            .map(|&[high, low]| digit(high) << 4 | digit(low))
            .collect()
    }

    fn avcc() -> Vec<u8> {
        let (sps, pps) = (hex(H264_SPS), hex(H264_PPS));
        let mut out = Vec::new();
        AvcDecoderConfigurationRecord::from_parameter_sets(&sps, &pps)
            .unwrap()
            .write(&mut out)
            .unwrap();
        out
    }

    fn hvcc() -> Vec<u8> {
        let sps = hex(H265_SPS);
        let mut out = Vec::new();
        HevcDecoderConfigurationRecord::from_parameter_sets(&[], &sps, &[])
            .unwrap()
            .write(&mut out)
            .unwrap();
        out
    }

    fn vvcc() -> Vec<u8> {
        let ptl = "0010 5f 01 03 53 80 00 0500 02d0 0000".replace(' ', "");
        hex(&format!("ff{ptl}018f0001000a{H266_SPS}"))
    }

    #[test]
    fn records_give_the_profile_the_level_and_the_geometry() {
        for (codec, record, profile, level, size) in [
            (VideoCodec::H264, avcc(), Some(100), Some(10), (128, 72)),
            (VideoCodec::H265, hvcc(), Some(2), Some(30), (128, 72)),
            (VideoCodec::H266, vvcc(), Some(1), Some(83), (1280, 720)),
            (
                VideoCodec::H266,
                hex(&format!("fe018f0001000a{H266_SPS}")),
                None,
                None,
                (1280, 720),
            ),
            (
                VideoCodec::Av1,
                hex(AV1_RECORD),
                Some(0),
                Some(13),
                (3840, 2160),
            ),
        ] {
            let config = VideoConfig::parse(codec, &record).unwrap();
            assert_eq!(
                (config.codec, config.profile, config.level),
                (codec, profile, level)
            );
            let coded = config.geometry.unwrap().coded;
            assert_eq!((coded.width, coded.height), size);
        }
    }

    #[test]
    fn records_without_a_usable_header_keep_the_profile() {
        for (codec, record, level) in [
            (VideoCodec::H264, "0164000affe000", 10),
            (VideoCodec::H264, "0164000affe100046764000a", 10),
            (
                VideoCodec::H265,
                "0102200000009000000000001ef000fcfdf8f800000f00",
                30,
            ),
            (VideoCodec::Av1, "810d0c00", 13),
            (VideoCodec::Av1, "810d0c002a02ffff", 13),
            (VideoCodec::Av1, "810d0c000a0f0000006aef", 13),
        ] {
            let config = VideoConfig::parse(codec, &hex(record)).unwrap();
            assert_eq!(config.level, Some(level), "{record}");
            assert_eq!((config.geometry, config.colour), (None, None), "{record}");
        }
        // An AV1 header that ends after the size still gives that.
        let config = VideoConfig::parse(VideoCodec::Av1, &hex("810d0c000a080000006aefbfe1bc"));
        let config = config.unwrap();
        assert_eq!(config.geometry, Some(VideoGeometry::new(3840, 2160)));
        assert_eq!(config.colour, None);
    }

    #[test]
    fn colours_tell_whether_the_video_is_hdr() {
        for (codec, record, [primaries, transfer, matrix], full_range, hdr) in [
            (VideoCodec::H264, avcc(), [9, 18, 9], true, true),
            (VideoCodec::H265, hvcc(), [9, 18, 9], true, true),
            // SVT-AV1: PQ, then the same in a reduced still picture header.
            (
                VideoCodec::Av1,
                hex("81004c000a0e0200000559bfc700be1424402610"),
                [9, 16, 9],
                true,
                true,
            ),
            (
                VideoCodec::Av1,
                hex("81004c000a0918157ffc0a12201208"),
                [9, 16, 9],
                false,
                true,
            ),
            // libaom: 4:2:2 at 12 bits, monochrome without a colour
            // description, and sRGB, which has no range flag.
            (
                VideoCodec::Av1,
                hex("814068000a0d4000000337f8e6d7cb40808251"),
                [2, 2, 9],
                false,
                false,
            ),
            (
                VideoCodec::Av1,
                hex("81005c000a0a0000000337f8e6d7cb50"),
                [2, 2, 2],
                true,
                false,
            ),
            (
                VideoCodec::Av1,
                hex("812000000a0d2000000337f8e6d7c9010d0020"),
                [1, 13, 0],
                true,
                false,
            ),
        ] {
            let colour = VideoConfig::parse(codec, &record).unwrap().colour.unwrap();
            let expected = ColourInfo {
                primaries,
                transfer,
                matrix,
                full_range,
            };
            assert_eq!(colour, expected, "{record:02x?}");
            assert_eq!(colour.is_hdr(), hdr);
        }
    }

    #[test]
    fn damaged_records_do_not_panic() {
        for (codec, mut record) in [
            (VideoCodec::H264, avcc()),
            (VideoCodec::H265, hvcc()),
            (VideoCodec::H266, vvcc()),
            (VideoCodec::Av1, hex(AV1_RECORD)),
        ] {
            for bit in 0..8 * record.len() {
                record[bit / 8] ^= 0x80 >> (bit % 8);
                let _ = VideoConfig::parse(codec, &record);
                let _ = VideoConfig::parse(codec, &record[..bit / 8]);
                record[bit / 8] ^= 0x80 >> (bit % 8);
            }
        }
    }
}
