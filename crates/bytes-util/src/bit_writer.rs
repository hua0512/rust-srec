/// Writes bit fields, most significant bit first, to the end of a `Vec`.
///
/// Whole bytes are written as soon as they are complete. [`align`](Self::align)
/// writes the last one.
#[derive(Debug)]
pub struct BitWriter<'a> {
    out: &'a mut Vec<u8>,
    /// The bits that do not fill a byte yet, right-aligned.
    pending: u64,
    pending_bits: u32,
    /// Whether to insert emulation prevention bytes.
    escaped: bool,
    /// Consecutive zero bytes at the end of what was written.
    zeros: u32,
}

impl<'a> BitWriter<'a> {
    /// Writes the bytes as they are.
    pub const fn new(out: &'a mut Vec<u8>) -> Self {
        Self {
            out,
            pending: 0,
            pending_bits: 0,
            escaped: false,
            zeros: 0,
        }
    }

    /// Writes an RBSP as a NAL unit's payload, with the
    /// `emulation_prevention_three_byte`s that it needs (H.264 7.4.1).
    pub const fn rbsp(out: &'a mut Vec<u8>) -> Self {
        let mut writer = Self::new(out);
        writer.escaped = true;
        writer
    }

    /// The low `count` bits of `value`, up to 32.
    pub fn bits(&mut self, value: u32, count: u32) {
        debug_assert!(count <= 32);
        let mask = (1u64 << count) - 1;
        self.pending = self.pending << count | u64::from(value) & mask;
        self.pending_bits += count;
        while self.pending_bits >= 8 {
            self.pending_bits -= 8;
            self.byte((self.pending >> self.pending_bits) as u8);
        }
    }

    fn byte(&mut self, byte: u8) {
        if self.escaped {
            if self.zeros >= 2 && byte <= 3 {
                self.out.push(3);
                self.zeros = 0;
            }
            self.zeros = if byte == 0 { self.zeros + 1 } else { 0 };
        }
        self.out.push(byte);
    }

    /// One bit.
    pub fn flag(&mut self, value: bool) {
        self.bits(value.into(), 1);
    }

    /// Whether `value` is present, and then `value` if it is.
    pub fn optional<T>(&mut self, value: Option<T>, write: impl FnOnce(&mut Self, T)) {
        self.flag(value.is_some());
        if let Some(value) = value {
            write(self, value);
        }
    }

    /// Fills the last byte with zero bits and writes it.
    pub fn align(&mut self) {
        self.bits(0, (8 - self.pending_bits % 8) % 8);
    }

    /// `rbsp_trailing_bits()`: a one bit, then zeros up to the byte boundary.
    pub fn trailing_bits(&mut self) {
        self.flag(true);
        self.align();
    }
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;
    use crate::BitReader;

    #[test]
    fn fields_are_packed_and_masked() {
        let mut out = vec![0xaa];
        let mut writer = BitWriter::new(&mut out);
        writer.bits(0xff5, 4);
        writer.bits(0x1234_5678, 32);
        writer.optional(Some(3), |writer, value| writer.bits(value, 2));
        writer.optional(None::<()>, |_, ()| unreachable!());
        writer.trailing_bits();
        assert_eq!(out, [0xaa, 0x51, 0x23, 0x45, 0x67, 0x8e, 0x80]);
    }

    #[test]
    fn rbsp_writing_escapes_what_rbsp_reading_unescapes() {
        let payload = [0, 0, 0, 0, 0, 1, 0, 0, 2, 0, 0, 3, 0, 0, 4, 0, 3, 5];
        let mut out = Vec::new();
        let mut writer = BitWriter::rbsp(&mut out);
        for byte in payload {
            writer.bits(byte.into(), 8);
        }
        assert_eq!(
            out,
            [
                0, 0, 3, 0, 0, 3, 0, 1, 0, 0, 3, 2, 0, 0, 3, 3, 0, 0, 4, 0, 3, 5
            ]
        );
        let mut reader = BitReader::rbsp(&out);
        for byte in payload {
            assert_eq!(reader.u8(8), Ok(byte));
        }
    }
}
