//! Exp-Golomb codes, which H.264 (9.1), H.265 (9.2) and H.266 (9.2) define
//! alike.
//!
//! ```
//! use bytes_util::{BitReader, BitWriter};
//! use expgolomb::{ReadExpGolomb, WriteExpGolomb};
//!
//! let mut bytes = Vec::new();
//! let mut writer = BitWriter::new(&mut bytes);
//! writer.ue(7);
//! writer.se(-3);
//! writer.align();
//!
//! let mut reader = BitReader::new(&bytes);
//! assert_eq!(reader.ue(), Ok(7));
//! assert_eq!(reader.se(), Ok(-3));
//! ```
#![cfg_attr(all(coverage_nightly, test), feature(coverage_attribute))]
#![deny(missing_docs)]
#![deny(unsafe_code)]

use bytes_util::{BitReader, BitWriter, Error, Result};

/// Reads Exp-Golomb codes.
pub trait ReadExpGolomb {
    /// `ue(v)`, whose values fit 32 bits: the longest code has 31 leading
    /// zeros.
    fn ue(&mut self) -> Result<u32>;

    /// `se(v)`.
    #[inline]
    fn se(&mut self) -> Result<i32> {
        let code = self.ue()?;
        // At most 2^31 - 1, because the code is at most 2^32 - 2.
        let magnitude = code.div_ceil(2) as i32;
        Ok(if code % 2 == 0 { -magnitude } else { magnitude })
    }

    /// `ue(v)` of the named element, which is at most `max`.
    #[inline]
    fn ue_max(&mut self, max: u32, element: &'static str) -> Result<u32> {
        let value = self.ue()?;
        if value > max {
            return Err(Error::Invalid(element));
        }
        Ok(value)
    }

    /// `ue(v)` of the named element, which is at most `max`.
    #[inline]
    fn ue_max_u8(&mut self, max: u8, element: &'static str) -> Result<u8> {
        self.ue_max(max.into(), element).map(|value| value as u8)
    }
}

impl ReadExpGolomb for BitReader<'_> {
    #[inline]
    fn ue(&mut self) -> Result<u32> {
        let zeros = self.leading_zeros(31)?;
        Ok((1 << zeros) - 1 + self.bits(zeros)?)
    }
}

/// Writes Exp-Golomb codes.
pub trait WriteExpGolomb {
    /// `ue(v)`.
    fn ue(&mut self, value: u32);

    /// `se(v)`.
    fn se(&mut self, value: i32) {
        let magnitude = value.unsigned_abs();
        self.ue(if value > 0 {
            2 * magnitude - 1
        } else {
            magnitude.saturating_mul(2)
        });
    }
}

impl WriteExpGolomb for BitWriter<'_> {
    fn ue(&mut self, value: u32) {
        // 32 bits and a carry for the largest value.
        let code = u64::from(value) + 1;
        let zeros = code.ilog2();
        self.bits(0, zeros);
        self.flag(true);
        self.bits(code as u32, zeros);
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    #[test]
    fn codes_follow_the_mapping_table_up_to_the_longest_one() {
        // 1 010 011 00100 00101, then padding.
        let codes = [0b1010_0110, 0b0100_0010, 0b1000_0000];
        let mut reader = BitReader::new(&codes);
        for value in [0, 1, 2, 3, 4] {
            assert_eq!(reader.ue(), Ok(value));
        }
        let mut reader = BitReader::new(&codes);
        for value in [0, 1, -1, 2, -2] {
            assert_eq!(reader.se(), Ok(value));
        }
        // 31 zeros, a one and 31 ones. Then 32 zeros, which no value uses.
        let longest = [0, 0, 0, 1, 0xff, 0xff, 0xff, 0xfe];
        assert_eq!(BitReader::new(&longest).ue(), Ok(u32::MAX - 1));
        assert_eq!(BitReader::new(&longest).se(), Ok(-i32::MAX));
        assert!(matches!(
            BitReader::new(&[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff]).ue(),
            Err(Error::Invalid(_))
        ));
        assert_eq!(BitReader::new(&[0b0010_0000]).ue(), Ok(3));
        assert_eq!(BitReader::new(&[1]).ue(), Err(Error::UnexpectedEnd));
        assert_eq!(
            BitReader::new(&[0b0100_0000]).ue_max(0, "element"),
            Err(Error::Invalid("element"))
        );
    }

    #[test]
    fn written_codes_read_back() {
        let unsigned = [0, 1, 2, 254, 255, 1 << 16, u32::MAX - 1];
        let signed = [0, 1, -1, 127, -128, i32::MAX, -i32::MAX];
        let mut out = Vec::new();
        let mut writer = BitWriter::new(&mut out);
        unsigned.iter().for_each(|&value| writer.ue(value));
        signed.iter().for_each(|&value| writer.se(value));
        writer.align();
        let mut reader = BitReader::new(&out);
        for value in unsigned {
            assert_eq!(reader.ue(), Ok(value));
        }
        for value in signed {
            assert_eq!(reader.se(), Ok(value));
        }
    }
}
