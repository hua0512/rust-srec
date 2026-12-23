use bytes_util::{ByteReader, Error, Result};

/// The NAL units of one type in an `hvcC` or `vvcC` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NalArray<'a> {
    /// Whether the stream has no other units of this type, neither in-band nor
    /// elsewhere in its container.
    pub array_completeness: bool,
    /// `NAL_unit_type`, as the codec numbers it.
    pub nal_unit_type: u8,
    /// The units, with their headers and without start codes.
    pub nal_units: Vec<&'a [u8]>,
}

impl<'a> NalArray<'a> {
    /// Reads the number of arrays and the arrays into `arrays`, where those and
    /// their units before an error stay.
    ///
    /// The type is in the low `type_bits` of the byte before an array. The
    /// record has no number of units for types that `is_single` tells.
    pub fn read_all(
        reader: &mut ByteReader<'a>,
        type_bits: u32,
        is_single: impl Fn(u8) -> bool,
        arrays: &mut Vec<Self>,
    ) -> Result<()> {
        for _ in 0..reader.u8()? {
            let header = reader.u8()?;
            let nal_unit_type = header & ((1 << type_bits) - 1);
            let count = if is_single(nal_unit_type) {
                1
            } else {
                reader.u16()?
            };
            let mut nal_units = Vec::new();
            let read = (0..count).try_for_each(|_| {
                nal_units.push(read_nal_unit(reader)?);
                Ok(())
            });
            arrays.push(Self {
                array_completeness: header & 0x80 != 0,
                nal_unit_type,
                nal_units,
            });
            read?;
        }
        Ok(())
    }

    /// Appends what [`read_all`](Self::read_all) reads.
    pub fn write_all(
        arrays: &[Self],
        is_single: impl Fn(u8) -> bool,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        let count =
            |units: usize| u16::try_from(units).map_err(|_| Error::Invalid("number of NAL units"));
        out.push(u8::try_from(arrays.len()).map_err(|_| Error::Invalid("number of NAL arrays"))?);
        for array in arrays {
            out.push(u8::from(array.array_completeness) << 7 | array.nal_unit_type);
            if !is_single(array.nal_unit_type) {
                out.extend_from_slice(&count(array.nal_units.len())?.to_be_bytes());
            } else if array.nal_units.len() != 1 {
                return Err(Error::Invalid("number of NAL units"));
            }
            for nal in &array.nal_units {
                write_nal_unit(nal, out)?;
            }
        }
        Ok(())
    }

    /// The first unit of a type, if the record has one.
    pub fn first_unit(arrays: &[Self], nal_unit_type: u8) -> Option<&'a [u8]> {
        arrays
            .iter()
            .filter(|array| array.nal_unit_type == nal_unit_type)
            .find_map(|array| array.nal_units.first().copied())
    }
}

/// Reads a NAL unit after its 16-bit length, as configuration records store it.
pub fn read_nal_unit<'a>(reader: &mut ByteReader<'a>) -> Result<&'a [u8]> {
    let length = reader.u16()?;
    reader.take(length.into())
}

/// Appends a NAL unit after its 16-bit length.
pub fn write_nal_unit(nal: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let length = u16::try_from(nal.len()).map_err(|_| Error::Invalid("NAL unit length"))?;
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(nal);
    Ok(())
}

/// Checks the `configurationVersion` of an `avcC` or `hvcC` record. Encoders
/// that follow the drafts of ISO/IEC 14496-15:2013 write 0 for the same layout.
pub fn check_record_version(version: u8) -> Result<()> {
    if version > 1 {
        return Err(Error::Invalid("configuration record version"));
    }
    Ok(())
}
