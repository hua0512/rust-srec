use bytes_util::{BitReader, BitWriter, ByteReader, Partial, Result};
use h26x::{NalArray, check_record_version};

use crate::{NalUnitType, ProfileTierLevel, Sps};

/// `HEVCDecoderConfigurationRecord` (ISO/IEC 14496-15:2024 8.3.2.1): the payload
/// of an `hvcC` box, which FLV sequence headers carry too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HevcDecoderConfigurationRecord<'a> {
    /// What the SPSs say about the whole stream.
    pub profile_tier_level: ProfileTierLevel,
    /// `min_spatial_segmentation_idc`, or 0 when it is unknown.
    pub min_spatial_segmentation_idc: u16,
    /// `parallelismType`: 1 when slices allow parallel decoding, 2 for tiles, 3
    /// for wavefronts and 0 for a mix or when it is unknown.
    pub parallelism_type: u8,
    /// `chroma_format_idc`: 0 for monochrome, then 4:2:0, 4:2:2 and 4:4:4.
    pub chroma_format_idc: u8,
    /// `bit_depth_luma_minus8`
    pub bit_depth_luma_minus8: u8,
    /// `bit_depth_chroma_minus8`
    pub bit_depth_chroma_minus8: u8,
    /// `avgFrameRate` in frames per 256 seconds, or 0 when it is unknown.
    pub avg_frame_rate: u16,
    /// `constantFrameRate`: 1 for a constant frame rate, 2 when each temporal
    /// layer has one and 0 when neither is known.
    pub constant_frame_rate: u8,
    /// `numTemporalLayers`, or 0 when it is unknown.
    pub num_temporal_layers: u8,
    /// `temporalIdNested`: whether all SPSs have the
    /// `sps_temporal_id_nesting_flag`.
    pub temporal_id_nested: bool,
    /// `lengthSizeMinusOne`: the size of the length before each NAL unit in a
    /// sample, which is 1, 2 or 4 bytes.
    pub length_size_minus_one: u8,
    /// Parameter sets and SEI messages.
    pub arrays: Vec<NalArray<'a>>,
}

impl<'a> HevcDecoderConfigurationRecord<'a> {
    /// Bytes before `numOfArrays`.
    const HEADER_SIZE: usize = 22;

    /// Reads a record.
    pub fn parse(record: &'a [u8]) -> Result<Self> {
        Self::parse_partial(record)?.complete()
    }

    /// Reads a record like [`parse`](Self::parse). An error in the arrays keeps
    /// what comes before it.
    pub fn parse_partial(record: &'a [u8]) -> Result<Partial<Self>> {
        let mut reader = ByteReader::new(record);
        let mut header = BitReader::new(reader.take(Self::HEADER_SIZE)?);
        check_record_version(header.u8(8)?)?;
        let config = Self::read_header(&mut header)?;
        Ok(Partial::read(config, |config| {
            NalArray::read_all(&mut reader, 6, |_| false, &mut config.arrays)
        }))
    }

    /// Reads everything between the version and the arrays.
    fn read_header(reader: &mut BitReader) -> Result<Self> {
        /// Reads a field after its reserved bits.
        fn field(reader: &mut BitReader, reserved: u32, bits: u32) -> Result<u8> {
            reader.skip(reserved)?;
            reader.u8(bits)
        }
        Ok(Self {
            profile_tier_level: ProfileTierLevel::read(reader)?,
            min_spatial_segmentation_idc: reader.u16(16)? & 0xfff,
            parallelism_type: field(reader, 6, 2)?,
            chroma_format_idc: field(reader, 6, 2)?,
            bit_depth_luma_minus8: field(reader, 5, 3)?,
            bit_depth_chroma_minus8: field(reader, 5, 3)?,
            avg_frame_rate: reader.u16(16)?,
            constant_frame_rate: reader.u8(2)?,
            num_temporal_layers: reader.u8(3)?,
            temporal_id_nested: reader.flag()?,
            length_size_minus_one: reader.u8(2)?,
            arrays: Vec::new(),
        })
    }

    /// Describes a stream that has these parameter sets, each a NAL unit without
    /// a start code, and 4-byte NAL unit lengths.
    ///
    /// The arrays are marked as incomplete, so the stream may also have
    /// parameter sets in-band. The spatial segmentation, parallelism and frame
    /// rate read as unknown.
    pub fn from_parameter_sets(vps: &'a [u8], sps: &'a [u8], pps: &'a [u8]) -> Result<Self> {
        let parsed = Sps::parse_partial(sps)?.value;
        let array = |nal_unit_type: NalUnitType, nal| NalArray {
            array_completeness: false,
            nal_unit_type: nal_unit_type.0,
            nal_units: vec![nal],
        };
        Ok(Self {
            profile_tier_level: parsed.profile_tier_level,
            min_spatial_segmentation_idc: 0,
            parallelism_type: 0,
            chroma_format_idc: parsed.chroma_format_idc,
            bit_depth_luma_minus8: parsed.bit_depth_luma_minus8,
            bit_depth_chroma_minus8: parsed.bit_depth_chroma_minus8,
            avg_frame_rate: 0,
            constant_frame_rate: 0,
            num_temporal_layers: parsed.sps_max_sub_layers_minus1 + 1,
            temporal_id_nested: parsed.sps_temporal_id_nesting_flag,
            length_size_minus_one: 3,
            arrays: vec![
                array(NalUnitType::VPS, vps),
                array(NalUnitType::SPS, sps),
                array(NalUnitType::PPS, pps),
            ],
        })
    }

    /// Appends the record. On an error, `out` has part of it.
    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        let mut writer = BitWriter::new(out);
        // configurationVersion
        writer.bits(1, 8);
        self.profile_tier_level.write(&mut writer);
        // Each field after its reserved bits, which are set.
        for (reserved, field, bits) in [
            (4, self.min_spatial_segmentation_idc, 12),
            (6, self.parallelism_type.into(), 2),
            (6, self.chroma_format_idc.into(), 2),
            // Three bits hold every depth but 16.
            (5, self.bit_depth_luma_minus8.into(), 3),
            (5, self.bit_depth_chroma_minus8.into(), 3),
            (0, self.avg_frame_rate, 16),
            (0, self.constant_frame_rate.into(), 2),
            (0, self.num_temporal_layers.into(), 3),
            (0, self.temporal_id_nested.into(), 1),
            (0, self.length_size_minus_one.into(), 2),
        ] {
            writer.bits(u32::MAX, reserved);
            writer.bits(field.into(), bits);
        }
        NalArray::write_all(&self.arrays, |_| false, out)
    }

    /// The first unit of a type, if the record has one.
    pub fn first_unit(&self, nal_unit_type: NalUnitType) -> Option<&'a [u8]> {
        NalArray::first_unit(&self.arrays, nal_unit_type.0)
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    /// x265 Main at 1366x768.
    const SPS: &[u8] = b"\x42\x01\x01\x01\x60\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x78\
        \xa0\x02\xac\x80\x30\x1d\x79\x65\x66\x92\x4c\xaf\x0e\x68\x08\x00\x00\x03\x00\x08\x00\x00\
        \x03\x00\xc8\x40";
    const VPS: &[u8] = b"\x40\x01\x0c\x01";
    const PPS: &[u8] = b"\x44\x01\xc1\x72\xb4\x62\x40";
    /// What the record has before its arrays, for the SPS above.
    const HEADER: &[u8] =
        b"\x01\x01\x60\x00\x00\x00\x90\x00\x00\x00\x00\x00\x78\xf0\x00\xfc\xfd\xf8\xf8\x00\x00\x0f";

    #[test]
    fn record_from_parameter_sets_describes_the_sps() {
        let record = HevcDecoderConfigurationRecord::from_parameter_sets(VPS, SPS, PPS).unwrap();
        let mut out = Vec::new();
        record.write(&mut out).unwrap();
        let expected = [
            HEADER,
            &[3, 32, 0, 1, 0, 4],
            VPS,
            &[33, 0, 1, 0, SPS.len() as u8],
            SPS,
            &[34, 0, 1, 0, 7],
            PPS,
        ]
        .concat();
        assert_eq!(out, expected);
        assert_eq!(HevcDecoderConfigurationRecord::parse(&out), Ok(record));
    }

    #[test]
    fn reserved_values_and_unknown_arrays_are_kept() {
        // Every field set, constantFrameRate 3, then arrays with an unspecified
        // NAL unit type, with no units, and with SEI before the SPS.
        let record = [
            &[1][..],
            &[0xff; 14],
            &[0xff; 7],
            &[4, 0x3f, 0, 1, 0, 3, 0x42, 1, 1],
            &[0x21, 0, 0],
            &[0x27, 0, 1, 0, 2, 0x4e, 1],
            &[0xa1, 0, 2, 0, 3, 0x42, 1, 2, 0, 3, 0x42, 1, 3],
        ]
        .concat();
        let parsed = HevcDecoderConfigurationRecord::parse(&record).unwrap();
        assert_eq!(
            (parsed.constant_frame_rate, parsed.parallelism_type),
            (3, 3)
        );
        assert_eq!(
            parsed.first_unit(NalUnitType::SPS),
            Some(&b"\x42\x01\x02"[..])
        );
        assert!(parsed.arrays[3].array_completeness);
        let mut out = Vec::new();
        parsed.write(&mut out).unwrap();
        assert_eq!(out, record);
    }

    #[test]
    fn damaged_arrays_keep_what_comes_before_the_damage() {
        let arrays = [&[2, 33, 0, 3, 0, 44][..], SPS, &[0, 9, 0x42]].concat();
        let record = [HEADER, &arrays].concat();
        let partial = HevcDecoderConfigurationRecord::parse_partial(&record).unwrap();
        assert_eq!(partial.error, Some(crate::Error::UnexpectedEnd));
        assert_eq!(partial.value.profile_tier_level.level_idc, 120);
        assert_eq!(partial.value.first_unit(NalUnitType::SPS), Some(SPS));

        assert!(HevcDecoderConfigurationRecord::parse_partial(&record[..21]).is_err());
        let mut unknown_version = record;
        unknown_version[0] = 2;
        assert!(HevcDecoderConfigurationRecord::parse_partial(&unknown_version).is_err());
    }
}
