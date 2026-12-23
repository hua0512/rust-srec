use std::sync::LazyLock;

use memchr::memmem::Finder;

/// Three-byte start code. A four-byte one is the same after a zero byte.
static START_CODE: LazyLock<Finder<'static>> = LazyLock::new(|| Finder::new(&[0, 0, 1]));

/// Iterates over the NAL units of a byte stream, the format that H.264, H.265
/// and H.266 each define in their Annex B. The units come without start codes
/// and the zero bytes around them.
///
/// The last unit ends with the data, so it may be incomplete when `data` is
/// part of a stream. Bytes before the first start code are skipped, and so are
/// empty units.
pub fn nal_units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let finder = &*START_CODE;
    let mut rest = finder.find(data).map(|at| &data[at + 3..]);
    std::iter::from_fn(move || {
        loop {
            let current = rest?;
            let end = finder.find(current);
            rest = end.map(|at| &current[at + 3..]);
            let unit = &current[..end.unwrap_or(current.len())];
            // A NAL unit never ends in a zero byte (H.264 7.4.1).
            if let Some(last) = unit.iter().rposition(|&byte| byte != 0) {
                return Some(&unit[..=last]);
            }
        }
    })
}

#[cfg(test)]
#[cfg_attr(all(test, coverage_nightly), coverage(off))]
mod tests {
    use super::*;

    #[test]
    fn splits_at_both_start_codes_and_trims_zero_bytes() {
        let stream = [
            0xff, 0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0, 0, 1, 0x68, 0, 2, 0, 0, 0, 0, 1, 0x65, 0, 0,
        ];
        let units: Vec<&[u8]> = nal_units(&stream).collect();
        assert_eq!(units, [&[0x67, 1][..], &[0x68, 0, 2], &[0x65]]);
        for stream in [&[][..], &[0, 0], &[0, 0, 1], &[0, 0, 2, 0x67], &[0; 9]] {
            assert_eq!(nal_units(stream).count(), 0, "{stream:?}");
        }
    }
}
