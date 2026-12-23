use bytes_util::{BitReader, ByteReader, Error, Partial, Result};
use h26x::NalArray;

use crate::{NalUnitType, ProfileTierLevel};

/// `VvcDecoderConfigurationRecord` (ISO/IEC 14496-15:2024 11.2.4.2), which FLV
/// sequence headers carry too. In a `vvcC` box it follows the version and flags
/// of the FullBox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VvcDecoderConfigurationRecord<'a> {
    /// `LengthSizeMinusOne`: the size of the length before each NAL unit in a
    /// sample, which is 1, 2 or 4 bytes.
    pub length_size_minus_one: u8,
    /// What the record says about the stream, which it can leave to the
    /// parameter sets.
    pub native_ptl: Option<NativePtl>,
    /// Parameter sets and SEI messages.
    pub arrays: Vec<NalArray<'a>>,
}

/// The output layer set that a track has, and its format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativePtl {
    /// `ols_idx`: the index of the output layer set.
    pub ols_idx: u16,
    /// `num_sublayers`
    pub num_sublayers: u8,
    /// `constant_frame_rate`: 1 for a constant frame rate, 2 when each temporal
    /// layer has one and 0 when neither is known.
    pub constant_frame_rate: u8,
    /// `chroma_format_idc`: 0 for monochrome, then 4:2:0, 4:2:2 and 4:4:4.
    pub chroma_format_idc: u8,
    /// `bit_depth_minus8`
    pub bit_depth_minus8: u8,
    /// The profile, tier and level.
    pub profile_tier_level: ProfileTierLevel,
    /// `max_picture_width`, before cropping.
    pub max_picture_width: u16,
    /// `max_picture_height`, before cropping.
    pub max_picture_height: u16,
    /// `avg_frame_rate` in frames per 256 seconds, or 0 when it is unknown.
    pub avg_frame_rate: u16,
}

impl<'a> VvcDecoderConfigurationRecord<'a> {
    /// Reads a record.
    pub fn parse(record: &'a [u8]) -> Result<Self> {
        Self::parse_partial(record)?.complete()
    }

    /// Reads a record like [`parse`](Self::parse). An error in the arrays keeps
    /// what comes before it.
    pub fn parse_partial(record: &'a [u8]) -> Result<Partial<Self>> {
        let mut reader = BitReader::new(record);
        reader.skip(5)?;
        let length_size_minus_one = reader.u8(2)?;
        // ptl_present_flag
        let native_ptl = if reader.flag()? {
            Some(NativePtl::read(&mut reader)?)
        } else {
            None
        };
        let config = Self {
            length_size_minus_one,
            native_ptl,
            arrays: Vec::new(),
        };
        let mut reader = ByteReader::new(reader.remaining());
        Ok(Partial::read(config, |config| {
            // An access unit has one of these units at most.
            let is_single = |unit| matches!(NalUnitType(unit), NalUnitType::OPI | NalUnitType::DCI);
            NalArray::read_all(&mut reader, 5, is_single, &mut config.arrays)
        }))
    }

    /// The first unit of a type, if the record has one.
    pub fn first_unit(&self, nal_unit_type: NalUnitType) -> Option<&'a [u8]> {
        NalArray::first_unit(&self.arrays, nal_unit_type.0)
    }
}

impl NativePtl {
    fn read(reader: &mut BitReader) -> Result<Self> {
        let ols_idx = reader.u16(9)?;
        let num_sublayers = reader.u8(3)?;
        let constant_frame_rate = reader.u8(2)?;
        let chroma_format_idc = reader.u8(2)?;
        let bit_depth_minus8 = reader.u8(3)?;
        reader.skip(5)?;
        // VvcPTLRecord
        reader.skip(2)?;
        // num_bytes_constraint_info, which counts the two flags before
        // general_constraint_info.
        let constraint_bits = (8 * reader.bits(6)?)
            .checked_sub(2)
            .ok_or(Error::Invalid("num_bytes_constraint_info"))?;
        let profile_tier_level =
            ProfileTierLevel::read(reader, num_sublayers, |reader| reader.skip(constraint_bits))?;
        Ok(Self {
            ols_idx,
            num_sublayers,
            constant_frame_rate,
            chroma_format_idc,
            bit_depth_minus8,
            profile_tier_level,
            max_picture_width: reader.u16(16)?,
            max_picture_height: reader.u16(16)?,
            avg_frame_rate: reader.u16(16)?,
        })
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    const SPS: &[u8] = b"\x00\x79\x01\x0c\x00\x0a\x02\x00\xb4\x50";
    /// Four sublayers of which two have a level, two sub-profiles, and 3792x2160
    /// at 30 frames per second.
    const PTL: &[u8] =
        b"\x00\x4a\x5f\x01\x43\x53\x80\xa0\x33\x43\x02\x12\x34\x56\x78\x9a\xbc\xde\xf0\
        \x0e\xd0\x08\x70\x1e\x00";

    /// DCI and OPI, which have no count, then two VPSs and the SPS.
    fn arrays() -> Vec<u8> {
        let before_sps = b"\x04\x8d\x00\x03\x00\x69\x01\x8c\x00\x02\x00\x61\x0e\x00\x02\x00\x02\
            \x00\x71\x00\x03\x00\x71\x01\x8f\x00\x01\x00\x0a";
        [before_sps, SPS].concat()
    }

    #[test]
    fn records_are_read_with_and_without_their_optional_parts() {
        let expected = NativePtl {
            ols_idx: 0,
            num_sublayers: 4,
            constant_frame_rate: 2,
            chroma_format_idc: 2,
            bit_depth_minus8: 2,
            profile_tier_level: ProfileTierLevel {
                profile_idc: 33,
                tier_flag: true,
                level_idc: 83,
                frame_only_constraint_flag: true,
                multilayer_enabled_flag: false,
                sublayer_level_idc: vec![Some(67), None, Some(51)],
                sub_profile_idc: vec![0x1234_5678, 0x9abc_def0],
            },
            max_picture_width: 3792,
            max_picture_height: 2160,
            avg_frame_rate: 30 * 256,
        };
        let arrays = arrays();
        for (record, ptl) in [
            ([&[0xff], PTL, &arrays].concat(), Some(expected)),
            ([&[0xfe][..], &arrays].concat(), None),
        ] {
            let parsed = VvcDecoderConfigurationRecord::parse(&record).unwrap();
            assert_eq!(
                (parsed.length_size_minus_one, &parsed.native_ptl),
                (3, &ptl)
            );
            assert_eq!(parsed.first_unit(NalUnitType::SPS), Some(SPS));
            let units: Vec<_> = parsed
                .arrays
                .iter()
                .map(|array| (array.array_completeness, array.nal_units.len()))
                .collect();
            assert_eq!(units, [(true, 1), (true, 1), (false, 2), (true, 1)]);
        }
    }

    #[test]
    fn damaged_arrays_keep_what_comes_before_the_damage() {
        let record = [&[0xff], PTL, &arrays()].concat();
        let shortened = &record[..record.len() - 1];
        let partial = VvcDecoderConfigurationRecord::parse_partial(shortened).unwrap();
        assert_eq!(partial.error, Some(Error::UnexpectedEnd));
        assert!(partial.value.native_ptl.is_some());
        assert!(partial.value.first_unit(NalUnitType::VPS).is_some());
        assert_eq!(partial.value.first_unit(NalUnitType::SPS), None);
        let error = VvcDecoderConfigurationRecord::parse_partial(&record[..PTL.len()]);
        assert_eq!(error, Err(Error::UnexpectedEnd));
    }
}
