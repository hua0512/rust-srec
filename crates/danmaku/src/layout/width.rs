//! Dual-mode danmaku text width and multi-line height estimator.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::config::WidthMode;

/// Full-width (CJK / emoji) glyph advance in thousandths of ASS `text_height`.
///
/// In libass, ASS `\fs` is the cell height including ascender/descender padding, so a CJK
/// ideograph advance in sans-serif CJK UI fonts (e.g. Microsoft YaHei at `\fs38`) is
/// approximately `0.84 * text_height` (`~32 px`), closely matching DanmakuFactory's `1 / 1.2`
/// (`0.8333`) factor on pure CJK strings while allowing realistic half-width ASCII advances.
const FULL_WIDTH_MILLI: u64 = 840;

/// Half-width non-ASCII glyph advance in thousandths of `text_height` (`0.56 * 840 ≈ 470`).
const HALF_WIDTH_MILLI: u64 = 470;

/// Proportional ASCII glyph advances in thousandths of `text_height`, calibrated to
/// `0.84 *` typical sans-serif UI proportions (`Microsoft YaHei` / `Segoe UI` / `Noto Sans`).
const ASCII_WIDTH_MILLI: [u16; 128] = build_ascii_width_table();

const fn build_ascii_width_table() -> [u16; 128] {
    let mut table = [470u16; 128];
    let mut i = 0usize;
    while i < 128 {
        table[i] = match i as u8 {
            0x00..=0x1F | 0x7F => 0,
            b'i' | b'l' | b'!' | b'.' | b',' | b':' | b';' | b'\'' | b'|' => 235,
            b' ' | b'I' | b'j' | b't' | b'f' | b'r' | b'(' | b')' | b'[' | b']' | b'{' | b'}'
            | b'/' | b'\\' | b'-' => 302,
            b'm' | b'w' => 689,
            b'M' | b'W' | b'@' | b'%' => 739,
            b'A'..=b'Z' => 571,
            _ => 470,
        };
        i += 1;
    }
    table
}

/// Estimated pixel dimensions and visual line count of a rendered danmaku string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextMetrics {
    /// Estimated maximum rendered line width in pixels (`>= 0`).
    pub width: i32,
    /// Total rendered vertical height including `line_spacing` (`>= 1`).
    pub total_height: i32,
    /// Number of visual lines (`>= 1`).
    pub line_count: usize,
}

/// Estimate the rendered pixel width, total vertical height, and line count of `text`.
///
/// When `user_prefix` is `Some` and non-empty, its rendered width (plus `": "` in proportional
/// mode) is added to the first line.
pub fn estimate_dimensions(
    text: &str,
    user_prefix: Option<&str>,
    text_height: i32,
    line_spacing: i32,
    mode: WidthMode,
) -> TextMetrics {
    let h = text_height.max(1);

    match mode {
        WidthMode::LegacyCompat => {
            let count = text.chars().count() + user_prefix.map_or(0, |user| user.chars().count());
            let width = ((count as f64 * h as f64) / 1.2).floor();
            let width_i32 = if width >= i32::MAX as f64 {
                i32::MAX
            } else {
                width.max(0.0) as i32
            };
            let total_height = h.saturating_add(line_spacing).max(1);
            TextMetrics {
                width: width_i32,
                total_height,
                line_count: 1,
            }
        }
        WidthMode::Proportional => {
            let prefix_milli = match user_prefix {
                Some(user) if !user.is_empty() => {
                    measure_line_milli(user) + measure_line_milli(": ")
                }
                _ => 0,
            };

            let mut max_milli = 0u64;
            let mut line_count = 0usize;

            for line in split_ass_lines(text) {
                let mut line_milli = measure_line_milli(line);
                if line_count == 0 {
                    line_milli = line_milli.saturating_add(prefix_milli);
                }
                if line_milli > max_milli {
                    max_milli = line_milli;
                }
                line_count += 1;
            }

            let line_count = line_count.max(1);
            let scaled = max_milli.saturating_mul(h as u64).saturating_add(500) / 1000;
            let width = i32::try_from(scaled).unwrap_or(i32::MAX);
            let total_height = i32::try_from(line_count)
                .unwrap_or(i32::MAX)
                .saturating_mul(h)
                .saturating_add(line_spacing)
                .max(1);

            TextMetrics {
                width,
                total_height,
                line_count,
            }
        }
    }
}

/// Split text on `\r\n`, `\n`, and bare `\r` to match ASS `\N` line breaks produced on output.
fn split_ass_lines(text: &str) -> impl Iterator<Item = &str> {
    AssLineSplit {
        remaining: Some(text),
    }
}

struct AssLineSplit<'a> {
    remaining: Option<&'a str>,
}

impl<'a> Iterator for AssLineSplit<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        let s = self.remaining?;
        let bytes = s.as_bytes();
        for (idx, &b) in bytes.iter().enumerate() {
            if b == b'\n' {
                self.remaining = Some(&s[idx + 1..]);
                return Some(&s[..idx]);
            }
            if b == b'\r' {
                let next_start = if idx + 1 < bytes.len() && bytes[idx + 1] == b'\n' {
                    idx + 2
                } else {
                    idx + 1
                };
                self.remaining = Some(&s[next_start..]);
                return Some(&s[..idx]);
            }
        }
        self.remaining = None;
        Some(s)
    }
}

/// Measure a single visual line in thousandths of `text_height`.
#[inline]
fn measure_line_milli(line: &str) -> u64 {
    if line.is_empty() {
        return 0;
    }

    // Fast path for pure ASCII: lines never contain `\r\n`, so every ASCII byte is its own
    // extended grapheme cluster.
    if line.is_ascii() {
        let mut total = 0u64;
        for &b in line.as_bytes() {
            total += u64::from(ASCII_WIDTH_MILLI[usize::from(b)]);
        }
        return total;
    }

    let mut total = 0u64;
    for cluster in line.graphemes(true) {
        if cluster.len() == 1 {
            let b = cluster.as_bytes()[0];
            total += u64::from(ASCII_WIDTH_MILLI[usize::from(b)]);
        } else if is_emoji_cluster(cluster) {
            total += FULL_WIDTH_MILLI;
        } else {
            match UnicodeWidthStr::width(cluster) {
                0 => {}
                1 => total += HALF_WIDTH_MILLI,
                _ => total += FULL_WIDTH_MILLI,
            }
        }
    }
    total
}

/// Return `true` when a multi-byte grapheme cluster represents an emoji, ZWJ sequence,
/// Regional Indicator flag, or keycap presentation sequence that renders as one full-width glyph.
#[inline]
fn is_emoji_cluster(cluster: &str) -> bool {
    cluster.chars().any(|ch| {
        matches!(
            ch,
            '\u{200D}' | '\u{FE0F}' | '\u{20E3}' | '\u{1F000}'..='\u{1FAFF}'
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proportional_ascii_cjk_and_zwj_emoji() {
        let fs = 38;
        let cjk = estimate_dimensions("弹幕测试", None, fs, 0, WidthMode::Proportional);
        let ascii = estimate_dimensions("iiii", None, fs, 0, WidthMode::Proportional);
        let wide_ascii = estimate_dimensions("WWWW", None, fs, 0, WidthMode::Proportional);
        let emoji = estimate_dimensions("👨‍👩‍👧‍👦", None, fs, 0, WidthMode::Proportional);
        let flag = estimate_dimensions("🇨🇳", None, fs, 0, WidthMode::Proportional);

        assert_eq!(cjk.line_count, 1);
        assert_eq!(cjk.total_height, fs);
        // 4 CJK glyphs ≈ 4 * 0.84 * 38 = 128 px
        assert_eq!(cjk.width, 128);
        // Narrow ASCII is significantly narrower than wide ASCII and CJK
        assert!(ascii.width < wide_ascii.width);
        assert!(wide_ascii.width < cjk.width);
        // ZWJ family emoji (7 codepoints) and regional-indicator flag (2 codepoints) each measure as 1 glyph (~32 px)
        assert_eq!(emoji.width, 32);
        assert_eq!(flag.width, 32);
    }

    #[test]
    fn proportional_multiline_and_user_prefix() {
        let m = estimate_dimensions(
            "short\n一条更长的第二行\r\nmid",
            Some("Alice"),
            38,
            4,
            WidthMode::Proportional,
        );
        assert_eq!(m.line_count, 3);
        assert_eq!(m.total_height, 3 * 38 + 4);

        let line2_only =
            estimate_dimensions("一条更长的第二行", None, 38, 0, WidthMode::Proportional);
        assert_eq!(m.width, line2_only.width);

        let with_user = estimate_dimensions("hi", Some("Alice"), 38, 0, WidthMode::Proportional);
        let without_user = estimate_dimensions("hi", None, 38, 0, WidthMode::Proportional);
        assert!(with_user.width > without_user.width);

        // Extreme negative line_spacing clamps total_height to at least 1px.
        let clamped = estimate_dimensions("test", None, 20, -100, WidthMode::Proportional);
        assert_eq!(clamped.total_height, 1);
    }

    #[test]
    fn legacy_compat_matches_danmakufactory_formula() {
        let m = estimate_dimensions("弹幕测试", Some("AB"), 38, 2, WidthMode::LegacyCompat);
        // (4 + 2) * 38 / 1.2 = 190.0
        assert_eq!(m.width, 190);
        assert_eq!(m.total_height, 40);
        assert_eq!(m.line_count, 1);

        // ZWJ family emoji has 7 Unicode scalar values -> LegacyCompat overestimates as 7 chars
        let emoji_legacy = estimate_dimensions("👨‍👩‍👧‍👦", None, 38, 0, WidthMode::LegacyCompat);
        assert_eq!(emoji_legacy.width, ((7.0_f64 * 38.0) / 1.2).floor() as i32);
    }
}
