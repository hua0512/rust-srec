use crate::{Error, Result};

/// Reads bit fields, most significant bit first.
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    data: &'a [u8],
    /// Bytes of `data` that are in the cache or read.
    position: usize,
    /// The next `available` bits, left-aligned. The bits below them are zero.
    cache: u64,
    available: u32,
    /// Whether `data` is a NAL unit payload with emulation prevention bytes.
    escaped: bool,
    /// Consecutive zero bytes just before `position`.
    zeros: u32,
}

impl<'a> BitReader<'a> {
    /// Reads the bytes as they are.
    #[inline]
    pub const fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            position: 0,
            cache: 0,
            available: 0,
            escaped: false,
            zeros: 0,
        }
    }

    /// Reads the RBSP inside a NAL unit's payload: the 3 in each `00 00 03` is
    /// an `emulation_prevention_three_byte` and not part of the syntax
    /// (H.264 7.3.1, H.265 and H.266 7.3.1.1).
    #[inline]
    pub const fn rbsp(payload: &'a [u8]) -> Self {
        let mut reader = Self::new(payload);
        reader.escaped = true;
        reader
    }

    fn refill(&mut self) {
        while self.available <= 56 {
            let Some(&byte) = self.data.get(self.position) else {
                return;
            };
            self.position += 1;
            if self.escaped {
                if self.zeros >= 2 && byte == 3 {
                    self.zeros = 0;
                    continue;
                }
                self.zeros = if byte == 0 { self.zeros + 1 } else { 0 };
            }
            self.cache |= u64::from(byte) << (56 - self.available);
            self.available += 8;
        }
    }

    /// Drops `count` bits, no more than are available.
    #[inline]
    fn consume(&mut self, count: u32) {
        self.cache = self.cache.checked_shl(count).unwrap_or(0);
        self.available -= count;
    }

    /// An unsigned field of up to 32 bits.
    #[inline]
    pub fn bits(&mut self, count: u32) -> Result<u32> {
        debug_assert!(count <= 32);
        if count == 0 {
            return Ok(0);
        }
        if self.available < count {
            self.refill();
            if self.available < count {
                return Err(Error::UnexpectedEnd);
            }
        }
        let value = (self.cache >> (64 - count)) as u32;
        self.consume(count);
        Ok(value)
    }

    /// An unsigned field of up to 8 bits.
    #[inline]
    pub fn u8(&mut self, count: u32) -> Result<u8> {
        debug_assert!(count <= 8);
        self.bits(count).map(|value| value as u8)
    }

    /// An unsigned field of up to 16 bits.
    #[inline]
    pub fn u16(&mut self, count: u32) -> Result<u16> {
        debug_assert!(count <= 16);
        self.bits(count).map(|value| value as u16)
    }

    /// One bit.
    #[inline]
    pub fn flag(&mut self) -> Result<bool> {
        self.bits(1).map(|value| value != 0)
    }

    /// Skips any number of bits.
    pub fn skip(&mut self, mut count: u32) -> Result<()> {
        while count > 32 {
            self.bits(32)?;
            count -= 32;
        }
        self.bits(count).map(drop)
    }

    /// Skips to the next byte boundary. The cache is filled by whole bytes, so
    /// a partly read byte leaves a remainder in it.
    pub fn align(&mut self) {
        self.consume(self.available % 8);
    }

    /// The bytes from the next byte boundary on. Not for an
    /// [`rbsp`](Self::rbsp), whose bytes are not all in the cache.
    pub fn remaining(&self) -> &'a [u8] {
        debug_assert!(!self.escaped);
        &self.data[self.position - (self.available / 8) as usize..]
    }

    /// Reads zero bits and the one bit after them, and returns how many zero
    /// bits there were. More than `max` of them are an error.
    ///
    /// Variable-length codes start like this.
    #[inline]
    pub fn leading_zeros(&mut self, max: u32) -> Result<u32> {
        let mut count = 0u32;
        loop {
            if self.available < 32 {
                self.refill();
            }
            let zeros = self.cache.leading_zeros().min(self.available);
            count = count.saturating_add(zeros);
            if count > max {
                return Err(Error::Invalid("variable-length code"));
            }
            if zeros < self.available {
                self.consume(zeros + 1);
                return Ok(count);
            }
            if self.available == 0 {
                return Err(Error::UnexpectedEnd);
            }
            self.consume(zeros);
        }
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    #[test]
    fn reads_across_the_cache_and_reports_the_end() {
        let data: Vec<u8> = (0..12).collect();
        let mut reader = BitReader::new(&data);
        assert_eq!(reader.bits(4), Ok(0));
        assert_eq!(reader.bits(32), Ok(0x0001_0203 << 4));
        assert_eq!(reader.remaining(), &data[5..]);
        reader.align();
        assert_eq!(reader.remaining(), &data[5..]);
        assert_eq!(reader.bits(32), Ok(0x0506_0708));
        assert_eq!(reader.skip(25), Err(Error::UnexpectedEnd));
        let mut reader = BitReader::new(&data);
        assert_eq!(reader.skip(88), Ok(()));
        assert_eq!(reader.u8(8), Ok(11));
        assert_eq!(reader.bits(0), Ok(0));
        assert_eq!(reader.flag(), Err(Error::UnexpectedEnd));
    }

    #[test]
    fn leading_zeros_are_counted_past_the_cache() {
        let mut data = [0; 20];
        data[11] = 1;
        data[12] = 0x80;
        let mut reader = BitReader::new(&data);
        assert_eq!(reader.leading_zeros(u32::MAX), Ok(95));
        assert_eq!(reader.leading_zeros(0), Ok(0));
        assert_eq!(reader.leading_zeros(u32::MAX), Err(Error::UnexpectedEnd));
        // Too many zeros are an error before the end is known.
        for length in [5, 20] {
            assert!(matches!(
                BitReader::new(&[0; 20][..length]).leading_zeros(31),
                Err(Error::Invalid(_))
            ));
        }
        assert_eq!(
            BitReader::new(&[0; 3]).leading_zeros(31),
            Err(Error::UnexpectedEnd)
        );
    }

    #[test]
    fn only_rbsp_reading_drops_emulation_prevention_bytes() {
        let escaped = [0, 0, 3, 1, 0, 0, 0, 3, 3, 0, 3, 0, 0, 3];
        let read =
            |mut reader: BitReader| std::iter::from_fn(|| reader.u8(8).ok()).collect::<Vec<u8>>();
        assert_eq!(read(BitReader::new(&escaped)), escaped);
        assert_eq!(
            read(BitReader::rbsp(&escaped)),
            [0, 0, 1, 0, 0, 0, 3, 0, 3, 0, 0]
        );
    }
}
