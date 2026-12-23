use bytes_util::{ByteReader, Error, Result};

/// `obu_type` (6.2.2). The values without a name are reserved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObuType(pub u8);

impl ObuType {
    /// Sequence header
    pub const SEQUENCE_HEADER: Self = Self(1);
    /// Temporal delimiter
    pub const TEMPORAL_DELIMITER: Self = Self(2);
    /// Frame header
    pub const FRAME_HEADER: Self = Self(3);
    /// Tile group
    pub const TILE_GROUP: Self = Self(4);
    /// Metadata
    pub const METADATA: Self = Self(5);
    /// Frame header and tile group in one unit
    pub const FRAME: Self = Self(6);
    /// Copy of an earlier frame header
    pub const REDUNDANT_FRAME_HEADER: Self = Self(7);
    /// Tile list for large scale tile decoding
    pub const TILE_LIST: Self = Self(8);
    /// Padding
    pub const PADDING: Self = Self(15);

    /// Whether the specification does not define the type. Decoders skip such
    /// units.
    pub const fn is_reserved(self) -> bool {
        matches!(self.0, 0 | 9..=14)
    }
}

/// The layer that a unit belongs to (5.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObuExtension {
    /// `temporal_id`, 0 to 7.
    pub temporal_id: u8,
    /// `spatial_id`, 0 to 3.
    pub spatial_id: u8,
}

/// An open bitstream unit (5.3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Obu<'a> {
    /// `obu_type`
    pub obu_type: ObuType,
    /// The extension header, if the unit has one.
    pub extension: Option<ObuExtension>,
    /// The bytes after the header and the size.
    pub payload: &'a [u8],
}

impl<'a> Obu<'a> {
    /// Reads a unit. One without a size takes all that remains.
    #[inline]
    fn read(reader: &mut ByteReader<'a>) -> Result<Self> {
        let header = reader.u8()?;
        if header & 0x80 != 0 {
            return Err(Error::Invalid("obu_forbidden_bit"));
        }
        // obu_extension_flag
        let extension = if header & 4 != 0 {
            let extension = reader.u8()?;
            Some(ObuExtension {
                temporal_id: extension >> 5,
                spatial_id: extension >> 3 & 3,
            })
        } else {
            None
        };
        // obu_has_size_field
        let size = if header & 2 != 0 {
            read_leb128(reader)? as usize
        } else {
            reader.remaining().len()
        };
        Ok(Self {
            obu_type: ObuType(header >> 3 & 0xf),
            extension,
            payload: reader.take(size)?,
        })
    }

    /// Appends the unit with its size.
    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        let size = u32::try_from(self.payload.len()).map_err(|_| Error::Invalid("obu_size"))?;
        let has_extension = u8::from(self.extension.is_some());
        out.push((self.obu_type.0 & 0xf) << 3 | has_extension << 2 | 2);
        if let Some(extension) = self.extension {
            out.push(extension.temporal_id << 5 | (extension.spatial_id & 3) << 3);
        }
        write_leb128(size, out);
        out.extend_from_slice(self.payload);
        Ok(())
    }
}

/// Iterates over the units of a low-overhead bitstream (5.2), an MP4 sample or
/// the `configOBUs` of an `av1C` record.
///
/// A unit without a size extends to the end of `data`, which containers allow
/// for the last one. The iterator ends after the first error.
pub fn obus(data: &[u8]) -> impl Iterator<Item = Result<Obu<'_>>> {
    let mut reader = ByteReader::new(data);
    std::iter::from_fn(move || {
        if reader.remaining().is_empty() {
            return None;
        }
        let obu = Obu::read(&mut reader);
        if obu.is_err() {
            reader = ByteReader::new(&[]);
        }
        Some(obu)
    })
}

/// `leb128()` (4.10.5), whose values fit 32 bits.
#[inline]
fn read_leb128(reader: &mut ByteReader) -> Result<u32> {
    let mut value = 0;
    for shift in (0..56).step_by(7) {
        let byte = reader.u8()?;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return u32::try_from(value).map_err(|_| Error::Invalid("leb128 value"));
        }
    }
    Err(Error::Invalid("leb128 value"))
}

/// Appends a `leb128()` (4.10.5) in as few bytes as it needs.
pub fn write_leb128(mut value: u32, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// The number of bytes that [`write_leb128`] appends.
pub const fn leb128_size(value: u32) -> usize {
    let bits = u32::BITS - value.leading_zeros();
    if bits == 0 {
        1
    } else {
        bits.div_ceil(7) as usize
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    #[test]
    fn units_have_optional_extensions_and_sizes_and_ignored_reserved_bits() {
        // A temporal delimiter with its reserved bit set, metadata with an
        // extension whose reserved bits are set, then a frame without a size.
        let sample = [0x13, 0, 0x2e, 0x4f, 2, 7, 8, 0x30, 1, 2, 3];
        let units: Vec<Obu> = obus(&sample).collect::<Result<_>>().unwrap();
        let extension = ObuExtension {
            temporal_id: 2,
            spatial_id: 1,
        };
        let unit = |obu_type, extension, payload| Obu {
            obu_type,
            extension,
            payload,
        };
        assert_eq!(
            units,
            [
                unit(ObuType::TEMPORAL_DELIMITER, None, &[]),
                unit(ObuType::METADATA, Some(extension), &[7, 8]),
                unit(ObuType::FRAME, None, &[1, 2, 3]),
            ]
        );

        let mut written = Vec::new();
        for unit in units {
            unit.write(&mut written).unwrap();
        }
        assert_eq!(written, [0x12, 0, 0x2e, 0x48, 2, 7, 8, 0x32, 3, 1, 2, 3]);
    }

    #[test]
    fn malformed_units_end_the_iteration_with_an_error() {
        // The forbidden bit, a missing extension, a missing size, a size past
        // the end, one over 32 bits and one that never ends.
        for (data, error) in [
            (&[0x92, 0][..], Error::Invalid("obu_forbidden_bit")),
            (&[0x36], Error::UnexpectedEnd),
            (&[0x32], Error::UnexpectedEnd),
            (&[0x32, 0x80], Error::UnexpectedEnd),
            (&[0x32, 3, 1, 2], Error::UnexpectedEnd),
            (
                &[0x32, 0xff, 0xff, 0xff, 0xff, 0x7f],
                Error::Invalid("leb128 value"),
            ),
            (
                &[0x32, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0],
                Error::Invalid("leb128 value"),
            ),
        ] {
            let units: Vec<_> = obus(data).collect();
            assert_eq!(units, [Err(error)], "{data:02x?}");
        }
    }

    #[test]
    fn leb128_values_are_written_in_as_few_bytes_as_they_need() {
        for (value, bytes) in [
            (0, &[0][..]),
            (0x7f, &[0x7f]),
            (0x80, &[0x80, 1]),
            (0x3fff, &[0xff, 0x7f]),
            (0x4000, &[0x80, 0x80, 1]),
            (u32::MAX, &[0xff, 0xff, 0xff, 0xff, 0x0f]),
        ] {
            let mut out = Vec::new();
            write_leb128(value, &mut out);
            assert_eq!(out, bytes);
            assert_eq!(leb128_size(value), bytes.len());
            assert_eq!(read_leb128(&mut ByteReader::new(bytes)), Ok(value));
        }
        // More bytes than needed are allowed.
        let mut reader = ByteReader::new(&[0x81, 0x80, 0]);
        assert_eq!(read_leb128(&mut reader), Ok(1));
    }
}
