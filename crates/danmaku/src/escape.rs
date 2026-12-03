//! Fast SIMD-assisted escaping, unescaping, and color/timestamp formatting helpers
//! shared across parsers, layout engines, and writers.

use std::borrow::Cow;
use std::io::{self, Write};

/// Zero-width space (`U+200B`, UTF-8 `E2 80 8B`) inserted after `\` before `n`, `N`, or `h`
/// so literal backslash sequences in chat text cannot trigger ASS soft/hard breaks.
const ZWSP_BYTES: &[u8; 3] = b"\xE2\x80\x8B";

/// Fullwidth braces (`U+FF5B` `｛` and `U+FF5D` `｝`) substituted for ASCII `{` and `}`
/// because standard ASS v4+ (VSFilter / xy-VSFilter) has no backslash escape for `{`,
/// meaning `\{` still opens an override block in non-libass renderers.
const FULLWIDTH_LBRACE: &[u8; 3] = b"\xEF\xBD\x9B";
const FULLWIDTH_RBRACE: &[u8; 3] = b"\xEF\xBD\x9D";

/// Stream ordinary ASS dialogue text to `out` with zero intermediate heap allocations.
///
/// Escaping rules:
/// - `{` -> `｛` (`U+FF5B`), `}` -> `｝` (`U+FF5D`) (prevents ASS override tag injection in both libass and VSFilter)
/// - ` ` (ASCII space) -> `\h` when `escape_spaces` is `true` (preserves leading/trailing/multiple spaces)
/// - `\r\n`, `\n`, and bare `\r` -> `\N` (prevents splitting a `Dialogue:` event across lines)
/// - Literal `\n`, `\N`, `\h` -> `\<U+200B>n` / `\<U+200B>N` / `\<U+200B>h`
pub fn write_ass_escaped(mut out: impl Write, text: &str, escape_spaces: bool) -> io::Result<()> {
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        let needs_escape = matches!(b, b'{' | b'}' | b'\r' | b'\n')
            || (escape_spaces && b == b' ')
            || (b == b'\\' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'n' | b'N' | b'h'));

        if !needs_escape {
            i += 1;
            continue;
        }

        if start < i {
            out.write_all(&bytes[start..i])?;
        }

        match b {
            b'{' => {
                out.write_all(FULLWIDTH_LBRACE)?;
                i += 1;
            }
            b'}' => {
                out.write_all(FULLWIDTH_RBRACE)?;
                i += 1;
            }
            b' ' => {
                out.write_all(b"\\h")?;
                i += 1;
            }
            b'\r' => {
                out.write_all(b"\\N")?;
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            b'\n' => {
                out.write_all(b"\\N")?;
                i += 1;
            }
            b'\\' => {
                out.write_all(b"\\")?;
                out.write_all(ZWSP_BYTES)?;
                out.write_all(&bytes[i + 1..i + 2])?;
                i += 2;
            }
            _ => unreachable!(),
        }
        start = i;
    }

    if start < bytes.len() {
        out.write_all(&bytes[start..])?;
    }
    Ok(())
}

/// Escape ordinary ASS text into a `String` (used for MsgBox/Stat pre-built lines).
pub fn escape_ass_text(text: &str, escape_spaces: bool) -> String {
    let mut buf = Vec::with_capacity(text.len() + 8);
    let _ = write_ass_escaped(&mut buf, text, escape_spaces);
    String::from_utf8(buf).unwrap_or_default()
}

/// Stream Mode-7 special danmaku text safely to `out`.
///
/// Converts `/n`, `\r\n`, `\n`, and `\r` to `\N` (while leaving existing `\N` intact)
/// and replaces `{` / `}` with `｛` / `｝` so Mode-7 payloads never corrupt the ASS `[Events]` table.
pub fn write_mode7_escaped(mut out: impl Write, text: &str) -> io::Result<()> {
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        let is_slash_n = b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'n';
        let needs_escape = is_slash_n || matches!(b, b'{' | b'}' | b'\r' | b'\n');

        if !needs_escape {
            i += 1;
            continue;
        }

        if start < i {
            out.write_all(&bytes[start..i])?;
        }

        if is_slash_n {
            out.write_all(b"\\N")?;
            i += 2;
        } else {
            match b {
                b'{' => {
                    out.write_all(FULLWIDTH_LBRACE)?;
                    i += 1;
                }
                b'}' => {
                    out.write_all(FULLWIDTH_RBRACE)?;
                    i += 1;
                }
                b'\r' => {
                    out.write_all(b"\\N")?;
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                b'\n' => {
                    out.write_all(b"\\N")?;
                    i += 1;
                }
                _ => unreachable!(),
            }
        }
        start = i;
    }

    if start < bytes.len() {
        out.write_all(&bytes[start..])?;
    }
    Ok(())
}

/// Sanitize a value embedded inside an ASS `{...}` override tag or `[V4+ Styles]` column
/// (such as a font name), stripping control characters and `{`, `}`, `\`, `,`.
pub fn sanitize_ass_tag_value(value: &str) -> Cow<'_, str> {
    if !value
        .chars()
        .any(|c| c.is_control() || matches!(c, '{' | '}' | '\\' | ','))
    {
        return Cow::Borrowed(value);
    }
    let filtered: String = value
        .chars()
        .filter(|&c| !c.is_control() && !matches!(c, '{' | '}' | '\\' | ','))
        .collect();
    Cow::Owned(filtered)
}

/// Reverse ASS text escapes (both fullwidth `｛`/`｝` and legacy libass `\{`/`\}`) back to plain UTF-8 text.
pub fn unescape_ass_text(escaped: &str) -> String {
    let bytes = escaped.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i..].starts_with(FULLWIDTH_LBRACE) {
            out.push(b'{');
            i += 3;
            continue;
        }
        if bytes[i..].starts_with(FULLWIDTH_RBRACE) {
            out.push(b'}');
            i += 3;
            continue;
        }
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            // Check for `\<ZWSP>n|N|h`
            if bytes[i + 1..].starts_with(ZWSP_BYTES) && i + 4 < bytes.len() {
                let ch = bytes[i + 4];
                if matches!(ch, b'n' | b'N' | b'h') {
                    out.push(b'\\');
                    out.push(ch);
                    i += 5;
                    continue;
                }
            }
            match bytes[i + 1] {
                b'h' => {
                    out.push(b' ');
                    i += 2;
                    continue;
                }
                b'N' | b'n' => {
                    out.push(b'\n');
                    i += 2;
                    continue;
                }
                b'{' => {
                    out.push(b'{');
                    i += 2;
                    continue;
                }
                b'}' => {
                    out.push(b'}');
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(bytes[i]);
        i += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

/// Check whether `ch` is permitted in a well-formed XML 1.0 document (`Char` production).
#[inline]
pub fn is_valid_xml_char(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'
    )
}

/// Write XML-escaped text to `out`, omitting characters illegal in XML 1.0.
pub fn write_xml_escaped(mut out: impl Write, s: &str) -> io::Result<()> {
    if !s.contains(['&', '<', '>', '"', '\'']) && s.chars().all(is_valid_xml_char) {
        return out.write_all(s.as_bytes());
    }
    for ch in s.chars() {
        if !is_valid_xml_char(ch) {
            continue;
        }
        match ch {
            '&' => out.write_all(b"&amp;")?,
            '<' => out.write_all(b"&lt;")?,
            '>' => out.write_all(b"&gt;")?,
            '"' => out.write_all(b"&quot;")?,
            '\'' => out.write_all(b"&apos;")?,
            _ => {
                let mut buf = [0u8; 4];
                out.write_all(ch.encode_utf8(&mut buf).as_bytes())?;
            }
        }
    }
    Ok(())
}

/// Format a 24-bit `0x00RRGGBB` integer into ASS uppercase 6-byte BGR hex (`BBGGRR`).
#[inline]
pub fn format_ass_bgr_hex(rgb: u32) -> [u8; 6] {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let r = ((rgb >> 16) & 0xFF) as usize;
    let g = ((rgb >> 8) & 0xFF) as usize;
    let b = (rgb & 0xFF) as usize;
    [
        HEX[b >> 4],
        HEX[b & 0xF],
        HEX[g >> 4],
        HEX[g & 0xF],
        HEX[r >> 4],
        HEX[r & 0xF],
    ]
}

/// Format an ASS timestamp (`H:MM:SS.cc`) into a stack buffer and write it to `out`.
///
/// Non-positive timestamps clamp to `0:00:00.00`.
#[inline]
pub fn write_ass_timestamp(mut out: impl Write, time_ms: i64) -> io::Result<()> {
    if time_ms <= 0 {
        return out.write_all(b"0:00:00.00");
    }
    let total_cs = (time_ms / 10) as u64;
    let cs = (total_cs % 100) as u8;
    let total_secs = total_cs / 100;
    let secs = (total_secs % 60) as u8;
    let total_mins = total_secs / 60;
    let mins = (total_mins % 60) as u8;
    let hours = total_mins / 60;

    let mut hour_buf = itoa::Buffer::new();
    let hour_str = hour_buf.format(hours);
    out.write_all(hour_str.as_bytes())?;

    let tail: [u8; 9] = [
        b':',
        b'0' + (mins / 10),
        b'0' + (mins % 10),
        b':',
        b'0' + (secs / 10),
        b'0' + (secs % 10),
        b'.',
        b'0' + (cs / 10),
        b'0' + (cs % 10),
    ];
    out.write_all(&tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ass_escaping_unescaping_and_tag_sanitization_edge_cases() {
        let mut buf = Vec::new();
        let mut escaped_hard = |input: &str| -> String {
            buf.clear();
            write_ass_escaped(&mut buf, input, true).unwrap();
            String::from_utf8(buf.clone()).unwrap()
        };

        // Trailing backslash stays intact without out-of-bounds read.
        assert_eq!(escaped_hard("abc\\"), "abc\\");
        assert_eq!(unescape_ass_text("abc\\"), "abc\\");

        // Escaped backslash immediately preceding `N` preserves literal `\\N` across round-trip.
        let dbl_bs_n = escaped_hard("\\\\N");
        assert_eq!(dbl_bs_n, "\\\\\u{200B}N");
        assert_eq!(unescape_ass_text(&dbl_bs_n), "\\\\N");

        // Bare `\r` and `\r\n` both normalize to a single `\N`, while `\r\r` emits two.
        assert_eq!(escaped_hard("a\rb"), "a\\Nb");
        assert_eq!(escaped_hard("a\r\nb"), "a\\Nb");
        assert_eq!(escaped_hard("a\r\rb"), "a\\N\\Nb");
        assert_eq!(unescape_ass_text("a\\Nb"), "a\nb");

        // Braces map to fullwidth braces; unescape reverses both fullwidth and legacy `\{`/`\}`.
        assert_eq!(escaped_hard("{tag}"), "｛tag｝");
        assert_eq!(unescape_ass_text("｛tag｝"), "{tag}");
        assert_eq!(unescape_ass_text("\\{tag\\}"), "{tag}");

        // Literal `\n \N \h` sequences receive ZWSP guards and round-trip with both space modes.
        let lit_hard = escaped_hard("\\n \\N \\h");
        assert_eq!(lit_hard, "\\\u{200B}n\\h\\\u{200B}N\\h\\\u{200B}h");
        assert_eq!(unescape_ass_text(&lit_hard), "\\n \\N \\h");
        let lit_soft = escape_ass_text("\\n \\N \\h", false);
        assert_eq!(lit_soft, "\\\u{200B}n \\\u{200B}N \\\u{200B}h");
        assert_eq!(unescape_ass_text(&lit_soft), "\\n \\N \\h");

        // Tag value sanitization strips NUL, tabs, C0/DEL control chars, braces, commas, and `\`.
        assert_eq!(
            sanitize_ass_tag_value("Noto\0Sans,CJK\n{SC}\\"),
            "NotoSansCJKSC"
        );
        assert_eq!(sanitize_ass_tag_value("Font\t\x01\x1F\x7FName"), "FontName");
        assert!(matches!(
            sanitize_ass_tag_value("Microsoft YaHei"),
            Cow::Borrowed("Microsoft YaHei")
        ));
    }

    #[test]
    fn ass_timestamp_formatting_clamps_negative_and_handles_multi_digit_hours() {
        let fmt_ts = |ms: i64| -> String {
            let mut out = Vec::new();
            write_ass_timestamp(&mut out, ms).unwrap();
            String::from_utf8(out).unwrap()
        };

        assert_eq!(fmt_ts(-50), "0:00:00.00");
        assert_eq!(fmt_ts(0), "0:00:00.00");
        assert_eq!(fmt_ts(59_990), "0:00:59.99");
        assert_eq!(fmt_ts(60_000), "0:01:00.00");
        assert_eq!(fmt_ts(3_600_000), "1:00:00.00");
        assert_eq!(fmt_ts(360_000_000), "100:00:00.00");
        assert_eq!(fmt_ts(999_999_000), "277:46:39.00");
    }
}
