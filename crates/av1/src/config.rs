use bytes_util::{BitReader, BitWriter, Error, Result};

use crate::{Obu, ObuType, obus};

/// `AV1CodecConfigurationRecord` (AV1-ISOBMFF 2.3.3): the payload of an `av1C`
/// box, which FLV sequence headers carry too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Av1CodecConfigurationRecord<'a> {
    /// `seq_profile`: 0 for Main, 1 for High and 2 for Professional.
    pub seq_profile: u8,
    /// `seq_level_idx_0`: the level of the first operating point.
    pub seq_level_idx_0: u8,
    /// `seq_tier_0`: whether the first operating point uses the High tier.
    pub seq_tier_0: bool,
    /// `high_bitdepth`: whether samples have more than 8 bits.
    pub high_bitdepth: bool,
    /// `twelve_bit`: whether samples have 12 bits.
    pub twelve_bit: bool,
    /// `monochrome`
    pub monochrome: bool,
    /// `chroma_subsampling_x`: whether chroma has half of the width.
    pub chroma_subsampling_x: bool,
    /// `chroma_subsampling_y`: whether chroma has half of the height.
    pub chroma_subsampling_y: bool,
    /// `chroma_sample_position`, as in
    /// [`ColorConfig`](crate::ColorConfig::chroma_sample_position).
    pub chroma_sample_position: u8,
    /// `hdr_wcg_idc`: 0 for a standard dynamic range, 1 for a wide colour gamut
    /// only, 2 for a high dynamic range too and 3 for no indication.
    ///
    /// Only an MPEG-2 TS descriptor has this. The bits are reserved in `av1C`.
    pub hdr_wcg_idc: Option<u8>,
    /// `initial_presentation_delay_minus_one`: how many samples to decode before
    /// the first one is presented, less one.
    pub initial_presentation_delay_minus_one: Option<u8>,
    /// `configOBUs`: the sequence header and metadata of the whole stream.
    pub config_obus: &'a [u8],
}

impl<'a> Av1CodecConfigurationRecord<'a> {
    /// Reads a record. The units in it are not checked.
    pub fn parse(record: &'a [u8]) -> Result<Self> {
        Self::read(record, false)
    }

    /// Reads an `AV1VideoDescriptor` (AV1 in MPEG-2 TS 2.1), which Enhanced RTMP
    /// can carry in place of the record. Units after the descriptor become the
    /// `config_obus`.
    pub fn parse_descriptor(descriptor: &'a [u8]) -> Result<Self> {
        /// `descriptor_tag` and `descriptor_length`.
        const HEADER: &[u8] = &[0x80, 4];

        let record = descriptor
            .strip_prefix(HEADER)
            .ok_or(Error::Invalid("AV1 video descriptor"))?;
        Self::read(record, true)
    }

    fn read(record: &'a [u8], in_descriptor: bool) -> Result<Self> {
        let mut reader = BitReader::new(record);
        // The marker bit, then version 1.
        if reader.u8(8)? != 0x81 {
            return Err(Error::Invalid("configuration record version"));
        }
        Ok(Self {
            seq_profile: reader.u8(3)?,
            seq_level_idx_0: reader.u8(5)?,
            seq_tier_0: reader.flag()?,
            high_bitdepth: reader.flag()?,
            twelve_bit: reader.flag()?,
            monochrome: reader.flag()?,
            chroma_subsampling_x: reader.flag()?,
            chroma_subsampling_y: reader.flag()?,
            chroma_sample_position: reader.u8(2)?,
            hdr_wcg_idc: in_descriptor.then_some(reader.u8(2)?),
            initial_presentation_delay_minus_one: {
                // A reserved bit, initial_presentation_delay_present, then the
                // value or reserved bits.
                let present = reader.u8(2)? & 1 != 0;
                present.then_some(reader.u8(4)?)
            },
            config_obus: reader.remaining(),
        })
    }

    /// Appends the record. In a descriptor, it follows the tag and the length.
    pub fn write(&self, out: &mut Vec<u8>) {
        let delay = self.initial_presentation_delay_minus_one;
        let mut writer = BitWriter::new(out);
        writer.bits(0x81, 8);
        writer.bits(self.seq_profile.into(), 3);
        writer.bits(self.seq_level_idx_0.into(), 5);
        writer.flag(self.seq_tier_0);
        writer.flag(self.high_bitdepth);
        writer.flag(self.twelve_bit);
        writer.flag(self.monochrome);
        writer.flag(self.chroma_subsampling_x);
        writer.flag(self.chroma_subsampling_y);
        writer.bits(self.chroma_sample_position.into(), 2);
        writer.bits(self.hdr_wcg_idc.unwrap_or(0).into(), 2);
        writer.bits(0, 1);
        writer.flag(delay.is_some());
        writer.bits(delay.unwrap_or(0).into(), 4);
        out.extend_from_slice(self.config_obus);
    }

    /// The first unit of a type before any malformed one.
    pub fn first_unit(&self, obu_type: ObuType) -> Option<Obu<'a>> {
        obus(self.config_obus)
            .map_while(Result::ok)
            .find(|obu| obu.obu_type == obu_type)
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    const SEQUENCE_HEADER: &[u8] =
        b"\x0a\x0f\x00\x00\x00\x6a\xef\xbf\xe1\xbc\x02\x19\x90\x10\x10\x10\x40";

    fn written(record: &Av1CodecConfigurationRecord) -> Vec<u8> {
        let mut out = Vec::new();
        record.write(&mut out);
        out
    }

    #[test]
    fn records_are_read_and_written_with_every_field() {
        let record = [&[0x81, 0x4d, 0xf6, 0x17], SEQUENCE_HEADER].concat();
        let expected = Av1CodecConfigurationRecord {
            seq_profile: 2,
            seq_level_idx_0: 13,
            seq_tier_0: true,
            high_bitdepth: true,
            twelve_bit: true,
            monochrome: true,
            chroma_subsampling_x: false,
            chroma_subsampling_y: true,
            chroma_sample_position: 2,
            hdr_wcg_idc: None,
            initial_presentation_delay_minus_one: Some(7),
            config_obus: SEQUENCE_HEADER,
        };
        let parsed = Av1CodecConfigurationRecord::parse(&record).unwrap();
        assert_eq!(parsed, expected);
        assert_eq!(written(&parsed), record);

        let short = Av1CodecConfigurationRecord::parse(&record[..3]);
        assert_eq!(short, Err(Error::UnexpectedEnd));
        // No marker, then version 2.
        for version in [0x01, 0x82] {
            assert!(Av1CodecConfigurationRecord::parse(&[version, 0, 0, 0]).is_err());
        }
    }

    #[test]
    fn only_descriptors_have_an_hdr_indication() {
        let record = [0x81, 0x0d, 0x0c, 0x80];
        let parsed = Av1CodecConfigurationRecord::parse(&record).unwrap();
        assert_eq!(parsed.hdr_wcg_idc, None);
        assert_eq!(written(&parsed), [0x81, 0x0d, 0x0c, 0]);

        let descriptor = [&[0x80, 4], &record[..], SEQUENCE_HEADER].concat();
        let parsed = Av1CodecConfigurationRecord::parse_descriptor(&descriptor).unwrap();
        assert_eq!(parsed.hdr_wcg_idc, Some(2));
        assert_eq!(parsed.config_obus, SEQUENCE_HEADER);
        assert_eq!(written(&parsed), descriptor[2..]);
        assert!(Av1CodecConfigurationRecord::parse_descriptor(&record).is_err());
    }

    #[test]
    fn units_are_found_until_a_malformed_one() {
        let metadata = [0x2a, 2, 0xff, 0xff];
        let first_unit = |config_obus: &[u8]| {
            let record = [&[0x81, 0x0d, 0x0c, 0], config_obus].concat();
            Av1CodecConfigurationRecord::parse(&record)
                .unwrap()
                .first_unit(ObuType::SEQUENCE_HEADER)
                .map(|obu| obu.payload.to_vec())
        };
        let payload = Some(SEQUENCE_HEADER[2..].to_vec());
        assert_eq!(first_unit(&[&metadata, SEQUENCE_HEADER].concat()), payload);
        assert_eq!(first_unit(&metadata), None);
        assert_eq!(first_unit(&SEQUENCE_HEADER[..9]), None);
        assert_eq!(first_unit(&[&[0x80], SEQUENCE_HEADER].concat()), None);
    }
}
