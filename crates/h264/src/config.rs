use bytes_util::{ByteReader, Partial, Result};
use h26x::{check_record_version, read_nal_unit, write_nal_unit};

use crate::Sps;

/// `AVCDecoderConfigurationRecord` (ISO/IEC 14496-15:2024 5.3.3.1): the payload
/// of an `avcC` box, which FLV sequence headers carry too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvcDecoderConfigurationRecord<'a> {
    /// `AVCProfileIndication`: the `profile_idc` of the SPSs.
    pub profile_indication: u8,
    /// `profile_compatibility`: the constraint flags of the SPSs.
    pub profile_compatibility: u8,
    /// `AVCLevelIndication`: the `level_idc` of the SPSs.
    pub level_indication: u8,
    /// `lengthSizeMinusOne`: the size of the length before each NAL unit in a
    /// sample, which is 1, 2 or 4 bytes.
    pub length_size_minus_one: u8,
    /// Sequence parameter sets, as NAL units without start codes.
    pub sps: Vec<&'a [u8]>,
    /// Picture parameter sets, as NAL units without start codes.
    pub pps: Vec<&'a [u8]>,
    /// The sample format, which records of the High profiles end with. Some
    /// writers leave it out.
    pub high_profile: Option<AvcHighProfileFields<'a>>,
}

/// The end of a record for profiles other than Baseline, Main and Extended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvcHighProfileFields<'a> {
    /// `chroma_format`: 0 for monochrome, then 4:2:0, 4:2:2 and 4:4:4.
    pub chroma_format_idc: u8,
    /// `bit_depth_luma_minus8`
    pub bit_depth_luma_minus8: u8,
    /// `bit_depth_chroma_minus8`
    pub bit_depth_chroma_minus8: u8,
    /// `sequenceParameterSetExtNALUnit`s, which describe auxiliary pictures such
    /// as alpha.
    pub sps_extensions: Vec<&'a [u8]>,
}

impl<'a> AvcDecoderConfigurationRecord<'a> {
    /// Reads a record.
    pub fn parse(record: &'a [u8]) -> Result<Self> {
        Self::parse_partial(record)?.complete()
    }

    /// Reads a record like [`parse`](Self::parse). An error in the parameter
    /// sets keeps what comes before it.
    pub fn parse_partial(record: &'a [u8]) -> Result<Partial<Self>> {
        let mut reader = ByteReader::new(record);
        check_record_version(reader.u8()?)?;
        let config = Self {
            profile_indication: reader.u8()?,
            profile_compatibility: reader.u8()?,
            level_indication: reader.u8()?,
            length_size_minus_one: reader.u8()? & 3,
            sps: Vec::new(),
            pps: Vec::new(),
            high_profile: None,
        };
        let sps_count = reader.u8()? & 0x1f;
        Ok(Partial::read(config, |config| {
            read_nal_units(&mut reader, sps_count, &mut config.sps)?;
            let pps_count = reader.u8()?;
            read_nal_units(&mut reader, pps_count, &mut config.pps)?;
            if has_high_profile_fields(config.profile_indication) && !reader.remaining().is_empty()
            {
                let fields = config.high_profile.insert(AvcHighProfileFields {
                    chroma_format_idc: reader.u8()? & 3,
                    bit_depth_luma_minus8: reader.u8()? & 7,
                    bit_depth_chroma_minus8: reader.u8()? & 7,
                    sps_extensions: Vec::new(),
                });
                let count = reader.u8()?;
                read_nal_units(&mut reader, count, &mut fields.sps_extensions)?;
            }
            Ok(())
        }))
    }

    /// Describes a stream that has these parameter sets, each a NAL unit without
    /// a start code, and 4-byte NAL unit lengths.
    pub fn from_parameter_sets(sps: &'a [u8], pps: &'a [u8]) -> Result<Self> {
        let parsed = Sps::parse_partial(sps)?.value;
        Ok(Self {
            profile_indication: parsed.profile_idc,
            profile_compatibility: parsed.constraint_flags,
            level_indication: parsed.level_idc,
            length_size_minus_one: 3,
            sps: vec![sps],
            pps: vec![pps],
            high_profile: has_high_profile_fields(parsed.profile_idc).then(|| {
                AvcHighProfileFields {
                    chroma_format_idc: parsed.chroma_format_idc(),
                    bit_depth_luma_minus8: parsed.bit_depth_luma() - 8,
                    bit_depth_chroma_minus8: parsed.bit_depth_chroma() - 8,
                    sps_extensions: Vec::new(),
                }
            }),
        })
    }

    /// Appends the record. On an error, `out` has part of it.
    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        out.extend_from_slice(&[
            1,
            self.profile_indication,
            self.profile_compatibility,
            self.level_indication,
            // The bits above each narrow field are reserved and set.
            0xfc | self.length_size_minus_one,
        ]);
        write_nal_units(&self.sps, 0xe0, 0x1f, out)?;
        write_nal_units(&self.pps, 0, 0xff, out)?;
        if let Some(fields) = &self.high_profile {
            out.extend_from_slice(&[
                0xfc | fields.chroma_format_idc,
                0xf8 | fields.bit_depth_luma_minus8,
                0xf8 | fields.bit_depth_chroma_minus8,
            ]);
            write_nal_units(&fields.sps_extensions, 0, 0xff, out)?;
        }
        Ok(())
    }
}

const fn has_high_profile_fields(profile_indication: u8) -> bool {
    !matches!(profile_indication, 66 | 77 | 88)
}

fn read_nal_units<'a>(
    reader: &mut ByteReader<'a>,
    count: u8,
    units: &mut Vec<&'a [u8]>,
) -> Result<()> {
    for _ in 0..count {
        units.push(read_nal_unit(reader)?);
    }
    Ok(())
}

/// Appends a count of at most `max` with the `reserved` bits above it, then the
/// units.
fn write_nal_units(units: &[&[u8]], reserved: u8, max: u8, out: &mut Vec<u8>) -> Result<()> {
    let count = u8::try_from(units.len())
        .ok()
        .filter(|&count| count <= max)
        .ok_or(bytes_util::Error::Invalid("number of parameter sets"))?;
    out.push(reserved | count);
    units.iter().try_for_each(|nal| write_nal_unit(nal, out))
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    /// x264 High 4:2:2 at 10 bits, and its PPS.
    const SPS: &[u8] = b"\x67\x7a\x00\x1f\xb6\xcd\x94\x05\x00\x5b\xb0\x11\x00\x00\x03\x00\x01\x00\
        \x00\x03\x00\x32\x0f\x18\x31\x96";
    const PPS: &[u8] = b"\x68\xeb\xe3\xcb\x22\xc0";
    /// x264 Constrained Baseline.
    const BASELINE: &[u8] = b"\x67\x42\xc0\x1e\xd9\x00\xa0\x2f\xea\x6c\x04\x40\x00\x00\x03\x00\x40\
        \x00\x00\x0c\x83\xc5\x8b\x92";

    #[test]
    fn record_has_the_sample_format_of_the_high_profiles_only() {
        let write = |sps| {
            let mut out = Vec::new();
            AvcDecoderConfigurationRecord::from_parameter_sets(sps, PPS)
                .unwrap()
                .write(&mut out)
                .unwrap();
            out
        };
        let sets = |sps| [&[0, 26][..], sps, &[1, 0, 6], PPS].concat();
        assert_eq!(
            write(SPS),
            [
                &[1, 122, 0, 31, 0xff, 0xe1],
                &sets(SPS)[..],
                &[0xfe, 0xfa, 0xfa, 0]
            ]
            .concat()
        );
        let mut baseline = sets(BASELINE);
        baseline[1] = 24;
        assert_eq!(
            write(BASELINE),
            [&[1, 66, 0xc0, 30, 0xff, 0xe1], &baseline[..]].concat()
        );
    }

    #[test]
    fn record_with_every_part_is_written_as_it_was_read() {
        // 2-byte lengths, two SPSs, no PPS and an SPS extension.
        let record = [
            &[1, 122, 0, 31, 0xfd, 0xe2, 0, 26][..],
            SPS,
            &[0, 26],
            SPS,
            &[0, 0xfe, 0xfa, 0xfa, 1, 0, 3, 0x6d, 0x88, 0x80],
        ]
        .concat();
        let parsed = AvcDecoderConfigurationRecord::parse(&record).unwrap();
        assert_eq!(parsed.length_size_minus_one, 1);
        assert_eq!(parsed.sps, [SPS, SPS]);
        assert_eq!(
            parsed.high_profile.as_ref().unwrap().sps_extensions,
            [b"\x6d\x88\x80"]
        );
        let mut out = Vec::new();
        parsed.write(&mut out).unwrap();
        assert_eq!(out, record);
    }

    #[test]
    fn damaged_record_keeps_what_comes_before_the_damage() {
        let record = [&[1, 100, 0, 40, 0xff, 0xe2, 0, 26][..], SPS, &[0, 9, 0x67]].concat();
        let partial = AvcDecoderConfigurationRecord::parse_partial(&record).unwrap();
        assert_eq!(partial.value.level_indication, 40);
        assert_eq!(partial.value.sps, [SPS]);
        assert_eq!(partial.error, Some(crate::Error::UnexpectedEnd));
        assert!(AvcDecoderConfigurationRecord::parse(&record).is_err());

        // Without the counts, and with an unknown version.
        assert!(AvcDecoderConfigurationRecord::parse_partial(&record[..5]).is_err());
        assert!(AvcDecoderConfigurationRecord::parse_partial(&[2, 100, 0, 40, 255, 224]).is_err());
    }

    #[test]
    fn too_many_or_too_long_parameter_sets_are_errors() {
        let mut record = AvcDecoderConfigurationRecord::from_parameter_sets(SPS, PPS).unwrap();
        record.sps = vec![SPS; 32];
        assert!(record.write(&mut Vec::new()).is_err());
        let long = vec![0x67; 1 << 16];
        record.sps = vec![&long];
        assert!(record.write(&mut Vec::new()).is_err());
    }
}
