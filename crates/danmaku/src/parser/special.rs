//! Mode-7 special danmaku payload parser (JSON array primary + legacy delimiter fallback).

use serde_json::Value;

use crate::model::{MAX_ASS_MS, SpecialParams, seconds_to_ms};
use crate::parser::number::parse_f64_prefix;

/// Parsed Mode-7 advanced danmaku fields ready to be interned into a [`crate::Pool`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedSpecial {
    /// Motion, timing, fade, and rotation parameters.
    pub(crate) params: SpecialParams,
    /// Decoded Mode-7 display text with `/n` normalized to `\n`.
    pub(crate) text: String,
    /// Optional custom font family name (empty when unspecified).
    pub(crate) font_name: String,
}

/// Parse a Bilibili Mode-7 special danmaku JSON array payload.
///
/// Expected schema (`5..=14` elements; extra trailing fields are ignored):
/// `[startX, startY, "alphaStart-alphaEnd", existTimeSec, "text", frZ, frY, endX, endY, moveTimeMs, pauseTimeMs, outlineBool, "fontName", linearSpeed]`
///
/// Uses strict `serde_json` parsing first and falls back to a DanmakuFactory-compatible
/// delimiter scanner for legacy payloads with unescaped quotes or control characters.
pub(crate) fn parse_special_payload(raw: &str) -> Option<ParsedSpecial> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Ok(values) = serde_json::from_str::<Vec<Value>>(trimmed) {
        return from_json_values(&values);
    }

    let tokens = scan_legacy_tokens(trimmed)?;
    from_legacy_tokens(&tokens)
}

/// Format [`SpecialParams`] back into a valid JSON Mode-7 array string for XML/JSON export.
pub(crate) fn format_special_payload(
    params: &SpecialParams,
    text: &str,
    font_name: &str,
) -> String {
    let a0 = (1.0 - f64::from(params.fade_start) / 255.0).clamp(0.0, 1.0);
    let a1 = (1.0 - f64::from(params.fade_end) / 255.0).clamp(0.0, 1.0);
    let exist_secs = params.exist_ms.max(0) as f64 / 1000.0;
    let alpha_str = format!("{a0:.3}-{a1:.3}");

    let arr = serde_json::json!([
        params.start_x,
        params.start_y,
        alpha_str,
        exist_secs,
        text,
        params.fr_z,
        params.fr_y,
        params.end_x,
        params.end_y,
        params.move_ms.max(0),
        params.pause_ms.max(0),
        1,
        font_name,
        0,
    ]);
    arr.to_string()
}

fn from_json_values(values: &[Value]) -> Option<ParsedSpecial> {
    if values.len() < 5 {
        return None;
    }

    let start_x = value_as_f64(&values[0])?;
    let start_y = value_as_f64(&values[1])?;
    let alpha_raw = value_as_string(&values[2]).unwrap_or_default();
    let (fade_start, fade_end) = parse_alpha_pair(&alpha_raw);
    let exist_secs = value_as_f64(&values[3])?;
    let raw_text = value_as_string(&values[4])?;
    let text = normalize_mode7_text(raw_text);

    let fr_z = values
        .get(5)
        .and_then(value_as_f64)
        .map(|v| v.round() as i32)
        .unwrap_or(0);
    let fr_y = values
        .get(6)
        .and_then(value_as_f64)
        .map(|v| v.round() as i32)
        .unwrap_or(0);
    let end_x = values.get(7).and_then(value_as_f64).unwrap_or(start_x);
    let end_y = values.get(8).and_then(value_as_f64).unwrap_or(start_y);
    let move_ms = values
        .get(9)
        .and_then(value_as_f64)
        .map(clamp_ms_f64)
        .unwrap_or(0);
    let pause_ms = values
        .get(10)
        .and_then(value_as_f64)
        .map(clamp_ms_f64)
        .unwrap_or(0);
    let font_name = values.get(12).and_then(value_as_string).unwrap_or_default();

    Some(ParsedSpecial {
        params: SpecialParams {
            exist_ms: seconds_to_ms(exist_secs),
            move_ms,
            pause_ms,
            start_x,
            start_y,
            end_x,
            end_y,
            fade_start,
            fade_end,
            fr_y,
            fr_z,
        },
        text,
        font_name,
    })
}

fn from_legacy_tokens(tokens: &[String]) -> Option<ParsedSpecial> {
    if tokens.len() < 5 {
        return None;
    }

    let start_x = parse_f64_prefix(&tokens[0]).map(|(v, _)| v)?;
    let start_y = parse_f64_prefix(&tokens[1]).map(|(v, _)| v)?;
    let (fade_start, fade_end) = parse_alpha_pair(&tokens[2]);
    let exist_secs = parse_f64_prefix(&tokens[3]).map(|(v, _)| v)?;
    let text = normalize_mode7_text(tokens[4].clone());

    let fr_z = tokens
        .get(5)
        .and_then(|s| parse_f64_prefix(s).map(|(v, _)| v.round() as i32))
        .unwrap_or(0);
    let fr_y = tokens
        .get(6)
        .and_then(|s| parse_f64_prefix(s).map(|(v, _)| v.round() as i32))
        .unwrap_or(0);
    let end_x = tokens
        .get(7)
        .and_then(|s| parse_f64_prefix(s).map(|(v, _)| v))
        .unwrap_or(start_x);
    let end_y = tokens
        .get(8)
        .and_then(|s| parse_f64_prefix(s).map(|(v, _)| v))
        .unwrap_or(start_y);
    let move_ms = tokens
        .get(9)
        .and_then(|s| parse_f64_prefix(s).map(|(v, _)| clamp_ms_f64(v)))
        .unwrap_or(0);
    let pause_ms = tokens
        .get(10)
        .and_then(|s| parse_f64_prefix(s).map(|(v, _)| clamp_ms_f64(v)))
        .unwrap_or(0);
    let font_name = tokens.get(12).cloned().unwrap_or_default();

    Some(ParsedSpecial {
        params: SpecialParams {
            exist_ms: seconds_to_ms(exist_secs),
            move_ms,
            pause_ms,
            start_x,
            start_y,
            end_x,
            end_y,
            fade_start,
            fade_end,
            fr_y,
            fr_z,
        },
        text,
        font_name,
    })
}

fn value_as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => parse_f64_prefix(s).map(|(v, _)| v),
        _ => None,
    }
}

fn value_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => Some(String::new()),
        _ => None,
    }
}

#[inline]
fn clamp_ms_f64(v: f64) -> i64 {
    if !v.is_finite() || v <= 0.0 {
        0
    } else if v >= MAX_ASS_MS as f64 {
        MAX_ASS_MS
    } else {
        v.round() as i64
    }
}

#[inline]
fn parse_alpha_pair(s: &str) -> (u8, u8) {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return (0, 0);
    }
    let (a0, a1) = match trimmed.split_once('-') {
        Some((left, right)) => {
            let v0 = parse_f64_prefix(left).map(|(v, _)| v).unwrap_or(1.0);
            let v1 = parse_f64_prefix(right).map(|(v, _)| v).unwrap_or(v0);
            (v0, v1)
        }
        None => {
            let v0 = parse_f64_prefix(trimmed).map(|(v, _)| v).unwrap_or(1.0);
            (v0, v0)
        }
    };
    let fade_start = ((1.0 - a0).clamp(0.0, 1.0) * 255.0).round() as u8;
    let fade_end = ((1.0 - a1).clamp(0.0, 1.0) * 255.0).round() as u8;
    (fade_start, fade_end)
}

#[inline]
fn normalize_mode7_text(text: String) -> String {
    if text.contains("/n") {
        text.replace("/n", "\n")
    } else {
        text
    }
}

/// Fallback delimiter scanner for malformed/legacy Bilibili Mode-7 arrays.
fn scan_legacy_tokens(raw: &str) -> Option<Vec<String>> {
    let start = raw.find('[')?;
    let end = raw.rfind(']').unwrap_or(raw.len());
    if end <= start {
        return None;
    }
    let body = &raw[start + 1..end];
    let bytes = body.as_bytes();
    let mut tokens = Vec::with_capacity(14);
    let mut i = 0usize;

    while i <= bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        if bytes[i] == b'"' {
            i += 1;
            let field_idx = tokens.len();
            let mut val = String::new();
            while i < bytes.len() {
                let b = bytes[i];
                if b == b'\\' && i + 1 < bytes.len() {
                    let next = bytes[i + 1];
                    match next {
                        b'"' => {
                            val.push('"');
                            i += 2;
                        }
                        b'\\' => {
                            val.push('\\');
                            i += 2;
                        }
                        b'/' => {
                            val.push('/');
                            i += 2;
                        }
                        b'n' => {
                            val.push('\n');
                            i += 2;
                        }
                        b'r' => {
                            val.push('\r');
                            i += 2;
                        }
                        b't' => {
                            val.push('\t');
                            i += 2;
                        }
                        _ => {
                            val.push('\\');
                            i += 1;
                        }
                    }
                    continue;
                }
                if b == b'"' {
                    if field_idx == 4 && !looks_like_text_field_end(bytes, i + 1) {
                        val.push('"');
                        i += 1;
                        continue;
                    }
                    i += 1;
                    break;
                }
                let ch = body[i..].chars().next()?;
                val.push(ch);
                i += ch.len_utf8();
            }
            tokens.push(val);
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b',' {
                i += 1;
            }
        } else {
            let start_tok = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            tokens.push(body[start_tok..i].trim().to_string());
            if i < bytes.len() && bytes[i] == b',' {
                i += 1;
            }
        }
    }

    if tokens.len() >= 5 {
        Some(tokens)
    } else {
        None
    }
}

fn looks_like_text_field_end(bytes: &[u8], mut next: usize) -> bool {
    while next < bytes.len() && bytes[next].is_ascii_whitespace() {
        next += 1;
    }
    if next >= bytes.len() {
        return true;
    }
    if bytes[next] != b',' {
        return false;
    }
    next += 1;
    while next < bytes.len() && bytes[next].is_ascii_whitespace() {
        next += 1;
    }
    if next >= bytes.len() {
        return true;
    }
    // Field 5 (`frZ`) in Mode-7 is numeric, quoted numeric, empty, or null.
    matches!(
        bytes[next],
        b'0'..=b'9' | b'-' | b'+' | b'.' | b',' | b'"' | b'n'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_json_mode7_with_escaped_quotes_and_unicode() {
        let payload = r#"[0.1,0.2,"1-0.5",4.5,"He said \"hi\" \u4F60\u597D/nLine2",30,-15,0.8,0.25,500,100,1,"SimHei",0]"#;
        let parsed = parse_special_payload(payload).unwrap();
        assert!((parsed.params.start_x - 0.1).abs() < 1e-9);
        assert!((parsed.params.start_y - 0.2).abs() < 1e-9);
        assert_eq!(parsed.params.fade_start, 0);
        assert_eq!(parsed.params.fade_end, 128);
        assert_eq!(parsed.params.exist_ms, 4500);
        assert_eq!(parsed.text, "He said \"hi\" 你好\nLine2");
        assert_eq!(parsed.params.fr_z, 30);
        assert_eq!(parsed.params.fr_y, -15);
        assert!((parsed.params.end_x - 0.8).abs() < 1e-9);
        assert!((parsed.params.end_y - 0.25).abs() < 1e-9);
        assert_eq!(parsed.params.move_ms, 500);
        assert_eq!(parsed.params.pause_ms, 100);
        assert_eq!(parsed.font_name, "SimHei");

        // Minimal 5-element quoted numbers + rounding parity (alpha 0.5 -> 128) + rejected short inputs.
        let minimal =
            parse_special_payload(r#"["0.5","0.4","0.5-0","3.0","Hello/nWorld"]"#).unwrap();
        assert!((minimal.params.start_x - 0.5).abs() < 1e-9);
        assert!((minimal.params.end_x - 0.5).abs() < 1e-9);
        assert_eq!(minimal.params.fade_start, 128);
        assert_eq!(minimal.params.fade_end, 255);
        assert_eq!(minimal.params.exist_ms, 3000);
        assert_eq!(minimal.text, "Hello\nWorld");
        assert_eq!(minimal.font_name, "");

        assert!(parse_special_payload("[0.1,0.2,\"1-1\",3.0]").is_none());
        assert!(parse_special_payload("not an array").is_none());
    }

    #[test]
    fn fallback_parses_legacy_unescaped_quotes_and_newlines() {
        let payload = "[0.2,0.3,\"1-0\",2.5,\"Say \"hello\" world\nnext\",10,20,0.9,0.8,400,50,1,\"Arial\",0]";
        let parsed = parse_special_payload(payload).unwrap();
        assert!((parsed.params.start_x - 0.2).abs() < 1e-9);
        assert_eq!(parsed.text, "Say \"hello\" world\nnext");
        assert_eq!(parsed.params.fr_z, 10);
        assert_eq!(parsed.params.fr_y, 20);
        assert_eq!(parsed.params.move_ms, 400);
        assert_eq!(parsed.params.pause_ms, 50);
        assert_eq!(parsed.font_name, "Arial");
    }
}
