//! SubStation Alpha v4+ (`.ass`) reverse parser recovering normal and Mode-7 danmaku.

use std::io::{BufRead, ErrorKind};

use rustc_hash::FxHashMap;

use crate::config::{Config, ParseMode};
use crate::error::{Error, LimitKind, Result, Warning};
use crate::escape::unescape_ass_text;
use crate::model::{
    BASELINE_FONT_SIZE, BlockReasons, DanmakuRecord, InputFormat, MAX_ASS_MS, NormalMode, Pool,
    RecordPayload, SpecialParams, SpecialRecord, TextSpan, TimeOffset, WHITE_RGB,
};
use crate::parser::number::{parse_ass_time_ms, parse_f64_prefix, parse_i32_prefix};

/// Parse an ASS subtitle file back into `pool`.
///
/// Handles UTF-8 BOM, dynamic `Format:` column layouts in `[V4+ Styles]` and `[Events]`,
/// both `Dialogue:` and `Comment:` lines (marking `Comment:` with [`BlockReasons::PRE_BLOCKED`]),
/// DanmakuFactory style names (`R2L`, `L2R`, `TOP`, `BTM`, `SP`), and third-party ASS
/// coordinate heuristics.
pub(crate) fn parse_ass(
    reader: &mut impl BufRead,
    offset: TimeOffset,
    config: &Config,
    pool: &mut Pool,
) -> Result<()> {
    let strict = matches!(config.parse.mode, ParseMode::Strict);
    let shift_ms = offset.as_millis();

    let mut section = Section::None;
    let mut play_res_x: f64 = 1920.0;
    let mut play_res_y: f64 = 1080.0;
    let mut style_format = StyleFormat::default();
    let mut event_format = EventFormat::default();
    let mut styles: FxHashMap<String, AssStyleDef> = FxHashMap::default();
    let mut line_buf = String::with_capacity(512);
    let mut is_first_line = true;
    let mut skipped = 0usize;
    let mut truncated = false;

    loop {
        line_buf.clear();
        let bytes_read = match reader.read_line(&mut line_buf) {
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::FileTooLarge => {
                return Err(Error::ResourceLimitExceeded {
                    kind: LimitKind::InputBytes,
                    limit: config.parse.limits.max_input_bytes,
                });
            }
            Err(e) => return Err(Error::Io(e)),
        };
        if bytes_read == 0 {
            break;
        }

        let raw_line = if is_first_line {
            is_first_line = false;
            line_buf.strip_prefix('\u{FEFF}').unwrap_or(&line_buf)
        } else {
            &line_buf
        };
        let ended_with_newline = raw_line.ends_with('\n') || raw_line.ends_with('\r');

        let line_no_nl = raw_line.trim_end_matches(['\r', '\n']);
        let leading_trimmed = line_no_nl.trim_start();
        let trimmed = leading_trimmed.trim_end();
        if trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }

        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = Section::from_header(trimmed);
            continue;
        }

        match section {
            Section::ScriptInfo => {
                if let Some((key, val)) = trimmed.split_once(':') {
                    let key_trimmed = key.trim();
                    if key_trimmed.eq_ignore_ascii_case("PlayResX") {
                        if let Some((v, _)) = parse_f64_prefix(val)
                            && v > 0.0
                        {
                            play_res_x = v;
                        }
                    } else if key_trimmed.eq_ignore_ascii_case("PlayResY")
                        && let Some((v, _)) = parse_f64_prefix(val)
                        && v > 0.0
                    {
                        play_res_y = v;
                    }
                }
            }
            Section::Styles => {
                if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "Format:") {
                    style_format = StyleFormat::parse(rest);
                } else if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "Style:") {
                    parse_style_line(rest, &style_format, &mut styles);
                }
            }
            Section::Events => {
                if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "Format:") {
                    event_format = EventFormat::parse(rest);
                } else if let Some(rest) =
                    strip_prefix_ignore_ascii_case(leading_trimmed, "Dialogue:")
                {
                    parse_event_line(
                        rest,
                        false,
                        ended_with_newline,
                        &event_format,
                        &styles,
                        play_res_x,
                        play_res_y,
                        shift_ms,
                        config,
                        strict,
                        &mut skipped,
                        &mut truncated,
                        pool,
                    )?;
                } else if let Some(rest) =
                    strip_prefix_ignore_ascii_case(leading_trimmed, "Comment:")
                {
                    parse_event_line(
                        rest,
                        true,
                        ended_with_newline,
                        &event_format,
                        &styles,
                        play_res_x,
                        play_res_y,
                        shift_ms,
                        config,
                        strict,
                        &mut skipped,
                        &mut truncated,
                        pool,
                    )?;
                }
            }
            Section::None | Section::Other => {}
        }
    }

    pool.record_skipped(InputFormat::Ass, skipped);
    if truncated {
        pool.push_warning(Warning::TruncatedInput {
            format: InputFormat::Ass,
        });
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    ScriptInfo,
    Styles,
    Events,
    Other,
}

impl Section {
    fn from_header(header: &str) -> Self {
        let inner = header
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .map(str::trim)
            .unwrap_or("");
        if inner.eq_ignore_ascii_case("Script Info") {
            Self::ScriptInfo
        } else if inner.eq_ignore_ascii_case("V4+ Styles")
            || inner.eq_ignore_ascii_case("V4 Styles")
        {
            Self::Styles
        } else if inner.eq_ignore_ascii_case("Events") {
            Self::Events
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct AssStyleDef {
    font_size: i32,
    primary_color_rgb: u32,
    alignment: u8,
}

#[derive(Debug, Clone, Copy)]
struct StyleFormat {
    name_col: usize,
    fontsize_col: usize,
    primary_color_col: usize,
    alignment_col: Option<usize>,
}

impl Default for StyleFormat {
    fn default() -> Self {
        // Standard 23-column V4+ Styles Format:
        // 0:Name, 1:Fontname, 2:Fontsize, 3:PrimaryColour, ..., 18:Alignment, ...
        Self {
            name_col: 0,
            fontsize_col: 2,
            primary_color_col: 3,
            alignment_col: Some(18),
        }
    }
}

impl StyleFormat {
    fn parse(spec: &str) -> Self {
        let mut fmt = Self::default();
        let mut found_alignment = false;
        for (idx, col) in spec.split(',').enumerate() {
            let name = col.trim();
            if name.eq_ignore_ascii_case("Name") {
                fmt.name_col = idx;
            } else if name.eq_ignore_ascii_case("Fontsize") {
                fmt.fontsize_col = idx;
            } else if name.eq_ignore_ascii_case("PrimaryColour")
                || name.eq_ignore_ascii_case("PrimaryColor")
            {
                fmt.primary_color_col = idx;
            } else if name.eq_ignore_ascii_case("Alignment") {
                fmt.alignment_col = Some(idx);
                found_alignment = true;
            }
        }
        if !found_alignment {
            fmt.alignment_col = None;
        }
        fmt
    }
}

#[derive(Debug, Clone, Copy)]
struct EventFormat {
    start_col: usize,
    end_col: usize,
    style_col: usize,
    text_col: usize,
    num_cols: usize,
}

impl Default for EventFormat {
    fn default() -> Self {
        // Standard 10-column Events Format:
        // 0:Layer, 1:Start, 2:End, 3:Style, 4:Name, 5:MarginL, 6:MarginR, 7:MarginV, 8:Effect, 9:Text
        Self {
            start_col: 1,
            end_col: 2,
            style_col: 3,
            text_col: 9,
            num_cols: 10,
        }
    }
}

impl EventFormat {
    fn parse(spec: &str) -> Self {
        let mut fmt = Self::default();
        let mut count = 0usize;
        for (idx, col) in spec.split(',').enumerate() {
            count = idx + 1;
            let name = col.trim();
            if name.eq_ignore_ascii_case("Start") {
                fmt.start_col = idx;
            } else if name.eq_ignore_ascii_case("End") {
                fmt.end_col = idx;
            } else if name.eq_ignore_ascii_case("Style") {
                fmt.style_col = idx;
            } else if name.eq_ignore_ascii_case("Text") {
                fmt.text_col = idx;
            }
        }
        if count > 0 {
            fmt.num_cols = count;
        }
        fmt
    }
}

fn parse_style_line(rest: &str, fmt: &StyleFormat, styles: &mut FxHashMap<String, AssStyleDef>) {
    let mut name: Option<&str> = None;
    let mut font_size: i32 = 38;
    let mut primary_color_rgb: u32 = WHITE_RGB;
    let mut alignment: u8 = 2;

    for (idx, field) in rest.split(',').enumerate() {
        let val = field.trim();
        if idx == fmt.name_col {
            name = Some(val);
        } else if idx == fmt.fontsize_col {
            if let Some((fs, _)) = parse_i32_prefix(val)
                && fs > 0
            {
                font_size = fs;
            }
        } else if idx == fmt.primary_color_col {
            if let Some(rgb) = parse_ass_bgr_color(val) {
                primary_color_rgb = rgb;
            }
        } else if fmt.alignment_col == Some(idx)
            && let Some((a, _)) = parse_i32_prefix(val)
            && (1..=9).contains(&a)
        {
            alignment = a as u8;
        }
    }

    if let Some(style_name) = name
        && !style_name.is_empty()
    {
        styles.insert(
            style_name.to_string(),
            AssStyleDef {
                font_size,
                primary_color_rgb,
                alignment,
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_event_line(
    rest: &str,
    is_comment: bool,
    ended_with_newline: bool,
    fmt: &EventFormat,
    styles: &FxHashMap<String, AssStyleDef>,
    play_res_x: f64,
    play_res_y: f64,
    shift_ms: i64,
    config: &Config,
    strict: bool,
    skipped: &mut usize,
    truncated: &mut bool,
    pool: &mut Pool,
) -> Result<()> {
    let mut start_str: Option<&str> = None;
    let mut end_str: Option<&str> = None;
    let mut style_str: Option<&str> = None;
    let mut text_str: Option<&str> = None;
    let mut cols_seen = 0usize;

    for (idx, field) in rest.splitn(fmt.num_cols, ',').enumerate() {
        cols_seen = idx + 1;
        if idx == fmt.start_col {
            start_str = Some(field.trim());
        } else if idx == fmt.end_col {
            end_str = Some(field.trim());
        } else if idx == fmt.style_col {
            style_str = Some(field.trim());
        }
        if idx == fmt.text_col {
            text_str = Some(field);
        }
    }

    if cols_seen < fmt.num_cols {
        if strict {
            return Err(Error::Parse {
                format: InputFormat::Ass,
                detail: format!(
                    "ASS event line has {cols_seen} columns, expected {}",
                    fmt.num_cols
                ),
            });
        }
        if ended_with_newline {
            *skipped += 1;
        } else {
            *truncated = true;
        }
        return Ok(());
    }

    let style_name = style_str.unwrap_or("");
    if should_skip_style(style_name) {
        return Ok(());
    }

    let raw_text_field = text_str.unwrap_or("");
    let trimmed_text = raw_text_field.trim_start();
    if trimmed_text.is_empty() || (is_comment && trimmed_text.starts_with(';')) {
        return Ok(());
    }

    let (Some(start_ms), Some(end_ms)) = (
        start_str.and_then(parse_ass_time_ms),
        end_str.and_then(parse_ass_time_ms),
    ) else {
        if strict {
            return Err(Error::Parse {
                format: InputFormat::Ass,
                detail: "invalid ASS Start/End timestamp".to_string(),
            });
        }
        if ended_with_newline {
            *skipped += 1;
        } else {
            *truncated = true;
        }
        return Ok(());
    };

    let (tags, plain_escaped) = split_overrides_and_text(raw_text_field);
    if tags.is_drawing {
        return Ok(());
    }

    let decoded_text = unescape_ass_text(&plain_escaped);
    if decoded_text.is_empty() || (is_comment && decoded_text.trim_start().starts_with(';')) {
        return Ok(());
    }

    let default_fs = i32::try_from(config.typography.font_size).unwrap_or(38);
    let style_def = styles.get(style_name).copied().unwrap_or(AssStyleDef {
        font_size: if style_name.eq_ignore_ascii_case("SP") {
            BASELINE_FONT_SIZE
        } else {
            default_fs
        },
        primary_color_rgb: WHITE_RGB,
        alignment: 8,
    });

    let mode = classify_ass_mode(
        style_name,
        style_def.alignment,
        &tags,
        play_res_x,
        play_res_y,
    );
    let is_special = matches!(mode, ClassifiedMode::Special);

    let fontsize = match tags.font_size {
        Some(parsed_fs) => {
            let fs = parsed_fs.round() as i32;
            if is_special {
                fs.max(1)
            } else {
                (fs - style_def.font_size + BASELINE_FONT_SIZE).max(1)
            }
        }
        None => BASELINE_FONT_SIZE,
    };
    let color = tags.color_rgb.unwrap_or(style_def.primary_color_rgb);
    let exist_ms = (end_ms - start_ms).max(0);
    let time_ms = start_ms.saturating_add(shift_ms).clamp(0, MAX_ASS_MS);
    let blocked = if is_comment {
        BlockReasons::PRE_BLOCKED
    } else {
        BlockReasons::empty()
    };

    let payload = match mode {
        ClassifiedMode::Normal(normal) => RecordPayload::Normal(normal),
        ClassifiedMode::Special => {
            let (start_x, start_y, end_x, end_y, move_ms, pause_ms) = match tags.motion {
                Some(ParsedMotion::Pos { x, y }) => {
                    let nx = x / play_res_x;
                    let ny = y / play_res_y;
                    (nx, ny, nx, ny, 0, 0)
                }
                Some(ParsedMotion::Move {
                    x1,
                    y1,
                    x2,
                    y2,
                    t1_ms,
                    t2_ms,
                }) => {
                    let (p_ms, m_ms) = match (t1_ms, t2_ms) {
                        (Some(t1), Some(t2)) => (t1.max(0), (t2 - t1).max(0)),
                        _ => (0, exist_ms),
                    };
                    (
                        x1 / play_res_x,
                        y1 / play_res_y,
                        x2 / play_res_x,
                        y2 / play_res_y,
                        m_ms,
                        p_ms,
                    )
                }
                None => (0.0, 0.0, 0.0, 0.0, 0, 0),
            };

            let font_span = match tags.font_name.as_deref() {
                Some(fn_name) if !fn_name.is_empty() => pool.arena.intern(fn_name)?,
                _ => TextSpan::EMPTY,
            };

            RecordPayload::Special(Box::new(SpecialRecord {
                params: SpecialParams {
                    exist_ms,
                    move_ms,
                    pause_ms,
                    start_x,
                    start_y,
                    end_x,
                    end_y,
                    fade_start: tags.fade_start,
                    fade_end: tags.fade_end,
                    fr_y: tags.fr_y,
                    fr_z: tags.fr_z,
                },
                font_name: font_span,
            }))
        }
    };

    let text_span = pool.arena.intern(&decoded_text)?;

    pool.push_record(DanmakuRecord {
        time_ms,
        seq: 0,
        fontsize,
        color,
        blocked,
        has_user: false,
        user_uid: None,
        user_id_raw: TextSpan::EMPTY,
        user_name: TextSpan::EMPTY,
        text: text_span,
        payload,
    })
}

#[inline]
fn should_skip_style(style: &str) -> bool {
    starts_with_ignore_ascii_case(style, "MSG")
        || starts_with_ignore_ascii_case(style, "danmakuFactory_stat")
        || starts_with_ignore_ascii_case(style, "danmakuFactory_ext_sub")
}

#[derive(Debug, Clone, Copy)]
enum ParsedMotion {
    Pos {
        x: f64,
        y: f64,
    },
    Move {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        t1_ms: Option<i64>,
        t2_ms: Option<i64>,
    },
}

#[derive(Debug, Default)]
struct ParsedOverrides {
    motion: Option<ParsedMotion>,
    font_size: Option<f64>,
    font_name: Option<String>,
    color_rgb: Option<u32>,
    fr_y: i32,
    fr_z: i32,
    fade_start: u8,
    fade_end: u8,
    has_fade: bool,
    is_drawing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClassifiedMode {
    Normal(NormalMode),
    Special,
}

fn classify_ass_mode(
    style: &str,
    alignment: u8,
    tags: &ParsedOverrides,
    play_res_x: f64,
    play_res_y: f64,
) -> ClassifiedMode {
    if style.eq_ignore_ascii_case("R2L") {
        return ClassifiedMode::Normal(NormalMode::R2L);
    }
    if style.eq_ignore_ascii_case("L2R") {
        return ClassifiedMode::Normal(NormalMode::L2R);
    }
    if style.eq_ignore_ascii_case("TOP") {
        return ClassifiedMode::Normal(NormalMode::Top);
    }
    if style.eq_ignore_ascii_case("BTM") || style.eq_ignore_ascii_case("BOTTOM") {
        return ClassifiedMode::Normal(NormalMode::Bottom);
    }
    if style.eq_ignore_ascii_case("SP") {
        return ClassifiedMode::Special;
    }

    // Third-party ASS coordinate heuristic (matching DanmakuFactory §1.4).
    let has_special_fx = tags.fr_y != 0 || tags.fr_z != 0 || tags.has_fade;
    match tags.motion {
        Some(ParsedMotion::Move {
            x1,
            y1,
            x2,
            y2,
            t1_ms,
            t2_ms,
        }) => {
            let timed = t1_ms.unwrap_or(0) != 0 || t2_ms.unwrap_or(0) != 0;
            if !has_special_fx && !timed && (y1 - y2).abs() < 1.0 {
                if x1 > x2 {
                    ClassifiedMode::Normal(NormalMode::R2L)
                } else if x1 < x2 {
                    ClassifiedMode::Normal(NormalMode::L2R)
                } else {
                    ClassifiedMode::Special
                }
            } else {
                ClassifiedMode::Special
            }
        }
        Some(ParsedMotion::Pos { x, y }) => {
            if has_special_fx {
                ClassifiedMode::Special
            } else if (x - play_res_x * 0.5).abs() <= play_res_x * 0.05 {
                if y <= play_res_y * 0.5 {
                    ClassifiedMode::Normal(NormalMode::Top)
                } else {
                    ClassifiedMode::Normal(NormalMode::Bottom)
                }
            } else {
                ClassifiedMode::Special
            }
        }
        None => {
            if matches!(alignment, 1..=3) {
                ClassifiedMode::Normal(NormalMode::Bottom)
            } else {
                ClassifiedMode::Normal(NormalMode::Top)
            }
        }
    }
}

fn split_overrides_and_text(raw: &str) -> (ParsedOverrides, String) {
    let mut tags = ParsedOverrides::default();
    let mut plain = String::with_capacity(raw.len());
    let mut drawing_level = 0i32;
    let bytes = raw.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        // Preserve escaped `\{` and `\}` outside override blocks (when not in `\p` drawing mode).
        if bytes[i] == b'\\' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'{' | b'}') {
            if drawing_level <= 0 {
                plain.push('\\');
                plain.push(bytes[i + 1] as char);
            }
            i += 2;
            continue;
        }
        if bytes[i] == b'{' {
            if let Some(rel_end) = memchr::memchr(b'}', &bytes[i + 1..]) {
                let block = &raw[i + 1..i + 1 + rel_end];
                parse_override_block(block, &mut tags, &mut drawing_level);
                i += rel_end + 2;
                continue;
            }
            // Unclosed `{`: treat rest as override tags and stop.
            parse_override_block(&raw[i + 1..], &mut tags, &mut drawing_level);
            break;
        }
        let Some(ch) = raw[i..].chars().next() else {
            break;
        };
        if drawing_level <= 0 {
            plain.push(ch);
        }
        i += ch.len_utf8();
    }

    (tags, plain)
}

fn parse_override_block(block: &str, tags: &mut ParsedOverrides, drawing_level: &mut i32) {
    for raw_tag in block.split('\\') {
        let tag = raw_tag.trim();
        if tag.is_empty() {
            continue;
        }

        if let Some(args) = strip_tag_parens(tag, "move") {
            let nums = parse_paren_f64s(args);
            if nums.len() >= 4 && tags.motion.is_none() {
                let (t1_ms, t2_ms) = if nums.len() >= 6 {
                    (Some(nums[4].round() as i64), Some(nums[5].round() as i64))
                } else {
                    (None, None)
                };
                tags.motion = Some(ParsedMotion::Move {
                    x1: nums[0],
                    y1: nums[1],
                    x2: nums[2],
                    y2: nums[3],
                    t1_ms,
                    t2_ms,
                });
            }
        } else if let Some(args) = strip_tag_parens(tag, "pos") {
            let nums = parse_paren_f64s(args);
            if nums.len() >= 2 && tags.motion.is_none() {
                tags.motion = Some(ParsedMotion::Pos {
                    x: nums[0],
                    y: nums[1],
                });
            }
        } else if let Some(args) = strip_tag_parens(tag, "fade") {
            let nums = parse_paren_f64s(args);
            if nums.len() >= 3 {
                tags.fade_start = nums[0].clamp(0.0, 255.0).round() as u8;
                tags.fade_end = nums[2].clamp(0.0, 255.0).round() as u8;
                tags.has_fade = true;
            }
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(tag, "1c")
            .or_else(|| strip_prefix_ignore_ascii_case(tag, "c"))
        {
            if let Some(rgb) = parse_ass_bgr_color(rest) {
                tags.color_rgb = Some(rgb);
            }
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(tag, "alpha")
            .or_else(|| strip_prefix_ignore_ascii_case(tag, "1a"))
        {
            if let Some(alpha) = parse_ass_hex_byte(rest) {
                tags.fade_start = alpha;
                tags.fade_end = alpha;
            }
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(tag, "fry") {
            if let Some((v, _)) = parse_f64_prefix(rest) {
                tags.fr_y = v.round() as i32;
            }
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(tag, "frz") {
            if let Some((v, _)) = parse_f64_prefix(rest) {
                tags.fr_z = v.round() as i32;
            }
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(tag, "fr")
            && starts_with_number(rest)
        {
            if let Some((v, _)) = parse_f64_prefix(rest) {
                tags.fr_z = v.round() as i32;
            }
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(tag, "fs")
            && starts_with_number(rest)
        {
            if let Some((v, _)) = parse_f64_prefix(rest)
                && v > 0.0
            {
                tags.font_size = Some(v);
            }
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(tag, "fn") {
            let name = rest.trim();
            if !name.is_empty() {
                tags.font_name = Some(name.to_string());
            }
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(tag, "p")
            && starts_with_number(rest)
            && let Some((level, _)) = parse_i32_prefix(rest)
        {
            *drawing_level = level.max(0);
            if level > 0 {
                tags.is_drawing = true;
            }
        }
    }
}

fn strip_tag_parens<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let rest = strip_prefix_ignore_ascii_case(tag, name)?.trim_start();
    let inner = rest.strip_prefix('(')?;
    let end = inner.find(')').unwrap_or(inner.len());
    Some(&inner[..end])
}

fn parse_paren_f64s(args: &str) -> smallvec::SmallVec<[f64; 8]> {
    let mut out = smallvec::SmallVec::new();
    for part in args.split(',') {
        if let Some((v, _)) = parse_f64_prefix(part) {
            out.push(v);
        }
    }
    out
}

/// Parse an ASS color literal (`&HBBGGRR&`, `&HAABBGGRR&`, or `&HBBGGRR`) into `0x00RRGGBB`.
fn parse_ass_bgr_color(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let hex_start = strip_prefix_ignore_ascii_case(trimmed, "&H")
        .or_else(|| strip_prefix_ignore_ascii_case(trimmed, "H"))?;
    let hex_len = hex_start
        .bytes()
        .take_while(|b| b.is_ascii_hexdigit())
        .count();
    if hex_len == 0 {
        return None;
    }
    let hex = &hex_start[..hex_len.min(8)];
    let bgr = u32::from_str_radix(hex, 16).ok()?;
    let b = (bgr >> 16) & 0xFF;
    let g = (bgr >> 8) & 0xFF;
    let r = bgr & 0xFF;
    Some((r << 16) | (g << 8) | b)
}

fn parse_ass_hex_byte(raw: &str) -> Option<u8> {
    let trimmed = raw.trim();
    let hex_start = strip_prefix_ignore_ascii_case(trimmed, "&H")
        .or_else(|| strip_prefix_ignore_ascii_case(trimmed, "H"))?;
    let hex_len = hex_start
        .bytes()
        .take_while(|b| b.is_ascii_hexdigit())
        .count();
    if hex_len == 0 {
        return None;
    }
    let hex = &hex_start[..hex_len.min(2)];
    u8::from_str_radix(hex, 16).ok()
}

#[inline]
fn starts_with_number(s: &str) -> bool {
    let trimmed = s.trim_start();
    matches!(
        trimmed.as_bytes().first(),
        Some(b'0'..=b'9' | b'+' | b'-' | b'.')
    )
}

#[inline]
fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

#[inline]
fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    strip_prefix_ignore_ascii_case(s, prefix).is_some()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn parse_str(ass: &str) -> Pool {
        let mut pool = Pool::default();
        let mut cursor = Cursor::new(ass.as_bytes());
        parse_ass(&mut cursor, TimeOffset::ZERO, &Config::default(), &mut pool).unwrap();
        pool
    }

    #[test]
    fn parses_bom_styles_dialogue_comment_and_special_danmaku() {
        let ass = "\u{FEFF}[Script Info]
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: R2L,Microsoft YaHei,38,&H4BFFFFFF,&H00FFFFFF,&H4B000000,&H1E6A5149,0,0,0,0,100,100,0,0,1,0,1,8,0,0,0,1
Style: TOP,Microsoft YaHei,38,&H4BFFFFFF,&H00FFFFFF,&H4B000000,&H1E6A5149,0,0,0,0,100,100,0,0,1,0,1,8,0,0,0,1
Style: SP,Microsoft YaHei,38,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,1,7,0,0,0,1
Style: MSG,Microsoft YaHei,38,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,1,7,0,0,0,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.50,0:00:13.50,R2L,,0,0,0,,{\\move(1920,40,-100,40)\\fs48\\c&H0000FF}Hello\\h\\{World\\}
Comment: 0,0:00:02.00,0:00:07.00,TOP,,0,0,0,,{\\pos(960,50)}Blocked\\hTop
Dialogue: 0,0:00:03.00,0:00:07.50,SP,,0,0,0,,{\\move(192,216,1536,216,100,600)\\fs36\\fnSimHei\\fry-15\\frz30\\fade(0,0,127,0,0,100,4500)}Special\\NLine2
Dialogue: 0,0:00:04.00,0:00:09.00,MSG,,0,0,0,,{\\pos(20,900)}SkipMsgBox
Dialogue: 0,0:00:04.00,0:00:09.00,danmakuFactory_stat,,0,0,0,,{\\p1}m 0 0 l 10 10
Dialogue: 0,0:00:04.50,0:00:09.50,R2L,,0,0,0,,{\\p1}m 0 0 l 10 10{\\p0}
Comment: 0,0:00:05.00,0:00:05.00,R2L,,0,0,0,,; diagnostic comment
Dialogue: 0,0:00:06.00,0:00:11.00,TOP,,0,0,0,,;) 
";
        let pool = parse_str(ass);
        assert_eq!(pool.len(), 4);
        assert_eq!(pool.arena.get(pool.items[3].text), ";) ");

        let d0 = &pool.items[0];
        assert_eq!(d0.time_ms, 1500);
        assert_eq!(d0.payload, RecordPayload::Normal(NormalMode::R2L));
        assert_eq!(d0.fontsize, 35); // 48 - 38 + 25
        assert_eq!(d0.color, 0x00FF_0000); // &H0000FF BGR -> red RGB
        assert!(!d0.is_blocked());
        assert_eq!(pool.arena.get(d0.text), "Hello {World}");

        let d1 = &pool.items[1];
        assert_eq!(d1.time_ms, 2000);
        assert_eq!(d1.payload, RecordPayload::Normal(NormalMode::Top));
        assert!(d1.blocked.contains(BlockReasons::PRE_BLOCKED));
        assert_eq!(pool.arena.get(d1.text), "Blocked Top");

        let d2 = &pool.items[2];
        assert_eq!(d2.time_ms, 3000);
        assert_eq!(d2.fontsize, 36); // explicit \fs36 preserved directly even when Style: SP has Fontsize 38
        assert_eq!(pool.arena.get(d2.text), "Special\nLine2");
        let RecordPayload::Special(sp) = &d2.payload else {
            panic!("expected Special payload");
        };
        assert_eq!(sp.params.exist_ms, 4500);
        assert_eq!(sp.params.pause_ms, 100);
        assert_eq!(sp.params.move_ms, 500);
        assert!((sp.params.start_x - 0.1).abs() < 1e-6);
        assert!((sp.params.start_y - 0.2).abs() < 1e-6);
        assert!((sp.params.end_x - 0.8).abs() < 1e-6);
        assert!((sp.params.end_y - 0.2).abs() < 1e-6);
        assert_eq!(sp.params.fade_start, 0);
        assert_eq!(sp.params.fade_end, 127);
        assert_eq!(sp.params.fr_y, -15);
        assert_eq!(sp.params.fr_z, 30);
        assert_eq!(pool.arena.get(sp.font_name), "SimHei");
    }

    #[test]
    fn classifies_third_party_ass_by_coordinates() {
        let ass = "[Script Info]
PlayResX: 1280
PlayResY: 720

[V4+ Styles]
Format: Name, Fontsize, PrimaryColour
Style: Custom,30,&H0000FF00

[Events]
Format: Start, End, Style, Text
Dialogue: 0:00:01.00,0:00:09.00,Custom,{\\move(1280,50,-50,50)}RightToLeft
Dialogue: 0:00:02.00,0:00:10.00,Custom,{\\move(-50,50,1280,50)}LeftToRight
Dialogue: 0:00:03.00,0:00:08.00,Custom,{\\pos(640,60)}TopCenter
Dialogue: 0:00:04.00,0:00:09.00,Custom,{\\pos(640,650)}BottomCenter
Dialogue: 0:00:05.00,0:00:08.00,Custom,{\\pos(200,300)}OffCenterSpecial
";
        let pool = parse_str(ass);
        assert_eq!(pool.len(), 5);
        assert_eq!(
            pool.items[0].payload,
            RecordPayload::Normal(NormalMode::R2L)
        );
        assert_eq!(pool.items[0].color, 0x0000_FF00);
        assert_eq!(
            pool.items[1].payload,
            RecordPayload::Normal(NormalMode::L2R)
        );
        assert_eq!(
            pool.items[2].payload,
            RecordPayload::Normal(NormalMode::Top)
        );
        assert_eq!(
            pool.items[3].payload,
            RecordPayload::Normal(NormalMode::Bottom)
        );
        assert!(matches!(pool.items[4].payload, RecordPayload::Special(_)));
    }
}
