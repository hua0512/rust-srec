//! JSON danmaku reader (supporting AcFun/DanmakuFactory nested arrays and object arrays).

use std::io::{BufRead, ErrorKind};

use serde_json::{Map, Value};

use crate::config::{Config, ParseMode};
use crate::error::{Error, LimitKind, Result, Warning};
use crate::model::{
    BASELINE_FONT_SIZE, BlockReasons, DanmakuRecord, InputFormat, NormalMode, Pool, RecordPayload,
    SpecialRecord, StringArena, TextSpan, TimeOffset, WHITE_RGB,
};
use crate::parser::number::{
    apply_time_offset_ms, parse_f64_prefix, parse_i32_prefix, parse_u64_prefix,
};
use crate::parser::special::parse_special_payload;

/// Parse JSON danmaku into `pool`.
///
/// Accepts both AcFun/DanmakuFactory nested arrays (`[[...], [...], [{"c":"...","m":"..."}]]`)
/// and flat arrays of compact `{"c","m"}` or structured `{"time","mode","fontsize","color","user","text"}` objects.
/// In [`ParseMode::Lenient`], tolerates trailing commas and truncated trailing array elements,
/// recording [`Warning`]s on `pool`.
pub(crate) fn parse_json(
    reader: &mut impl BufRead,
    offset: TimeOffset,
    config: &Config,
    pool: &mut Pool,
) -> Result<()> {
    let mut raw = String::new();
    match reader.read_to_string(&mut raw) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::FileTooLarge => {
            return Err(Error::ResourceLimitExceeded {
                kind: LimitKind::InputBytes,
                limit: config.parse.limits.max_input_bytes,
            });
        }
        Err(e) => return Err(Error::Io(e)),
    }

    let strict = matches!(config.parse.mode, ParseMode::Strict);
    let content = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw).trim();
    if content.is_empty() {
        if strict {
            return Err(Error::Parse {
                format: InputFormat::Json,
                detail: "empty JSON input".to_string(),
            });
        }
        return Ok(());
    }

    let mut truncated = false;
    let root: Value = match serde_json::from_str(content) {
        Ok(v) => v,
        Err(first_err) => {
            if strict {
                return Err(Error::Parse {
                    format: InputFormat::Json,
                    detail: first_err.to_string(),
                });
            }
            let sanitized = strip_trailing_commas(content);
            match serde_json::from_str(&sanitized) {
                Ok(v) => v,
                Err(sanitized_err) => {
                    if let Some(recovered) = recover_truncated_json_array(content)
                        && let Ok(v) = serde_json::from_str(&recovered)
                    {
                        truncated = true;
                        v
                    } else {
                        return Err(Error::Parse {
                            format: InputFormat::Json,
                            detail: sanitized_err.to_string(),
                        });
                    }
                }
            }
        }
    };

    let Some(outer) = root.as_array() else {
        return Err(Error::Parse {
            format: InputFormat::Json,
            detail: "expected top-level JSON array".to_string(),
        });
    };

    let mut skipped = 0usize;
    for entry in outer {
        match entry {
            Value::Array(inner) => {
                for item in inner {
                    if let Value::Object(obj) = item {
                        if !parse_object_item(obj, offset, strict, pool)? {
                            skipped += 1;
                        }
                    } else if strict {
                        return Err(Error::Parse {
                            format: InputFormat::Json,
                            detail: "expected JSON object inside nested danmaku array".to_string(),
                        });
                    } else {
                        skipped += 1;
                    }
                }
            }
            Value::Object(obj) => {
                if !parse_object_item(obj, offset, strict, pool)? {
                    skipped += 1;
                }
            }
            _ => {
                if strict {
                    return Err(Error::Parse {
                        format: InputFormat::Json,
                        detail: "unexpected element type in top-level danmaku array".to_string(),
                    });
                }
                skipped += 1;
            }
        }
    }

    pool.record_skipped(InputFormat::Json, skipped);
    if truncated {
        pool.push_warning(Warning::TruncatedInput {
            format: InputFormat::Json,
        });
    }

    Ok(())
}

/// Recover complete JSON objects prior to a truncated EOF inside a top-level `[...]` array.
fn recover_truncated_json_array(content: &str) -> Option<String> {
    if !content.starts_with('[') {
        return None;
    }
    let bytes = content.as_bytes();
    let mut i = 0usize;
    let mut in_string = false;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut last_complete_end: Option<(usize, usize)> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' => bracket_depth += 1,
            b']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                if brace_depth == 0 && bracket_depth > 0 {
                    last_complete_end = Some((i + 1, bracket_depth));
                }
            }
            b'{' => brace_depth += 1,
            b'}' => {
                if brace_depth == 0 {
                    return None;
                }
                brace_depth -= 1;
                if brace_depth == 0 && bracket_depth > 0 {
                    last_complete_end = Some((i + 1, bracket_depth));
                }
            }
            _ => {}
        }
        i += 1;
    }

    let (cut, open_brackets) = match last_complete_end {
        Some(pair) => pair,
        None if brace_depth == 0 && bracket_depth > 0 => {
            // Only opening brackets (e.g. `[[],[],[`) before truncation.
            let prefix_end = content.rfind('[').map(|idx| idx + 1)?;
            (prefix_end, bracket_depth)
        }
        None => return None,
    };

    let mut candidate = String::with_capacity(cut + open_brackets);
    candidate.push_str(&content[..cut]);
    for _ in 0..open_brackets {
        candidate.push(']');
    }
    Some(strip_trailing_commas(&candidate))
}

fn parse_object_item(
    obj: &Map<String, Value>,
    offset: TimeOffset,
    strict: bool,
    pool: &mut Pool,
) -> Result<bool> {
    if let Some(c_str) = obj.get("c").and_then(Value::as_str) {
        return parse_compact_item(c_str, obj, offset, strict, pool);
    }
    parse_structured_item(obj, offset, strict, pool)
}

fn parse_compact_item(
    c_str: &str,
    obj: &Map<String, Value>,
    offset: TimeOffset,
    strict: bool,
    pool: &mut Pool,
) -> Result<bool> {
    let mut fields = c_str.split(',');
    let time_secs = fields
        .next()
        .and_then(|s| parse_f64_prefix(s).map(|(v, _)| v));
    let color = fields
        .next()
        .and_then(|s| parse_u64_prefix(s).map(|(v, _)| (v as u32) & WHITE_RGB))
        .unwrap_or(WHITE_RGB);
    let raw_mode = fields
        .next()
        .and_then(|s| parse_i32_prefix(s).map(|(v, _)| v));
    let fontsize = fields
        .next()
        .and_then(|s| parse_i32_prefix(s).map(|(v, _)| v))
        .unwrap_or(BASELINE_FONT_SIZE);
    let c_uid = fields.next().map(str::trim).filter(|s| !s.is_empty());

    let (Some(ts), Some(mode_val)) = (time_secs, raw_mode) else {
        if strict {
            return Err(Error::Parse {
                format: InputFormat::Json,
                detail: format!("invalid compact 'c' attribute: '{c_str}'"),
            });
        }
        return Ok(false);
    };

    let text_raw = obj
        .get("m")
        .or_else(|| obj.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let user_str = obj
        .get("user")
        .or_else(|| obj.get("username"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());

    let (user_uid, user_id_raw) = extract_uid_fields(obj.get("uid"), c_uid, &mut pool.arena)?;

    push_parsed_danmaku(
        apply_time_offset_ms(ts, offset),
        mode_val,
        fontsize,
        color,
        user_str,
        user_uid,
        user_id_raw,
        text_raw,
        strict,
        pool,
    )
}

fn parse_structured_item(
    obj: &Map<String, Value>,
    offset: TimeOffset,
    strict: bool,
    pool: &mut Pool,
) -> Result<bool> {
    let time_secs = obj
        .get("time")
        .or_else(|| obj.get("ts"))
        .or_else(|| obj.get("t"))
        .and_then(value_as_f64);

    let Some(ts) = time_secs else {
        if strict {
            return Err(Error::Parse {
                format: InputFormat::Json,
                detail: "danmaku JSON object missing required 'time' field".to_string(),
            });
        }
        return Ok(false);
    };

    let mode_val = obj
        .get("mode")
        .or_else(|| obj.get("type"))
        .and_then(value_as_i32)
        .unwrap_or(1);
    let fontsize = obj
        .get("fontsize")
        .or_else(|| obj.get("size"))
        .and_then(value_as_i32)
        .unwrap_or(BASELINE_FONT_SIZE);
    let color = obj
        .get("color")
        .and_then(parse_color_value)
        .unwrap_or(WHITE_RGB);
    let text_raw = obj
        .get("text")
        .or_else(|| obj.get("m"))
        .or_else(|| obj.get("content"))
        .or_else(|| obj.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let user_str = obj
        .get("user")
        .or_else(|| obj.get("username"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());

    let (user_uid, user_id_raw) = extract_uid_fields(obj.get("uid"), None, &mut pool.arena)?;

    push_parsed_danmaku(
        apply_time_offset_ms(ts, offset),
        mode_val,
        fontsize,
        color,
        user_str,
        user_uid,
        user_id_raw,
        text_raw,
        strict,
        pool,
    )
}

#[allow(clippy::too_many_arguments)]
fn push_parsed_danmaku(
    time_ms: i64,
    raw_mode: i32,
    fontsize: i32,
    color: u32,
    user_str: Option<&str>,
    user_uid: Option<u64>,
    user_id_raw: TextSpan,
    text_raw: &str,
    strict: bool,
    pool: &mut Pool,
) -> Result<bool> {
    let (blocked, abs_mode) = if raw_mode < 0 {
        (BlockReasons::PRE_BLOCKED, raw_mode.saturating_abs())
    } else {
        (BlockReasons::empty(), raw_mode)
    };

    let (payload, text_span) = match abs_mode {
        1..=3 => (
            RecordPayload::Normal(NormalMode::R2L),
            pool.arena.intern(text_raw)?,
        ),
        4 => (
            RecordPayload::Normal(NormalMode::Bottom),
            pool.arena.intern(text_raw)?,
        ),
        5 => (
            RecordPayload::Normal(NormalMode::Top),
            pool.arena.intern(text_raw)?,
        ),
        6 => (
            RecordPayload::Normal(NormalMode::L2R),
            pool.arena.intern(text_raw)?,
        ),
        7 => {
            let Some(parsed) = parse_special_payload(text_raw) else {
                if strict {
                    return Err(Error::Parse {
                        format: InputFormat::Json,
                        detail: "malformed Mode-7 special danmaku payload".to_string(),
                    });
                }
                return Ok(false);
            };
            let font_name = pool.arena.intern(&parsed.font_name)?;
            let span = pool.arena.intern(&parsed.text)?;
            (
                RecordPayload::Special(Box::new(SpecialRecord {
                    params: parsed.params,
                    font_name,
                })),
                span,
            )
        }
        8 => (RecordPayload::Code, pool.arena.intern(text_raw)?),
        other => (RecordPayload::Unknown(other), pool.arena.intern(text_raw)?),
    };

    let (has_user, user_name) = match user_str {
        Some(u) if !u.is_empty() => (true, pool.arena.intern(u)?),
        _ => (false, TextSpan::EMPTY),
    };

    pool.push_record(DanmakuRecord {
        time_ms,
        seq: 0,
        fontsize,
        color,
        blocked,
        has_user,
        user_uid,
        user_id_raw,
        user_name,
        text: text_span,
        payload,
    })?;
    Ok(true)
}

fn extract_uid_fields(
    uid_val: Option<&Value>,
    fallback_raw: Option<&str>,
    arena: &mut StringArena,
) -> Result<(Option<u64>, TextSpan)> {
    if let Some(val) = uid_val {
        if let Some(u) = val.as_u64() {
            return Ok((Some(u), TextSpan::EMPTY));
        }
        if let Some(s) = val.as_str() {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                if trimmed.bytes().all(|b| b.is_ascii_digit())
                    && let Ok(u) = trimmed.parse::<u64>()
                {
                    return Ok((Some(u), TextSpan::EMPTY));
                }
                return Ok((None, arena.intern(trimmed)?));
            }
        }
    }
    if let Some(raw) = fallback_raw
        && raw != "0"
    {
        return Ok((None, arena.intern(raw)?));
    }
    Ok((None, TextSpan::EMPTY))
}

fn value_as_f64(value: &Value) -> Option<f64> {
    if let Some(n) = value.as_f64() {
        n.is_finite().then_some(n)
    } else if let Some(s) = value.as_str() {
        parse_f64_prefix(s).map(|(v, _)| v)
    } else {
        None
    }
}

fn value_as_i32(value: &Value) -> Option<i32> {
    if let Some(n) = value.as_i64() {
        i32::try_from(n).ok()
    } else if let Some(s) = value.as_str() {
        parse_i32_prefix(s).map(|(v, _)| v)
    } else {
        None
    }
}

fn parse_color_value(value: &Value) -> Option<u32> {
    if let Some(n) = value.as_u64() {
        return Some((n as u32) & WHITE_RGB);
    }
    let s = value.as_str()?.trim();
    if let Some(hex) = s
        .strip_prefix('#')
        .or_else(|| s.strip_prefix("0x"))
        .or_else(|| s.strip_prefix("0X"))
    {
        return u32::from_str_radix(hex, 16).ok().map(|c| c & WHITE_RGB);
    }
    parse_u64_prefix(s).map(|(n, _)| (n as u32) & WHITE_RGB)
}

/// Remove commas immediately preceding `]` or `}` outside JSON string literals.
fn strip_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_string = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if b == b'\\' && i + 1 < bytes.len() {
                let ch = input[i + 1..].chars().next().unwrap_or('\0');
                out.push('\\');
                out.push(ch);
                i += 1 + ch.len_utf8();
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if b == b',' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && matches!(bytes[j], b']' | b'}') {
                i += 1;
                continue;
            }
        }

        let ch = input[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn parse_str(json: &str, config: &Config) -> Result<Pool> {
        let mut pool = Pool::default();
        let mut cursor = Cursor::new(json.as_bytes());
        parse_json(&mut cursor, TimeOffset::ZERO, config, &mut pool)?;
        Ok(pool)
    }

    #[test]
    fn parses_acfun_nested_json_with_legacy_trailing_comma() {
        let input = r#"[[],[],[
            {"c":"1.500,16711680,1,25","m":"Hello, world!"},
            {"c":"3.250,65280,5,30","m":"Top line"},
        ]]"#;

        let pool = parse_str(input, &Config::default()).unwrap();
        assert_eq!(pool.len(), 2);

        assert_eq!(pool.items[0].time_ms, 1500);
        assert_eq!(pool.items[0].color, 0x00FF_0000);
        assert_eq!(
            pool.items[0].payload,
            RecordPayload::Normal(NormalMode::R2L)
        );
        assert_eq!(pool.items[0].fontsize, 25);
        assert_eq!(pool.arena.get(pool.items[0].text), "Hello, world!");

        assert_eq!(pool.items[1].time_ms, 3250);
        assert_eq!(pool.items[1].color, 0x0000_FF00);
        assert_eq!(
            pool.items[1].payload,
            RecordPayload::Normal(NormalMode::Top)
        );
        assert_eq!(pool.items[1].fontsize, 30);

        let mut strict_cfg = Config::default();
        strict_cfg.parse.mode = ParseMode::Strict;
        assert!(parse_str(input, &strict_cfg).is_err());
    }

    #[test]
    fn parses_flat_structured_json_objects_and_mode7() {
        let input = r##"[
            {"time": 1.5, "mode": 4, "fontsize": 28, "color": 16777215, "user": "Alice", "uid": 12345, "text": "Bottom"},
            {"time": 2.0, "mode": 7, "fontsize": 36, "color": "#00FF00", "text": "[0.1,0.2,\"1-0\",3.0,\"Special\",0,0,0.9,0.2,500,0,1,\"Arial\",0]"},
            {"c": "2.500,16777215,1,0", "m": "CompactZeroFs"},
            {"time": 3.0, "mode": 1, "size": -4, "text": "StructuredNegFs"},
            {"time": 3.5, "mode": 1, "text": "DefaultFs"}
        ]"##;

        let pool = parse_str(input, &Config::default()).unwrap();
        assert_eq!(pool.len(), 5);

        assert_eq!(
            pool.items[0].payload,
            RecordPayload::Normal(NormalMode::Bottom)
        );
        assert_eq!(pool.items[0].fontsize, 28);
        assert!(pool.items[0].has_user);
        assert_eq!(pool.arena.get(pool.items[0].user_name), "Alice");
        assert_eq!(pool.items[0].user_uid, Some(12345));
        assert_eq!(pool.arena.get(pool.items[0].text), "Bottom");

        assert_eq!(pool.items[1].color, 0x0000_FF00);
        assert_eq!(pool.arena.get(pool.items[1].text), "Special");
        assert!(matches!(pool.items[1].payload, RecordPayload::Special(_)));

        assert_eq!(pool.items[2].fontsize, 0);
        assert_eq!(pool.items[3].fontsize, -4);
        assert_eq!(pool.items[4].fontsize, BASELINE_FONT_SIZE);
    }
}
