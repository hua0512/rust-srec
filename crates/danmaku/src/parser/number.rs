//! Locale-independent numeric parsing helpers for XML, JSON, and ASS fields.

use crate::model::{MAX_ASS_MS, TimeOffset, seconds_to_ms};

/// Parse a leading signed `i64` prefix from `s`, skipping leading ASCII whitespace.
///
/// Returns `Some((value, rest))` where `rest` is the unconsumed tail of `s`,
/// or `None` if no valid ASCII integer prefix is present or the value overflows `i64`.
#[inline]
pub fn parse_i64_prefix(s: &str) -> Option<(i64, &str)> {
    let trimmed = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let mut i = 0usize;
    if matches!(bytes[i], b'+' | b'-') {
        i += 1;
    }
    let digit_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == digit_start {
        return None;
    }

    let val = trimmed[..i].parse::<i64>().ok()?;
    Some((val, &trimmed[i..]))
}

/// Parse a leading signed `i32` prefix from `s`, skipping leading ASCII whitespace.
///
/// Returns `Some((value, rest))` where `rest` is the unconsumed tail of `s`,
/// or `None` if no valid ASCII integer prefix is present or the value overflows `i32`.
#[inline]
pub fn parse_i32_prefix(s: &str) -> Option<(i32, &str)> {
    let trimmed = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let mut i = 0usize;
    if matches!(bytes[i], b'+' | b'-') {
        i += 1;
    }
    let digit_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == digit_start {
        return None;
    }

    let val = trimmed[..i].parse::<i32>().ok()?;
    Some((val, &trimmed[i..]))
}

/// Parse a leading unsigned `u64` prefix from `s`, skipping leading ASCII whitespace.
///
/// Returns `Some((value, rest))` where `rest` is the unconsumed tail of `s`,
/// or `None` if no valid unsigned ASCII integer prefix is present or the value overflows `u64`.
#[inline]
pub fn parse_u64_prefix(s: &str) -> Option<(u64, &str)> {
    let trimmed = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let mut i = 0usize;
    if bytes[i] == b'+' {
        i += 1;
    }
    let digit_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == digit_start {
        return None;
    }

    let val = trimmed[..i].parse::<u64>().ok()?;
    Some((val, &trimmed[i..]))
}

/// Parse a leading locale-independent ASCII floating-point prefix from `s`,
/// skipping leading ASCII whitespace.
///
/// Supports optional sign, integer/fractional digits, and optional scientific exponent
/// (`e`/`E` with optional sign and digits). Rejects `NaN` and infinities.
#[inline]
pub fn parse_f64_prefix(s: &str) -> Option<(f64, &str)> {
    let trimmed = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() {
        return None;
    }

    let mut i = 0usize;
    if matches!(bytes[i], b'+' | b'-') {
        i += 1;
    }

    let int_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let has_int_digits = i > int_start;

    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let frac_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let has_frac_digits = i > frac_start;
        if !has_int_digits && !has_frac_digits {
            return None;
        }
    } else if !has_int_digits {
        return None;
    }

    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        let exp_pos = i;
        let mut j = i + 1;
        if j < bytes.len() && matches!(bytes[j], b'+' | b'-') {
            j += 1;
        }
        let exp_digit_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_digit_start {
            i = j;
        } else {
            i = exp_pos;
        }
    }

    let val = trimmed[..i].parse::<f64>().ok()?;
    if !val.is_finite() {
        return None;
    }
    Some((val, &trimmed[i..]))
}

/// Apply `offset` to `raw_secs` and convert to integer milliseconds clamped to `0..=MAX_ASS_MS`.
#[inline]
pub(crate) fn apply_time_offset_ms(raw_secs: f64, offset: TimeOffset) -> i64 {
    if !raw_secs.is_finite() {
        return 0;
    }
    let shifted = raw_secs + (offset.as_millis() as f64 / 1000.0);
    if !shifted.is_finite() || shifted <= 0.0 {
        0
    } else {
        seconds_to_ms(shifted).clamp(0, MAX_ASS_MS)
    }
}

/// Parse an ASS timestamp (`H:MM:SS.cc` or `H:MM:SS.mmm`) into milliseconds clamped to `0..=MAX_ASS_MS`.
///
/// Supports 1 or more hour digits, optional fractional seconds, and rounds sub-millisecond
/// digits (`>= 4` fractional digits) to the nearest millisecond.
pub fn parse_ass_time_ms(s: &str) -> Option<i64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut parts = trimmed.split(':');
    let hours_str = parts.next()?;
    let mins_str = parts.next()?;
    let secs_part = parts.next()?;
    if parts.next().is_some() {
        return None;
    }

    if hours_str.is_empty()
        || mins_str.is_empty()
        || !hours_str.bytes().all(|b| b.is_ascii_digit())
        || !mins_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let hours: u64 = hours_str.parse().ok()?;
    let mins: u64 = mins_str.parse().ok()?;

    let (secs_str, frac_str) = match secs_part.split_once('.') {
        Some((sec, frac)) => (sec, Some(frac)),
        None => (secs_part, None),
    };

    if secs_str.is_empty() || !secs_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs: u64 = secs_str.parse().ok()?;

    let frac_ms: u64 = match frac_str {
        None | Some("") => 0,
        Some(frac) => {
            if !frac.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let bytes = frac.as_bytes();
            match bytes.len() {
                1 => u64::from(bytes[0] - b'0') * 100,
                2 => u64::from(bytes[0] - b'0') * 100 + u64::from(bytes[1] - b'0') * 10,
                3 => {
                    u64::from(bytes[0] - b'0') * 100
                        + u64::from(bytes[1] - b'0') * 10
                        + u64::from(bytes[2] - b'0')
                }
                _ => {
                    let base = u64::from(bytes[0] - b'0') * 100
                        + u64::from(bytes[1] - b'0') * 10
                        + u64::from(bytes[2] - b'0');
                    let round_up = u64::from(bytes[3] >= b'5');
                    base + round_up
                }
            }
        }
    };

    let total_secs = hours
        .saturating_mul(3600)
        .saturating_add(mins.saturating_mul(60))
        .saturating_add(secs);
    let total_ms = total_secs.saturating_mul(1000).saturating_add(frac_ms);
    Some(total_ms.min(MAX_ASS_MS as u64) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_prefix_parsers_handle_signs_whitespace_and_tails() {
        assert_eq!(parse_i64_prefix("  -42abc"), Some((-42, "abc")));
        assert_eq!(parse_i64_prefix("+99"), Some((99, "")));
        assert_eq!(parse_i64_prefix("-"), None);

        assert_eq!(parse_i32_prefix(" 123,456"), Some((123, ",456")));
        assert_eq!(
            parse_u64_prefix(" 18446744073709551615!"),
            Some((u64::MAX, "!"))
        );
        assert_eq!(parse_u64_prefix("-1"), None);

        let (v, tail) = parse_f64_prefix("  -12.5e2px").unwrap();
        assert!((v - (-1250.0)).abs() < 1e-9);
        assert_eq!(tail, "px");

        let (v2, tail2) = parse_f64_prefix("123end").unwrap();
        assert!((v2 - 123.0).abs() < 1e-9);
        assert_eq!(tail2, "end");

        let (v3, tail3) = parse_f64_prefix(".25,rest").unwrap();
        assert!((v3 - 0.25).abs() < 1e-9);
        assert_eq!(tail3, ",rest");

        assert_eq!(parse_f64_prefix("."), None);
        assert_eq!(parse_f64_prefix("NaN"), None);

        assert_eq!(apply_time_offset_ms(1.5, TimeOffset::ZERO), 1500);
        assert_eq!(apply_time_offset_ms(1.5, TimeOffset::from_millis(-5000)), 0);
        assert_eq!(
            apply_time_offset_ms(-2.0, TimeOffset::from_millis(5000)),
            3000
        );
        assert_eq!(apply_time_offset_ms(1e12, TimeOffset::ZERO), MAX_ASS_MS);
        assert_eq!(
            apply_time_offset_ms(f64::NAN, TimeOffset::from_millis(1000)),
            0
        );
    }

    #[test]
    fn ass_timestamp_parses_centiseconds_milliseconds_and_rounds_sub_ms() {
        assert_eq!(parse_ass_time_ms("0:00:00.00"), Some(0));
        assert_eq!(parse_ass_time_ms("1:02:03.45"), Some(3_723_450));
        assert_eq!(parse_ass_time_ms("0:01:02.345"), Some(62_345));
        assert_eq!(parse_ass_time_ms("0:00:01.9996"), Some(2_000));
        assert_eq!(parse_ass_time_ms("0:00:01.2344"), Some(1_234));
        assert_eq!(parse_ass_time_ms("0:00:05.5"), Some(5_500));
        assert_eq!(parse_ass_time_ms("0:00:05"), Some(5_000));
        assert_eq!(parse_ass_time_ms("bad"), None);
        assert_eq!(parse_ass_time_ms("0:00"), None);
    }
}
