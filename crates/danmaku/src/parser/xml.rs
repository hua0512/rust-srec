//! Streaming XML parser supporting Bilibili, BililiveRecorder, blrec, and `rust-srec` formats.

use std::borrow::Cow;
use std::io::{BufRead, ErrorKind};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde_json::Value;

use crate::config::{Config, ParseMode, ScPriceUnit};
use crate::error::{Error, LimitKind, Result, Warning};
use crate::escape::is_valid_xml_char;
use crate::model::{
    BASELINE_FONT_SIZE, BlockReasons, DEFAULT_GIFT_DURATION_MS, DEFAULT_GUARD_DURATION_MS,
    DanmakuRecord, GiftRecord, GuardLevel, GuardRecord, InputFormat, NormalMode, Pool,
    RecordPayload, SpecialRecord, StringArena, SuperChat, TextSpan, TimeOffset, WHITE_RGB,
    seconds_to_ms,
};
use crate::parser::number::{
    apply_time_offset_ms, parse_f64_prefix, parse_i32_prefix, parse_i64_prefix, parse_u64_prefix,
};
use crate::parser::special::parse_special_payload;

/// Default SuperChat display duration when `time` is absent or `0` (`30` seconds).
const DEFAULT_SC_DURATION_MS: i64 = 30_000;

/// Stream-parse XML danmaku and live messages into `pool`.
///
/// Reuses a single byte buffer across all XML events and handles Bilibili `<d>`,
/// SuperChat `<sc>`, live `<gift>`, and `<guard>` / `<toast>` records.
pub(crate) fn parse_xml(
    reader: &mut impl BufRead,
    offset: TimeOffset,
    config: &Config,
    pool: &mut Pool,
) -> Result<()> {
    let max_input = config.parse.limits.max_input_bytes;
    strip_utf8_bom(reader, max_input)?;

    let strict = matches!(config.parse.mode, ParseMode::Strict);
    let mut xml = Reader::from_reader(reader);
    xml.config_mut().trim_text(false);
    xml.config_mut().check_end_names = strict;

    let mut buf = Vec::with_capacity(4096);
    let mut text_buf = String::with_capacity(256);
    let mut saw_yuan_sc_recorder = false;
    let mut root_count: usize = 0;
    let mut open_depth: usize = 0;
    let mut active: Option<PendingElement> = None;
    let mut skipped: usize = 0;
    let mut truncated = false;

    loop {
        buf.clear();
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                if open_depth == 0 {
                    root_count = root_count.saturating_add(1);
                    if strict && root_count > 1 {
                        return Err(Error::Parse {
                            format: InputFormat::Xml,
                            detail: "multiple XML root elements are not allowed".to_string(),
                        });
                    }
                }
                open_depth = open_depth.saturating_add(1);
                if strict && active.is_some() {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: "unexpected nested element inside danmaku element".to_string(),
                    });
                }

                let name = e.name();
                let name_str: &str = name.as_ref();

                if is_yuan_recorder_tag(name_str) {
                    saw_yuan_sc_recorder = true;
                    continue;
                }

                if let Some(kind) = ElementKind::from_tag(name_str) {
                    // In lenient mode, if a previous element was never closed, discard it
                    // and start parsing the new sibling element.
                    if active.take().is_some() {
                        skipped += 1;
                    }
                    text_buf.clear();
                    match parse_element_attrs(kind, &e, offset, config, saw_yuan_sc_recorder)? {
                        Some(pending) => active = Some(pending),
                        None => skipped += 1,
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if open_depth == 0 {
                    root_count = root_count.saturating_add(1);
                    if strict && root_count > 1 {
                        return Err(Error::Parse {
                            format: InputFormat::Xml,
                            detail: "multiple XML root elements are not allowed".to_string(),
                        });
                    }
                }
                if strict && active.is_some() {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: "unexpected nested element inside danmaku element".to_string(),
                    });
                }

                let name = e.name();
                let name_str: &str = name.as_ref();

                if is_yuan_recorder_tag(name_str) {
                    saw_yuan_sc_recorder = true;
                    continue;
                }

                if let Some(kind) = ElementKind::from_tag(name_str) {
                    match parse_element_attrs(kind, &e, offset, config, saw_yuan_sc_recorder)? {
                        Some(pending) => {
                            if !finalize_element(pending, "", config, pool)? {
                                skipped += 1;
                            }
                        }
                        None => skipped += 1,
                    }
                }
            }
            Ok(Event::DocType(_)) => {
                if strict {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: "DOCTYPE declarations are not allowed in strict XML mode"
                            .to_string(),
                    });
                }
            }
            Ok(Event::Text(e)) => {
                let raw: &str = e.as_ref();
                if strict
                    && open_depth == 0
                    && !raw
                        .bytes()
                        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: "unexpected text outside root XML element".to_string(),
                    });
                }
                if active.is_some() {
                    append_sanitized_text(&mut text_buf, raw, strict)?;
                }
            }
            Ok(Event::CData(e)) => {
                if strict && open_depth == 0 {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: "unexpected CDATA section outside root XML element".to_string(),
                    });
                }
                if active.is_some() {
                    let raw: &str = e.as_ref();
                    append_sanitized_text(&mut text_buf, raw, strict)?;
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if strict && open_depth == 0 {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: "unexpected entity reference outside root XML element".to_string(),
                    });
                }
                if active.is_some() {
                    append_general_ref(&mut text_buf, &e, strict)?;
                }
            }
            Ok(Event::Comment(e)) => {
                if !saw_yuan_sc_recorder && comment_mentions_yuan_recorder(e.as_ref()) {
                    saw_yuan_sc_recorder = true;
                }
            }
            Ok(Event::End(e)) => {
                open_depth = open_depth.saturating_sub(1);
                if let Some(pending) = active.as_ref()
                    && pending.kind().matches_tag(e.name().as_ref())
                    && let Some(pending) = active.take()
                {
                    if !finalize_element(pending, &text_buf, config, pool)? {
                        skipped += 1;
                    }
                    text_buf.clear();
                }
            }
            Ok(Event::Eof) => {
                if strict {
                    if open_depth > 0 || active.is_some() {
                        return Err(Error::Parse {
                            format: InputFormat::Xml,
                            detail: "unexpected EOF: unclosed XML tag".to_string(),
                        });
                    }
                    if root_count == 0 {
                        return Err(Error::Parse {
                            format: InputFormat::Xml,
                            detail: "empty XML document: missing root element".to_string(),
                        });
                    }
                } else if open_depth > 0 || active.is_some() {
                    truncated = true;
                }
                break;
            }
            Ok(_) => {}
            Err(err) => {
                if let Some(io_err) = extract_io_error(&err, max_input) {
                    return Err(io_err);
                }
                if strict {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: err.to_string(),
                    });
                }
                truncated = true;
                break;
            }
        }
    }

    pool.record_skipped(InputFormat::Xml, skipped);
    if truncated {
        pool.push_warning(Warning::TruncatedInput {
            format: InputFormat::Xml,
        });
    }

    Ok(())
}

pub(crate) fn strip_utf8_bom(reader: &mut impl BufRead, max_input: u64) -> Result<()> {
    let available = match reader.fill_buf() {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::FileTooLarge => {
            return Err(Error::ResourceLimitExceeded {
                kind: LimitKind::InputBytes,
                limit: max_input,
            });
        }
        Err(e) => return Err(Error::Io(e)),
    };
    if available.starts_with(&[0xFF, 0xFE]) || available.starts_with(&[0xFE, 0xFF]) {
        return Err(Error::Parse {
            format: InputFormat::Xml,
            detail: "UTF-16 encoded XML is not supported; expected UTF-8".to_string(),
        });
    }
    if available.starts_with(&[0xEF, 0xBB, 0xBF]) {
        reader.consume(3);
    }
    Ok(())
}

pub(crate) fn extract_io_error(err: &quick_xml::Error, max_input: u64) -> Option<Error> {
    if let quick_xml::Error::Io(io_err) = err {
        if io_err.kind() == ErrorKind::FileTooLarge {
            return Some(Error::ResourceLimitExceeded {
                kind: LimitKind::InputBytes,
                limit: max_input,
            });
        }
        return Some(Error::Io(std::io::Error::new(
            io_err.kind(),
            io_err.to_string(),
        )));
    }
    None
}

#[inline]
fn is_yuan_recorder_tag(name: &str) -> bool {
    starts_with_ignore_ascii_case(name.as_bytes(), b"BililiveRecorder")
        || name.eq_ignore_ascii_case("rust-srec")
}

fn comment_mentions_yuan_recorder(comment: &str) -> bool {
    let bytes = comment.as_bytes();
    contains_ignore_ascii_case(bytes, b"BililiveRecorder")
        || contains_ignore_ascii_case(bytes, b"rust-srec")
}

#[inline]
fn starts_with_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

fn contains_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ElementKind {
    Danmaku,
    SuperChat,
    Gift,
    Guard,
}

impl ElementKind {
    #[inline]
    pub(crate) fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "d" => Some(Self::Danmaku),
            "sc" => Some(Self::SuperChat),
            "gift" => Some(Self::Gift),
            "guard" | "toast" => Some(Self::Guard),
            _ => None,
        }
    }

    #[inline]
    fn matches_tag(self, tag: &str) -> bool {
        match self {
            Self::Danmaku => tag == "d",
            Self::SuperChat => tag == "sc",
            Self::Gift => tag == "gift",
            Self::Guard => tag == "guard" || tag == "toast",
        }
    }
}

struct PendingDanmaku {
    time_ms: i64,
    mode: i32,
    fontsize: i32,
    color: u32,
    blocked: BlockReasons,
    user: Option<String>,
    user_uid: Option<u64>,
    user_id_raw: Option<String>,
}

struct PendingSuperChat {
    time_ms: i64,
    price_milli: i64,
    duration_ms: i64,
    user: Option<String>,
    user_uid: Option<u64>,
    user_id_raw: Option<String>,
    fallback_message: Option<String>,
}

struct PendingGift {
    time_ms: i64,
    gift_name: String,
    count: u32,
    price_milli: i64,
    duration_ms: i64,
    user: Option<String>,
    user_uid: Option<u64>,
    user_id_raw: Option<String>,
}

struct PendingGuard {
    time_ms: i64,
    name: String,
    level: GuardLevel,
    count: u32,
    price_milli: i64,
    duration_ms: i64,
    user: Option<String>,
    user_uid: Option<u64>,
    user_id_raw: Option<String>,
}

enum PendingElement {
    Danmaku(PendingDanmaku),
    SuperChat(PendingSuperChat),
    Gift(PendingGift),
    Guard(PendingGuard),
}

impl PendingElement {
    #[inline]
    fn kind(&self) -> ElementKind {
        match self {
            Self::Danmaku(_) => ElementKind::Danmaku,
            Self::SuperChat(_) => ElementKind::SuperChat,
            Self::Gift(_) => ElementKind::Gift,
            Self::Guard(_) => ElementKind::Guard,
        }
    }
}

fn parse_element_attrs(
    kind: ElementKind,
    e: &BytesStart<'_>,
    offset: TimeOffset,
    config: &Config,
    saw_yuan_sc_recorder: bool,
) -> Result<Option<PendingElement>> {
    match kind {
        ElementKind::Danmaku => parse_d_attrs(e, offset, config),
        ElementKind::SuperChat => parse_sc_attrs(e, offset, config, saw_yuan_sc_recorder),
        ElementKind::Gift => parse_gift_attrs(e, offset, config),
        ElementKind::Guard => parse_guard_attrs(e, offset, config),
    }
}

fn parse_d_attrs(
    e: &BytesStart<'_>,
    offset: TimeOffset,
    config: &Config,
) -> Result<Option<PendingElement>> {
    let strict = matches!(config.parse.mode, ParseMode::Strict);
    let mut time_secs: Option<f64> = None;
    let mut raw_mode: Option<i32> = None;
    let mut fontsize: i32 = BASELINE_FONT_SIZE;
    let mut color: u32 = WHITE_RGB;
    let mut p_uid_hash: Option<String> = None;
    let mut user: Option<String> = None;
    let mut user_uid: Option<u64> = None;
    let mut user_id_raw: Option<String> = None;

    let mut attrs = e.attributes();
    attrs.with_checks(strict);
    for attr_res in attrs {
        let attr = match attr_res {
            Ok(a) => a,
            Err(err) => {
                if strict {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: format!("malformed attribute on <d>: {err}"),
                    });
                }
                continue;
            }
        };

        let val_str: &str = attr.value.as_ref();
        match attr.key.as_ref() {
            "p" => {
                // Fast zero-allocation path when `p` contains no XML entities.
                let decoded_p: Cow<'_, str> = if !val_str.contains('&') {
                    Cow::Borrowed(val_str)
                } else {
                    decode_attr_value(val_str, strict)?
                };
                let mut fields = decoded_p.split(',');
                if let Some(f0) = fields.next() {
                    time_secs = parse_f64_prefix(f0).map(|(v, _)| v);
                }
                if let Some(f1) = fields.next() {
                    raw_mode = parse_i32_prefix(f1).map(|(v, _)| v);
                }
                if let Some(f2) = fields.next()
                    && let Some((fs, _)) = parse_i32_prefix(f2)
                {
                    fontsize = fs;
                }
                if let Some(f3) = fields.next()
                    && let Some((c, _)) = parse_u64_prefix(f3)
                {
                    color = (c as u32) & 0x00FF_FFFF;
                }
                // Optional fields: 4 = unix timestamp, 5 = pool, 6 = uid hash
                let _ = fields.next();
                let _ = fields.next();
                if let Some(f6) = fields.next() {
                    let trimmed = f6.trim();
                    if !trimmed.is_empty() && trimmed != "0" {
                        p_uid_hash = Some(trimmed.to_string());
                    }
                }
            }
            "user" => {
                let decoded = decode_attr_value(val_str, strict)?;
                if !decoded.is_empty() {
                    user = Some(decoded.into_owned());
                }
            }
            "uid" => {
                let decoded = decode_attr_value(val_str, strict)?;
                assign_uid_str(&decoded, &mut user_uid, &mut user_id_raw);
            }
            _ => {}
        }
    }

    let (Some(ts), Some(mode_val)) = (time_secs, raw_mode) else {
        if strict {
            return Err(Error::Parse {
                format: InputFormat::Xml,
                detail: "<d> missing required 'p' time/mode fields".to_string(),
            });
        }
        return Ok(None);
    };

    if user_uid.is_none() && user_id_raw.is_none() {
        user_id_raw = p_uid_hash;
    }

    let (blocked, abs_mode) = if mode_val < 0 {
        (BlockReasons::PRE_BLOCKED, mode_val.saturating_abs())
    } else {
        (BlockReasons::empty(), mode_val)
    };

    Ok(Some(PendingElement::Danmaku(PendingDanmaku {
        time_ms: apply_time_offset_ms(ts, offset),
        mode: abs_mode,
        fontsize,
        color,
        blocked,
        user,
        user_uid,
        user_id_raw,
    })))
}

fn parse_sc_attrs(
    e: &BytesStart<'_>,
    offset: TimeOffset,
    config: &Config,
    saw_yuan_sc_recorder: bool,
) -> Result<Option<PendingElement>> {
    let strict = matches!(config.parse.mode, ParseMode::Strict);
    let mut ts: Option<f64> = None;
    let mut user: Option<String> = None;
    let mut user_uid: Option<u64> = None;
    let mut user_id_raw: Option<String> = None;
    let mut price_str: Option<String> = None;
    let mut time_attr: Option<f64> = None;
    let mut has_timestamp_attr = false;
    let mut is_silver = false;
    let mut raw_json: Option<String> = None;

    let mut attrs = e.attributes();
    attrs.with_checks(strict);
    for attr_res in attrs {
        let attr = match attr_res {
            Ok(a) => a,
            Err(err) => {
                if strict {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: format!("malformed attribute on <sc>: {err}"),
                    });
                }
                continue;
            }
        };

        let val_str: &str = attr.value.as_ref();
        match attr.key.as_ref() {
            "ts" => {
                let s = decode_attr_value(val_str, strict)?;
                ts = parse_f64_prefix(&s).map(|(v, _)| v);
            }
            "user" => {
                let s = decode_attr_value(val_str, strict)?;
                if !s.is_empty() {
                    user = Some(s.into_owned());
                }
            }
            "uid" => {
                let s = decode_attr_value(val_str, strict)?;
                assign_uid_str(&s, &mut user_uid, &mut user_id_raw);
            }
            "price" => {
                let s = decode_attr_value(val_str, strict)?;
                price_str = Some(s.into_owned());
            }
            "time" | "duration" => {
                let s = decode_attr_value(val_str, strict)?;
                time_attr = parse_f64_prefix(&s).map(|(v, _)| v);
            }
            "timestamp" => {
                has_timestamp_attr = true;
            }
            "cointype" => {
                let s = decode_attr_value(val_str, strict)?;
                if is_silver_coin(&s) {
                    is_silver = true;
                }
            }
            "raw" => {
                let s = decode_attr_value(val_str, strict)?;
                if !s.is_empty() {
                    raw_json = Some(s.into_owned());
                }
            }
            _ => {}
        }
    }

    let Some(ts_secs) = ts else {
        if strict {
            return Err(Error::Parse {
                format: InputFormat::Xml,
                detail: "<sc> missing required 'ts' attribute".to_string(),
            });
        }
        return Ok(None);
    };

    let mut raw_price_yuan: Option<f64> = None;
    let mut raw_time_secs: Option<f64> = None;
    let mut fallback_message: Option<String> = None;

    if let Some(raw_str) = raw_json.as_deref()
        && let Ok(val) = serde_json::from_str::<Value>(raw_str)
    {
        let data = val.get("data").unwrap_or(&val);
        if let Some(coin) = data.get("coin_type").and_then(Value::as_str)
            && is_silver_coin(coin)
        {
            is_silver = true;
        }
        if let Some(p) = json_number_f64(data.get("price")) {
            raw_price_yuan = Some(p);
        }
        if let Some(t) = json_number_f64(data.get("time")) {
            raw_time_secs = Some(t);
        }
        if user.is_none()
            && let Some(uname) = data
                .get("user_info")
                .and_then(|u| u.get("uname"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            user = Some(uname.to_string());
        }
        if user_uid.is_none() && user_id_raw.is_none() {
            assign_uid_json(data.get("uid"), &mut user_uid, &mut user_id_raw);
        }
        if let Some(msg) = data
            .get("message")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            fallback_message = Some(msg.to_string());
        }
    }

    let price_milli = if is_silver {
        0
    } else {
        resolve_sc_price_milli(
            price_str.as_deref(),
            raw_price_yuan,
            saw_yuan_sc_recorder,
            has_timestamp_attr,
            config.parse.sc_price_unit,
        )
    };

    let duration_ms = match time_attr.filter(|&t| t > 0.0) {
        Some(t) => seconds_to_ms(t),
        None => match raw_time_secs.filter(|&t| t > 0.0) {
            Some(t) => seconds_to_ms(t),
            None => DEFAULT_SC_DURATION_MS,
        },
    };

    Ok(Some(PendingElement::SuperChat(PendingSuperChat {
        time_ms: apply_time_offset_ms(ts_secs, offset),
        price_milli,
        duration_ms,
        user,
        user_uid,
        user_id_raw,
        fallback_message,
    })))
}

fn resolve_sc_price_milli(
    price_attr: Option<&str>,
    raw_price_yuan: Option<f64>,
    saw_yuan_sc_recorder: bool,
    has_timestamp_attr: bool,
    unit: ScPriceUnit,
) -> i64 {
    let parsed_f64 = price_attr
        .and_then(|s| parse_f64_prefix(s).map(|(v, _)| v))
        .unwrap_or(0.0);
    let parsed_i64 = price_attr
        .and_then(|s| parse_i64_prefix(s).map(|(v, _)| v))
        .unwrap_or(0);
    let has_dot = price_attr.is_some_and(|s| s.contains('.'));

    let result = match unit {
        ScPriceUnit::Yuan => (parsed_f64 * 1000.0).round() as i64,
        ScPriceUnit::MilliYuan => parsed_f64.round() as i64,
        ScPriceUnit::Auto => {
            if let Some(raw_yuan) = raw_price_yuan.filter(|&v| v > 0.0) {
                (raw_yuan * 1000.0).round() as i64
            } else if saw_yuan_sc_recorder
                || has_timestamp_attr
                || has_dot
                || (parsed_i64 > 0 && parsed_i64 < 10_000)
            {
                (parsed_f64 * 1000.0).round() as i64
            } else {
                parsed_f64.round() as i64
            }
        }
    };
    result.max(0)
}

fn parse_gift_attrs(
    e: &BytesStart<'_>,
    offset: TimeOffset,
    config: &Config,
) -> Result<Option<PendingElement>> {
    let strict = matches!(config.parse.mode, ParseMode::Strict);
    let mut ts: Option<f64> = None;
    let mut user: Option<String> = None;
    let mut user_uid: Option<u64> = None;
    let mut user_id_raw: Option<String> = None;
    let mut gift_name: Option<String> = None;
    let mut count: u32 = 1;
    let mut price_attr: Option<i64> = None;
    let mut duration_attr: Option<f64> = None;
    let mut is_silver = false;
    let mut raw_json: Option<String> = None;

    let mut attrs = e.attributes();
    attrs.with_checks(strict);
    for attr_res in attrs {
        let attr = match attr_res {
            Ok(a) => a,
            Err(err) => {
                if strict {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: format!("malformed attribute on <gift>: {err}"),
                    });
                }
                continue;
            }
        };

        let val_str: &str = attr.value.as_ref();
        match attr.key.as_ref() {
            "ts" => {
                let s = decode_attr_value(val_str, strict)?;
                ts = parse_f64_prefix(&s).map(|(v, _)| v);
            }
            "user" => {
                let s = decode_attr_value(val_str, strict)?;
                if !s.is_empty() {
                    user = Some(s.into_owned());
                }
            }
            "uid" => {
                let s = decode_attr_value(val_str, strict)?;
                assign_uid_str(&s, &mut user_uid, &mut user_id_raw);
            }
            "giftname" => {
                let s = decode_attr_value(val_str, strict)?;
                if !s.is_empty() {
                    gift_name = Some(s.into_owned());
                }
            }
            "giftcount" | "count" => {
                let s = decode_attr_value(val_str, strict)?;
                if let Some((n, _)) = parse_u64_prefix(&s) {
                    count = (n.min(u64::from(u32::MAX)) as u32).max(1);
                }
            }
            "price" => {
                let s = decode_attr_value(val_str, strict)?;
                if let Some((p, _)) = parse_f64_prefix(&s) {
                    price_attr = Some((p.round() as i64).max(0));
                }
            }
            "cointype" => {
                let s = decode_attr_value(val_str, strict)?;
                if is_silver_coin(&s) {
                    is_silver = true;
                }
            }
            "time" | "duration" => {
                let s = decode_attr_value(val_str, strict)?;
                duration_attr = parse_f64_prefix(&s).map(|(v, _)| v);
            }
            "raw" => {
                let s = decode_attr_value(val_str, strict)?;
                if !s.is_empty() {
                    raw_json = Some(s.into_owned());
                }
            }
            _ => {}
        }
    }

    let Some(ts_secs) = ts else {
        if strict {
            return Err(Error::Parse {
                format: InputFormat::Xml,
                detail: "<gift> missing required 'ts' attribute".to_string(),
            });
        }
        return Ok(None);
    };

    let mut raw_price: Option<i64> = None;
    let mut raw_stay_time: Option<f64> = None;

    if let Some(raw_str) = raw_json.as_deref()
        && let Ok(val) = serde_json::from_str::<Value>(raw_str)
    {
        let data = val.get("data").unwrap_or(&val);
        if gift_name.is_none()
            && let Some(name) = data
                .get("giftName")
                .or_else(|| data.get("gift_name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            gift_name = Some(name.to_string());
        }
        if let Some(coin) = data.get("coin_type").and_then(Value::as_str)
            && is_silver_coin(coin)
        {
            is_silver = true;
        }
        if user.is_none()
            && let Some(uname) = data
                .get("uname")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            user = Some(uname.to_string());
        }
        if user_uid.is_none() && user_id_raw.is_none() {
            assign_uid_json(data.get("uid"), &mut user_uid, &mut user_id_raw);
        }
        if let Some(p) = json_number_f64(data.get("price")) {
            raw_price = Some((p.round() as i64).max(0));
        }
        if let Some(stay) = json_number_f64(data.get("combo_stay_time")) {
            raw_stay_time = Some(stay);
        }
    }

    let price_milli = if is_silver {
        0
    } else {
        price_attr.or(raw_price).unwrap_or(0)
    };

    let duration_ms = match duration_attr.filter(|&d| d > 0.0) {
        Some(d) => seconds_to_ms(d),
        None => match raw_stay_time.filter(|&d| d > 0.0) {
            Some(d) => seconds_to_ms(d),
            None => DEFAULT_GIFT_DURATION_MS,
        },
    };

    Ok(Some(PendingElement::Gift(PendingGift {
        time_ms: apply_time_offset_ms(ts_secs, offset),
        gift_name: gift_name.unwrap_or_default(),
        count,
        price_milli,
        duration_ms,
        user,
        user_uid,
        user_id_raw,
    })))
}

fn parse_guard_attrs(
    e: &BytesStart<'_>,
    offset: TimeOffset,
    config: &Config,
) -> Result<Option<PendingElement>> {
    let strict = matches!(config.parse.mode, ParseMode::Strict);
    let mut ts: Option<f64> = None;
    let mut user: Option<String> = None;
    let mut user_uid: Option<u64> = None;
    let mut user_id_raw: Option<String> = None;
    let mut level_num: Option<u32> = None;
    let mut count: u32 = 1;
    let mut name: Option<String> = None;
    let mut price_attr: Option<i64> = None;
    let mut duration_attr: Option<f64> = None;
    let mut raw_json: Option<String> = None;

    let mut attrs = e.attributes();
    attrs.with_checks(strict);
    for attr_res in attrs {
        let attr = match attr_res {
            Ok(a) => a,
            Err(err) => {
                if strict {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: format!("malformed attribute on <guard>: {err}"),
                    });
                }
                continue;
            }
        };

        let val_str: &str = attr.value.as_ref();
        match attr.key.as_ref() {
            "ts" => {
                let s = decode_attr_value(val_str, strict)?;
                ts = parse_f64_prefix(&s).map(|(v, _)| v);
            }
            "user" => {
                let s = decode_attr_value(val_str, strict)?;
                if !s.is_empty() {
                    user = Some(s.into_owned());
                }
            }
            "uid" => {
                let s = decode_attr_value(val_str, strict)?;
                assign_uid_str(&s, &mut user_uid, &mut user_id_raw);
            }
            "level" => {
                let s = decode_attr_value(val_str, strict)?;
                if let Some((lvl, _)) = parse_u64_prefix(&s) {
                    level_num = Some(lvl.min(u64::from(u32::MAX)) as u32);
                }
            }
            "count" => {
                let s = decode_attr_value(val_str, strict)?;
                if let Some((n, _)) = parse_u64_prefix(&s) {
                    count = (n.min(u64::from(u32::MAX)) as u32).max(1);
                }
            }
            "giftname" | "role_name" => {
                let s = decode_attr_value(val_str, strict)?;
                if !s.is_empty() {
                    name = Some(s.into_owned());
                }
            }
            "price" => {
                let s = decode_attr_value(val_str, strict)?;
                if let Some((p, _)) = parse_f64_prefix(&s) {
                    price_attr = Some((p.round() as i64).max(0));
                }
            }
            "time" | "duration" => {
                let s = decode_attr_value(val_str, strict)?;
                duration_attr = parse_f64_prefix(&s).map(|(v, _)| v);
            }
            "raw" => {
                let s = decode_attr_value(val_str, strict)?;
                if !s.is_empty() {
                    raw_json = Some(s.into_owned());
                }
            }
            _ => {}
        }
    }

    let Some(ts_secs) = ts else {
        if strict {
            return Err(Error::Parse {
                format: InputFormat::Xml,
                detail: "<guard> missing required 'ts' attribute".to_string(),
            });
        }
        return Ok(None);
    };

    let mut raw_price: Option<i64> = None;

    if let Some(raw_str) = raw_json.as_deref()
        && let Ok(val) = serde_json::from_str::<Value>(raw_str)
    {
        let data = val.get("data").unwrap_or(&val);
        if level_num.is_none()
            && let Some(lvl) = data.get("guard_level").and_then(Value::as_u64)
        {
            level_num = Some(lvl.min(u64::from(u32::MAX)) as u32);
        }
        if name.is_none()
            && let Some(rn) = data
                .get("role_name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            name = Some(rn.to_string());
        }
        if user.is_none()
            && let Some(uname) = data
                .get("username")
                .or_else(|| data.get("uname"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            user = Some(uname.to_string());
        }
        if user_uid.is_none() && user_id_raw.is_none() {
            assign_uid_json(data.get("uid"), &mut user_uid, &mut user_id_raw);
        }
        if let Some(p) = json_number_f64(data.get("price")) {
            raw_price = Some((p.round() as i64).max(0));
        }
    }

    let level = GuardLevel::from_level(level_num.unwrap_or(3));
    let resolved_name = name.unwrap_or_else(|| level.default_title().to_string());
    let price_milli = price_attr
        .or(raw_price)
        .filter(|&p| p > 0)
        .unwrap_or_else(|| level.default_price_milli());
    let duration_ms = match duration_attr.filter(|&d| d > 0.0) {
        Some(d) => seconds_to_ms(d),
        None => DEFAULT_GUARD_DURATION_MS,
    };

    Ok(Some(PendingElement::Guard(PendingGuard {
        time_ms: apply_time_offset_ms(ts_secs, offset),
        name: resolved_name,
        level,
        count,
        price_milli,
        duration_ms,
        user,
        user_uid,
        user_id_raw,
    })))
}

fn finalize_element(
    pending: PendingElement,
    body_text: &str,
    config: &Config,
    pool: &mut Pool,
) -> Result<bool> {
    let strict = matches!(config.parse.mode, ParseMode::Strict);
    match pending {
        PendingElement::Danmaku(d) => {
            let (payload, text_span) = match d.mode {
                1..=3 => (
                    RecordPayload::Normal(NormalMode::R2L),
                    pool.arena.intern(body_text)?,
                ),
                4 => (
                    RecordPayload::Normal(NormalMode::Bottom),
                    pool.arena.intern(body_text)?,
                ),
                5 => (
                    RecordPayload::Normal(NormalMode::Top),
                    pool.arena.intern(body_text)?,
                ),
                6 => (
                    RecordPayload::Normal(NormalMode::L2R),
                    pool.arena.intern(body_text)?,
                ),
                7 => {
                    let Some(parsed) = parse_special_payload(body_text) else {
                        if strict {
                            return Err(Error::Parse {
                                format: InputFormat::Xml,
                                detail: "malformed Mode-7 special danmaku payload".to_string(),
                            });
                        }
                        return Ok(false);
                    };
                    let font_name = pool.arena.intern(&parsed.font_name)?;
                    let text_span = pool.arena.intern(&parsed.text)?;
                    (
                        RecordPayload::Special(Box::new(SpecialRecord {
                            params: parsed.params,
                            font_name,
                        })),
                        text_span,
                    )
                }
                8 => (RecordPayload::Code, pool.arena.intern(body_text)?),
                other => (RecordPayload::Unknown(other), pool.arena.intern(body_text)?),
            };

            let (has_user, user_name) = intern_optional_user(&mut pool.arena, d.user.as_deref())?;
            let user_id_raw = intern_optional_str(&mut pool.arena, d.user_id_raw.as_deref())?;

            pool.push_record(DanmakuRecord {
                time_ms: d.time_ms,
                seq: 0,
                fontsize: d.fontsize,
                color: d.color,
                blocked: d.blocked,
                has_user,
                user_uid: d.user_uid,
                user_id_raw,
                user_name,
                text: text_span,
                payload,
            })?;
            Ok(true)
        }
        PendingElement::SuperChat(sc) => {
            let raw_text = if body_text.is_empty() {
                sc.fallback_message.as_deref().unwrap_or("")
            } else {
                body_text
            };
            let text_span = pool.arena.intern(raw_text)?;
            let (has_user, user_name) = intern_optional_user(&mut pool.arena, sc.user.as_deref())?;
            let user_id_raw = intern_optional_str(&mut pool.arena, sc.user_id_raw.as_deref())?;

            pool.push_record(DanmakuRecord {
                time_ms: sc.time_ms,
                seq: 0,
                fontsize: BASELINE_FONT_SIZE,
                color: WHITE_RGB,
                blocked: BlockReasons::empty(),
                has_user,
                user_uid: sc.user_uid,
                user_id_raw,
                user_name,
                text: text_span,
                payload: RecordPayload::SuperChat(SuperChat {
                    price_milli: sc.price_milli,
                    duration_ms: sc.duration_ms,
                }),
            })?;
            Ok(true)
        }
        PendingElement::Gift(g) => {
            let text_span = pool.arena.intern(body_text)?;
            let name_span = pool.arena.intern(&g.gift_name)?;
            let (has_user, user_name) = intern_optional_user(&mut pool.arena, g.user.as_deref())?;
            let user_id_raw = intern_optional_str(&mut pool.arena, g.user_id_raw.as_deref())?;

            pool.push_record(DanmakuRecord {
                time_ms: g.time_ms,
                seq: 0,
                fontsize: BASELINE_FONT_SIZE,
                color: WHITE_RGB,
                blocked: BlockReasons::empty(),
                has_user,
                user_uid: g.user_uid,
                user_id_raw,
                user_name,
                text: text_span,
                payload: RecordPayload::Gift(GiftRecord {
                    name: name_span,
                    count: g.count,
                    price_milli: g.price_milli,
                    duration_ms: g.duration_ms,
                }),
            })?;
            Ok(true)
        }
        PendingElement::Guard(gd) => {
            let text_span = pool.arena.intern(body_text)?;
            let name_span = pool.arena.intern(&gd.name)?;
            let (has_user, user_name) = intern_optional_user(&mut pool.arena, gd.user.as_deref())?;
            let user_id_raw = intern_optional_str(&mut pool.arena, gd.user_id_raw.as_deref())?;

            pool.push_record(DanmakuRecord {
                time_ms: gd.time_ms,
                seq: 0,
                fontsize: BASELINE_FONT_SIZE,
                color: WHITE_RGB,
                blocked: BlockReasons::empty(),
                has_user,
                user_uid: gd.user_uid,
                user_id_raw,
                user_name,
                text: text_span,
                payload: RecordPayload::Guard(GuardRecord {
                    name: name_span,
                    level: gd.level,
                    count: gd.count,
                    price_milli: gd.price_milli,
                    duration_ms: gd.duration_ms,
                }),
            })?;
            Ok(true)
        }
    }
}

fn intern_optional_user(arena: &mut StringArena, user: Option<&str>) -> Result<(bool, TextSpan)> {
    match user {
        Some(u) if !u.is_empty() => Ok((true, arena.intern(u)?)),
        _ => Ok((false, TextSpan::EMPTY)),
    }
}

fn intern_optional_str(arena: &mut StringArena, value: Option<&str>) -> Result<TextSpan> {
    match value {
        Some(s) if !s.is_empty() => arena.intern(s),
        _ => Ok(TextSpan::EMPTY),
    }
}

fn assign_uid_str(raw: &str, user_uid: &mut Option<u64>, user_id_raw: &mut Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit())
        && let Ok(uid) = trimmed.parse::<u64>()
    {
        *user_uid = Some(uid);
        *user_id_raw = None;
    } else {
        *user_uid = None;
        *user_id_raw = Some(trimmed.to_string());
    }
}

fn assign_uid_json(
    val: Option<&Value>,
    user_uid: &mut Option<u64>,
    user_id_raw: &mut Option<String>,
) {
    let Some(v) = val else {
        return;
    };
    if let Some(u) = v.as_u64() {
        *user_uid = Some(u);
    } else if let Some(s) = v.as_str() {
        assign_uid_str(s, user_uid, user_id_raw);
    }
}

fn json_number_f64(val: Option<&Value>) -> Option<f64> {
    let v = val?;
    if let Some(n) = v.as_f64() {
        n.is_finite().then_some(n)
    } else if let Some(s) = v.as_str() {
        parse_f64_prefix(s).map(|(n, _)| n)
    } else {
        None
    }
}

#[inline]
fn is_silver_coin(coin: &str) -> bool {
    let trimmed = coin.trim();
    trimmed.eq_ignore_ascii_case("silver") || trimmed == "银瓜子"
}

fn decode_attr_value(raw_str: &str, strict: bool) -> Result<Cow<'_, str>> {
    let unescaped: Cow<'_, str> = if raw_str.contains('&') {
        match quick_xml::escape::unescape(raw_str) {
            Ok(val) => val,
            Err(err) => {
                if strict {
                    return Err(Error::Parse {
                        format: InputFormat::Xml,
                        detail: format!("invalid XML entity in attribute: {err}"),
                    });
                }
                Cow::Owned(unescape_xml_lenient(raw_str))
            }
        }
    } else {
        Cow::Borrowed(raw_str)
    };

    if unescaped.chars().all(is_valid_xml_char) {
        return Ok(unescaped);
    }
    if strict {
        return Err(Error::Parse {
            format: InputFormat::Xml,
            detail: "illegal XML 1.0 control character encountered".to_string(),
        });
    }
    let cleaned: String = unescaped
        .chars()
        .filter(|&c| is_valid_xml_char(c))
        .collect();
    Ok(Cow::Owned(cleaned))
}

fn append_sanitized_text(out: &mut String, s: &str, strict: bool) -> Result<()> {
    if s.chars().all(is_valid_xml_char) {
        out.push_str(s);
        return Ok(());
    }
    if strict {
        return Err(Error::Parse {
            format: InputFormat::Xml,
            detail: "illegal XML 1.0 control character in element text".to_string(),
        });
    }
    for ch in s.chars() {
        if is_valid_xml_char(ch) {
            out.push(ch);
        }
    }
    Ok(())
}

fn append_general_ref(
    out: &mut String,
    r: &quick_xml::events::BytesRef<'_>,
    strict: bool,
) -> Result<()> {
    match r.resolve_char_ref() {
        Ok(Some(ch)) => {
            if is_valid_xml_char(ch) {
                out.push(ch);
            } else if strict {
                return Err(Error::Parse {
                    format: InputFormat::Xml,
                    detail: format!("illegal XML 1.0 character reference U+{:04X}", ch as u32),
                });
            }
            return Ok(());
        }
        Ok(None) => {}
        Err(err) => {
            if strict {
                return Err(Error::Parse {
                    format: InputFormat::Xml,
                    detail: format!("invalid numeric character reference: {err}"),
                });
            }
            let raw: &str = r.as_ref();
            out.push('&');
            out.push_str(raw);
            out.push(';');
            return Ok(());
        }
    }

    let name: &str = r.as_ref();
    if let Some(resolved) = quick_xml::escape::resolve_xml_entity(name) {
        out.push_str(resolved);
    } else if strict {
        return Err(Error::Parse {
            format: InputFormat::Xml,
            detail: format!("unknown XML entity '&{name};'"),
        });
    } else {
        out.push('&');
        out.push_str(name);
        out.push(';');
    }
    Ok(())
}

/// Leniently unescape known XML entities and numeric references without failing on bare `&`.
fn unescape_xml_lenient(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(semi) = memchr::memchr(b';', &bytes[i + 1..(i + 14).min(bytes.len())])
        {
            let entity = &s[i + 1..i + 1 + semi];
            if let Some(resolved) = quick_xml::escape::resolve_xml_entity(entity) {
                out.push_str(resolved);
                i += semi + 2;
                continue;
            }
            if let Some(num) = entity.strip_prefix('#') {
                let cp = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X'))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    num.parse::<u32>().ok()
                };
                if let Some(ch) = cp.and_then(char::from_u32) {
                    if is_valid_xml_char(ch) {
                        out.push(ch);
                    }
                    i += semi + 2;
                    continue;
                }
            }
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn parse_str(xml: &str, config: &Config) -> Result<Pool> {
        let mut pool = Pool::default();
        let mut cursor = Cursor::new(xml.as_bytes());
        parse_xml(&mut cursor, TimeOffset::ZERO, config, &mut pool)?;
        Ok(pool)
    }

    #[test]
    fn parses_bilibili_4_field_and_modes_and_numeric_entities() {
        let xml = "\u{FEFF}<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<i>
  <d p=\"1.5,1,25,16777215\">Hello &amp; &#128514; &#x1F602;</d>
  <d p=\"2.0,2,25,16711680\">Mode2Scroll</d>
  <d p=\"3.0,3,30,65280\">Mode3Scroll</d>
  <d p=\"4.0,-5,25,255\" user=\"Alice\" uid=\"9876543210\">PreBlockedTop</d>
  <d p=\"5.0,7,36,16777215\">[0.1,0.2,&quot;1-0.5&quot;,4.0,&quot;Hi \\&quot;M7\\&quot;/nL2&quot;,15,0,0.8,0.2,500,100,1,&quot;SimHei&quot;,0]</d>
</i>";
        let pool = parse_str(xml, &Config::default()).unwrap();
        assert_eq!(pool.len(), 5);

        let d0 = &pool.items[0];
        assert_eq!(d0.time_ms, 1500);
        assert_eq!(d0.color, 0x00FF_FFFF);
        assert_eq!(d0.payload, RecordPayload::Normal(NormalMode::R2L));
        assert_eq!(pool.arena.get(d0.text), "Hello & 😂 😂");

        assert_eq!(
            pool.items[1].payload,
            RecordPayload::Normal(NormalMode::R2L)
        );
        assert_eq!(pool.items[1].color, 0x00FF_0000);
        assert_eq!(
            pool.items[2].payload,
            RecordPayload::Normal(NormalMode::R2L)
        );

        let d3 = &pool.items[3];
        assert_eq!(d3.payload, RecordPayload::Normal(NormalMode::Top));
        assert!(d3.blocked.contains(BlockReasons::PRE_BLOCKED));
        assert!(d3.has_user);
        assert_eq!(pool.arena.get(d3.user_name), "Alice");
        assert_eq!(d3.user_uid, Some(9_876_543_210));

        let d4 = &pool.items[4];
        assert_eq!(pool.arena.get(d4.text), "Hi \"M7\"\nL2");
        let RecordPayload::Special(sp) = &d4.payload else {
            panic!("expected Special payload");
        };
        assert_eq!(sp.params.exist_ms, 4000);
        assert_eq!(sp.params.fade_start, 0);
        assert_eq!(sp.params.fade_end, 128);
        assert_eq!(pool.arena.get(sp.font_name), "SimHei");
    }

    #[test]
    fn parses_live_sc_gift_and_guard_across_recorders() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<i>
  <BililiveRecorder version="2.0"/>
  <sc ts="10.5" user="Carol" uid="42" price="30" time="60">Nice stream</sc>
  <sc ts="12.0" user="Dave" uid="43" price="50" time="0" timestamp="1700000012000">ZeroTimeSC</sc>
  <gift ts="15.0" user="Bob" uid="u1" giftname="Rocket" giftcount="3" price="1000" cointype="gold"/>
  <gift ts="16.0" user="Eve" uid="44" giftname="Free" giftcount="5" price="100" cointype="银瓜子"/>
  <guard ts="20.0" user="Frank" uid="45" level="1" count="2"/>
  <toast ts="25.0" user="Grace" uid="46" level="3" count="1" giftname="舰长" price="198000"/>
</i>"#;
        let pool = parse_str(xml, &Config::default()).unwrap();
        assert_eq!(pool.len(), 6);

        assert_eq!(
            pool.items[0].payload,
            RecordPayload::SuperChat(SuperChat {
                price_milli: 30_000,
                duration_ms: 60_000,
            })
        );
        assert_eq!(pool.arena.get(pool.items[0].text), "Nice stream");

        assert_eq!(
            pool.items[1].payload,
            RecordPayload::SuperChat(SuperChat {
                price_milli: 50_000,
                duration_ms: 30_000,
            })
        );

        let RecordPayload::Gift(g0) = pool.items[2].payload else {
            panic!("expected Gift");
        };
        assert_eq!(pool.arena.get(g0.name), "Rocket");
        assert_eq!(g0.count, 3);
        assert_eq!(g0.price_milli, 1000);
        assert_eq!(g0.duration_ms, DEFAULT_GIFT_DURATION_MS);
        assert_eq!(pool.items[2].user_uid, None);
        assert_eq!(pool.arena.get(pool.items[2].user_id_raw), "u1");

        let RecordPayload::Gift(g1) = pool.items[3].payload else {
            panic!("expected Gift");
        };
        assert_eq!(g1.price_milli, 0);

        let RecordPayload::Guard(gd0) = pool.items[4].payload else {
            panic!("expected Guard");
        };
        assert_eq!(gd0.level, GuardLevel::Governor);
        assert_eq!(gd0.price_milli, 19_998_000);
        assert_eq!(gd0.duration_ms, DEFAULT_GUARD_DURATION_MS);
        assert_eq!(pool.arena.get(gd0.name), "总督");

        let RecordPayload::Guard(gd1) = pool.items[5].payload else {
            panic!("expected Guard");
        };
        assert_eq!(gd1.level, GuardLevel::Captain);
        assert_eq!(gd1.price_milli, 198_000);
    }

    #[test]
    fn handles_cdata_malformed_numeric_refs_non_positive_fontsize_utf16_and_strict_structure() {
        let lenient_xml = r#"<i>
            <d p="1.0,1,0,16777215" user="&#128514; ends with &#"><![CDATA[raw <tag> & text]]></d>
            <d p="2.0,1,-5,16777215" user="&#55357; a&#b">&#128514; &#55357; &#b; &unknown;</d>
            <d p="3.0,1,,16777215">FallbackFs</d>
        </i>"#;
        let lenient_cfg = Config::default();
        let pool = parse_str(lenient_xml, &lenient_cfg).unwrap();
        assert_eq!(pool.len(), 3);

        assert_eq!(pool.items[0].fontsize, 0);
        assert_eq!(pool.arena.get(pool.items[0].user_name), "😂 ends with &#");
        assert_eq!(pool.arena.get(pool.items[0].text), "raw <tag> & text");

        assert_eq!(pool.items[1].fontsize, -5);
        assert_eq!(pool.arena.get(pool.items[1].user_name), "&#55357; a&#b");
        assert_eq!(
            pool.arena.get(pool.items[1].text),
            "😂 &#55357; &#b; &unknown;"
        );

        assert_eq!(pool.items[2].fontsize, BASELINE_FONT_SIZE);

        let truncated = "<?xml version=\"1.0\"?>\n<i>\n<d p=\"1.0,1,25,16777215\">First</d>\n<d p=\"2.0,1,25,16777215\">Half";
        let lenient_truncated = parse_str(truncated, &lenient_cfg).unwrap();
        assert_eq!(lenient_truncated.len(), 1);
        assert_eq!(
            lenient_truncated.arena.get(lenient_truncated.items[0].text),
            "First"
        );
        assert_eq!(
            lenient_truncated.warnings(),
            &[Warning::TruncatedInput {
                format: InputFormat::Xml
            }]
        );
        assert_eq!(parse_str("", &lenient_cfg).unwrap().len(), 0);
        assert_eq!(parse_str("<i></i>", &lenient_cfg).unwrap().len(), 0);
        assert_eq!(parse_str("<i>", &lenient_cfg).unwrap().len(), 0);
        assert_eq!(
            parse_str("<i><d p=\"1,1,25,0\"><x/>ok</d></i>", &lenient_cfg)
                .unwrap()
                .len(),
            1
        );

        let mut strict_cfg = Config::default();
        strict_cfg.parse.mode = ParseMode::Strict;

        let utf16_le: &[u8] = &[0xFF, 0xFE, b'<', 0x00, b'i', 0x00, b'/', 0x00, b'>', 0x00];
        let utf16_be: &[u8] = &[0xFE, 0xFF, 0x00, b'<', 0x00, b'i', 0x00, b'/', 0x00, b'>'];
        for bom_input in [utf16_le, utf16_be] {
            for cfg in [&lenient_cfg, &strict_cfg] {
                let mut bom_pool = Pool::default();
                let err = parse_xml(
                    &mut Cursor::new(bom_input),
                    TimeOffset::ZERO,
                    cfg,
                    &mut bom_pool,
                )
                .unwrap_err();
                match err {
                    Error::Parse {
                        format: InputFormat::Xml,
                        detail,
                    } => {
                        assert!(detail.contains("UTF-16"), "unexpected detail: {detail}");
                    }
                    other => panic!("expected XML UTF-16 Parse error, got {other:?}"),
                }
            }
        }

        assert_eq!(parse_str("<i></i>", &strict_cfg).unwrap().len(), 0);
        assert_eq!(parse_str("<i/>", &strict_cfg).unwrap().len(), 0);

        for invalid_strict in [
            "",
            "<!-- comment only -->",
            "not xml at all",
            "<i/><i/>",
            "<!DOCTYPE i><i/>",
            "<i><d p=\"1,1,25,0\"><x/></d></i>",
            "<i><d p=\"1,1,25,0\"><x>nested</x></d></i>",
            "<i><d p=\"1,1,25,0\">&#55357;</d></i>",
            truncated,
        ] {
            let err = parse_str(invalid_strict, &strict_cfg).unwrap_err();
            assert!(
                matches!(
                    err,
                    Error::Parse {
                        format: InputFormat::Xml,
                        ..
                    }
                ),
                "expected Parse error for {invalid_strict:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn sc_price_unit_auto_distinguishes_yuan_and_milli_yuan() {
        let xml = r#"<i>
            <sc ts="1.0" price="50" time="30">SmallYuan</sc>
            <sc ts="2.0" price="30000" time="30">MilliYuan</sc>
            <sc ts="3.0" price="30000" raw="{&quot;price&quot;:30}" time="30">RawYuan</sc>
        </i>"#;
        let pool = parse_str(xml, &Config::default()).unwrap();
        assert_eq!(
            pool.items[0].payload,
            RecordPayload::SuperChat(SuperChat {
                price_milli: 50_000,
                duration_ms: 30_000,
            })
        );
        assert_eq!(
            pool.items[1].payload,
            RecordPayload::SuperChat(SuperChat {
                price_milli: 30_000,
                duration_ms: 30_000,
            })
        );
        assert_eq!(
            pool.items[2].payload,
            RecordPayload::SuperChat(SuperChat {
                price_milli: 30_000,
                duration_ms: 30_000,
            })
        );
    }
}
