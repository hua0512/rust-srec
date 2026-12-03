//! DanmakuFactory JSON configuration file loader and serializer (`DanmakuFactoryConfig.json`).

use std::borrow::Cow;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::Serialize;
use serde_json::Value;
use tempfile::NamedTempFile;

use crate::config::{
    BlockRules, Config, DensityMode, ParseMode, Point, Resolution, ScPriceUnit, ScrollSpeedMode,
    StatFlags, WidthMode, optional_duration_from_secs, parse_i32_pair_str, parse_u32_pair_str,
    positive_duration_from_secs,
};
use crate::error::{Error, Result};

/// Merge settings from a DanmakuFactory JSON configuration file into `config` and `blacklist_path`.
///
/// Accepts both standard JSON and legacy C `DanmakuFactoryConfig.json` files that
/// contain unquoted ASCII identifiers inside array literals (such as
/// `"blockmode": [L2R, top]` or `"statmode": [TABLE, HISTOGRAM]`).
pub fn merge_config_file(
    path: &Path,
    config: &mut Config,
    blacklist_path: &mut Option<PathBuf>,
) -> Result<()> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| Error::io_path("reading config file", path, e))?;
    merge_config_json_str(&raw, config, blacklist_path, Some(path))
}

/// Parse and merge a DanmakuFactory JSON configuration string into `config` and `blacklist_path`.
pub(crate) fn merge_config_json_str(
    raw: &str,
    config: &mut Config,
    blacklist_path: &mut Option<PathBuf>,
    source_path: Option<&Path>,
) -> Result<()> {
    let cleaned = preprocess_legacy_json(raw);
    let value: Value = serde_json::from_str(&cleaned).map_err(|err| {
        let label = source_path.map_or_else(
            || "config JSON".to_string(),
            |p| format!("config file '{}'", p.display()),
        );
        Error::InvalidConfig(format!("failed to parse {label}: {err}"))
    })?;

    let Some(map) = value.as_object() else {
        return Err(Error::InvalidConfig(
            "config JSON root must be an object".to_string(),
        ));
    };

    // Apply `resolution` before `resx`/`resy` so explicit axis overrides win
    // regardless of JSON map key ordering.
    for (key, val) in map {
        if normalize_key(key) == "resolution" {
            config.canvas.resolution = parse_u32_pair(key, val)?;
        }
    }

    for (key, val) in map {
        match normalize_key(key).as_str() {
            "resolution" => {}
            "resx" => config.canvas.resolution.width = parse_u32(key, val)?,
            "resy" => config.canvas.resolution.height = parse_u32(key, val)?,
            "displayarea" => config.canvas.display_area = parse_f64(key, val)?,
            "scrollarea" => config.canvas.scroll_area = parse_f64(key, val)?,
            "scrolltime" => {
                let secs = parse_f64(key, val)?;
                config.scroll.scroll_time = positive_duration_from_secs(key, secs)?;
            }
            "fixtime" => {
                let secs = parse_f64(key, val)?;
                config.scroll.fix_time = positive_duration_from_secs(key, secs)?;
            }
            "scrollspeed" => {
                let s = parse_string(key, val)?;
                config.scroll.speed_mode = ScrollSpeedMode::from_str(&s)?;
            }
            "density" => {
                let raw_density = parse_i32(key, val)?;
                config.scroll.density = DensityMode::from_legacy_int(raw_density)?;
            }
            "linespacing" => config.scroll.line_spacing = parse_i32(key, val)?,
            "topmargin" => config.canvas.top_margin = parse_i32(key, val)?,
            "bottommargin" => config.canvas.bottom_margin = parse_i32(key, val)?,
            "fontsize" => config.typography.font_size = parse_u32(key, val)?,
            "fontsizestrict" => config.typography.font_size_strict = parse_bool(key, val)?,
            "fontsizenorm" => config.typography.font_size_norm = parse_bool(key, val)?,
            "fontname" => config.typography.font_name = parse_string(key, val)?,
            "opacity" => config.typography.opacity = parse_u8(key, val)?,
            "outline" => config.typography.outline = parse_f64(key, val)?,
            "outlineblur" => config.typography.outline_blur = parse_f64(key, val)?,
            "outlineopacity" => config.typography.outline_opacity = parse_u8(key, val)?,
            "shadow" => config.typography.shadow = parse_f64(key, val)?,
            "bold" => config.typography.bold = parse_bool(key, val)?,
            "saveblocked" => config.output.save_blocked = parse_bool(key, val)?,
            "showusernames" => config.scroll.show_usernames = parse_bool(key, val)?,
            "showmsgbox" => config.msgbox.enabled = parse_bool(key, val)?,
            "msgboxsize" => config.msgbox.size = parse_u32_pair(key, val)?,
            "msgboxpos" => config.msgbox.pos = parse_i32_pair(key, val)?,
            "msgboxfontsize" => config.msgbox.font_size = parse_u32(key, val)?,
            "msgboxduration" => match val {
                Value::Null => config.msgbox.duration_override = None,
                _ => {
                    let secs = parse_f64(key, val)?;
                    config.msgbox.duration_override = optional_duration_from_secs(key, secs)?;
                }
            },
            "giftminprice" => config.msgbox.gift_min_price = parse_f64(key, val)?,
            "blockmode" => config.filter.block_rules = parse_block_mode_value(val)?,
            "statmode" => config.output.stat_mode = parse_stat_mode_value(val)?,
            "widthmode" => {
                let s = parse_string(key, val)?;
                config.scroll.width_mode = WidthMode::from_str(&s)?;
            }
            "blacklist" => match val {
                Value::Null => *blacklist_path = None,
                Value::String(s) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty()
                        || trimmed.eq_ignore_ascii_case("null")
                        || trimmed.eq_ignore_ascii_case("none")
                    {
                        *blacklist_path = None;
                    } else {
                        *blacklist_path = Some(PathBuf::from(trimmed));
                    }
                }
                _ => {
                    return Err(Error::InvalidConfig(format!(
                        "'{key}' must be a string path or null"
                    )));
                }
            },
            "blacklistregex" => config.filter.blacklist_regex = parse_bool(key, val)?,
            "scpriceunit" => {
                let s = parse_string(key, val)?;
                config.parse.sc_price_unit = ScPriceUnit::from_str(&s)?;
            }
            "strict" => {
                config.parse.mode = if parse_bool(key, val)? {
                    ParseMode::Strict
                } else {
                    ParseMode::Lenient
                };
            }
            _ => {
                // Ignore unknown or deprecated keys (such as legacy `giftmergetolerance`)
                // so older and newer DanmakuFactory config files load cleanly.
            }
        }
    }

    Ok(())
}

/// Save `config` (and optional `blacklist_path`) in clean, DanmakuFactory-compatible valid JSON format to `path`.
///
/// Writes atomically through a temporary file in the target's parent directory.
pub fn save_config_file(path: &Path, config: &Config, blacklist_path: Option<&Path>) -> Result<()> {
    let serialized = SerializedConfigFile::from_config(config, blacklist_path);
    let mut json = serde_json::to_string_pretty(&serialized)
        .map_err(|err| Error::InvalidConfig(format!("failed to serialize config: {err}")))?;
    json.push('\n');

    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    if !parent.exists() {
        std::fs::create_dir_all(parent)
            .map_err(|e| Error::io_path("creating config directory", parent, e))?;
    }

    let mut temp = NamedTempFile::new_in(parent)
        .map_err(|e| Error::io_path("creating temporary config file", parent, e))?;
    temp.as_file_mut()
        .write_all(json.as_bytes())
        .map_err(|e| Error::io_path("writing temporary config file", path, e))?;
    temp.as_file_mut()
        .flush()
        .map_err(|e| Error::io_path("flushing temporary config file", path, e))?;
    temp.as_file()
        .sync_all()
        .map_err(|e| Error::io_path("syncing temporary config file", path, e))?;
    temp.persist(path)
        .map_err(|e| Error::io_path("saving config file", path, e.error))?;

    Ok(())
}

/// Preprocess legacy C `DanmakuFactoryConfig.json` text by quoting bare ASCII
/// identifiers that appear inside JSON array literals (`[...]`), leaving
/// string literals, numbers, and JSON keywords (`true`, `false`, `null`) intact.
pub(crate) fn preprocess_legacy_json(raw: &str) -> String {
    let input = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut out = String::with_capacity(input.len() + 32);
    let mut chars = input.chars().peekable();
    let mut bracket_depth: usize = 0;

    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                out.push('"');
                let mut escaped = false;
                for c in chars.by_ref() {
                    out.push(c);
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        break;
                    }
                }
            }
            '[' => {
                bracket_depth += 1;
                out.push('[');
            }
            ']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                out.push(']');
            }
            c if c == '-' || c.is_ascii_digit() => {
                out.push(c);
                while let Some(&next) = chars.peek() {
                    if next.is_ascii_digit() || matches!(next, '.' | 'e' | 'E' | '+' | '-') {
                        out.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
            }
            c if bracket_depth > 0 && (c.is_ascii_alphabetic() || c == '_') => {
                let mut ident = String::new();
                ident.push(c);
                while let Some(&next) = chars.peek() {
                    if next.is_ascii_alphanumeric() || next == '_' || next == '-' {
                        ident.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if matches!(ident.as_str(), "true" | "false" | "null") {
                    out.push_str(&ident);
                } else {
                    out.push('"');
                    out.push_str(&ident);
                    out.push('"');
                }
            }
            other => out.push(other),
        }
    }

    out
}

fn normalize_key(key: &str) -> String {
    key.chars()
        .filter(|c| !matches!(c, '_' | '-'))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn parse_block_mode_value(val: &Value) -> Result<BlockRules> {
    match val {
        Value::Null => Ok(BlockRules::empty()),
        Value::String(s) => BlockRules::from_str(s),
        Value::Array(arr) => {
            let mut rules = BlockRules::empty();
            for item in arr {
                match item {
                    Value::Null => {}
                    Value::String(s) => rules |= BlockRules::from_str(s)?,
                    other => {
                        return Err(Error::InvalidConfig(format!(
                            "blockmode array elements must be strings or null, got {other}"
                        )));
                    }
                }
            }
            Ok(rules)
        }
        other => Err(Error::InvalidConfig(format!(
            "blockmode must be an array, string, or null, got {other}"
        ))),
    }
}

fn parse_stat_mode_value(val: &Value) -> Result<StatFlags> {
    match val {
        Value::Null => Ok(StatFlags::empty()),
        Value::String(s) => StatFlags::from_str(s),
        Value::Array(arr) => {
            let mut flags = StatFlags::empty();
            for item in arr {
                match item {
                    Value::Null => {}
                    Value::String(s) => flags |= StatFlags::from_str(s)?,
                    other => {
                        return Err(Error::InvalidConfig(format!(
                            "statmode array elements must be strings or null, got {other}"
                        )));
                    }
                }
            }
            Ok(flags)
        }
        other => Err(Error::InvalidConfig(format!(
            "statmode must be an array, string, or null, got {other}"
        ))),
    }
}

fn parse_u32_pair(key: &str, val: &Value) -> Result<Resolution> {
    match val {
        Value::Array(arr) if arr.len() == 2 => Ok(Resolution {
            width: parse_u32(key, &arr[0])?,
            height: parse_u32(key, &arr[1])?,
        }),
        Value::String(s) => parse_u32_pair_str(s).ok_or_else(|| {
            Error::InvalidConfig(format!("invalid '{key}' value '{s}' (expected [w, h])"))
        }),
        _ => Err(Error::InvalidConfig(format!(
            "'{key}' must be a 2-element integer array [w, h]"
        ))),
    }
}

fn parse_i32_pair(key: &str, val: &Value) -> Result<Point> {
    match val {
        Value::Array(arr) if arr.len() == 2 => Ok(Point {
            x: parse_i32(key, &arr[0])?,
            y: parse_i32(key, &arr[1])?,
        }),
        Value::String(s) => parse_i32_pair_str(s).ok_or_else(|| {
            Error::InvalidConfig(format!("invalid '{key}' value '{s}' (expected [x, y])"))
        }),
        _ => Err(Error::InvalidConfig(format!(
            "'{key}' must be a 2-element integer array [x, y]"
        ))),
    }
}

fn parse_u32(key: &str, val: &Value) -> Result<u32> {
    val.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| {
            Error::InvalidConfig(format!(
                "'{key}' must be a non-negative 32-bit integer, got {val}"
            ))
        })
}

fn parse_u8(key: &str, val: &Value) -> Result<u8> {
    val.as_u64()
        .and_then(|n| u8::try_from(n).ok())
        .ok_or_else(|| {
            Error::InvalidConfig(format!("'{key}' must be an integer in 0..=255, got {val}"))
        })
}

fn parse_i32(key: &str, val: &Value) -> Result<i32> {
    val.as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| Error::InvalidConfig(format!("'{key}' must be a 32-bit integer, got {val}")))
}

fn parse_f64(key: &str, val: &Value) -> Result<f64> {
    val.as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| Error::InvalidConfig(format!("'{key}' must be a finite number, got {val}")))
}

fn parse_bool(key: &str, val: &Value) -> Result<bool> {
    match val {
        Value::Bool(b) => Ok(*b),
        Value::Number(n) if n.as_i64() == Some(0) => Ok(false),
        Value::Number(n) if n.as_i64() == Some(1) => Ok(true),
        Value::String(s) if s.eq_ignore_ascii_case("true") => Ok(true),
        Value::String(s) if s.eq_ignore_ascii_case("false") => Ok(false),
        _ => Err(Error::InvalidConfig(format!(
            "'{key}' must be a boolean, got {val}"
        ))),
    }
}

fn parse_string(key: &str, val: &Value) -> Result<String> {
    val.as_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::InvalidConfig(format!("'{key}' must be a string, got {val}")))
}

fn block_rules_to_list(rules: BlockRules) -> Vec<&'static str> {
    let mut list = Vec::new();
    if rules.contains(BlockRules::R2L) {
        list.push("R2L");
    }
    if rules.contains(BlockRules::L2R) {
        list.push("L2R");
    }
    if rules.contains(BlockRules::TOP) {
        list.push("TOP");
    }
    if rules.contains(BlockRules::BOTTOM) {
        list.push("BOTTOM");
    }
    if rules.contains(BlockRules::SPECIAL) {
        list.push("SPECIAL");
    }
    if rules.contains(BlockRules::COLOR) {
        list.push("COLOR");
    }
    if rules.contains(BlockRules::REPEAT) {
        list.push("REPEAT");
    }
    list
}

fn stat_flags_to_list(flags: StatFlags) -> Vec<&'static str> {
    let mut list = Vec::new();
    if flags.contains(StatFlags::TABLE) {
        list.push("TABLE");
    }
    if flags.contains(StatFlags::HISTOGRAM) {
        list.push("HISTOGRAM");
    }
    list
}

#[derive(Serialize)]
struct SerializedConfigFile<'a> {
    resolution: [u32; 2],
    displayarea: f64,
    scrollarea: f64,
    scrolltime: f64,
    fixtime: f64,
    scrollspeed: &'static str,
    density: i32,
    linespacing: i32,
    topmargin: i32,
    bottommargin: i32,
    fontsize: u32,
    fontsizestrict: bool,
    fontsizenorm: bool,
    fontname: &'a str,
    opacity: u8,
    outline: f64,
    outlineblur: f64,
    outlineopacity: u8,
    shadow: f64,
    bold: bool,
    saveblocked: bool,
    showusernames: bool,
    showmsgbox: bool,
    msgboxsize: [u32; 2],
    msgboxpos: [i32; 2],
    msgboxfontsize: u32,
    msgboxduration: f64,
    giftminprice: f64,
    blockmode: Vec<&'static str>,
    statmode: Vec<&'static str>,
    widthmode: &'static str,
    blacklist: Option<Cow<'a, str>>,
    blacklistregex: bool,
    scpriceunit: &'static str,
    strict: bool,
}

impl<'a> SerializedConfigFile<'a> {
    fn from_config(config: &'a Config, blacklist_path: Option<&'a Path>) -> Self {
        Self {
            resolution: [
                config.canvas.resolution.width,
                config.canvas.resolution.height,
            ],
            displayarea: config.canvas.display_area,
            scrollarea: config.canvas.scroll_area,
            scrolltime: config.scroll.scroll_time.as_secs_f64(),
            fixtime: config.scroll.fix_time.as_secs_f64(),
            scrollspeed: config.scroll.speed_mode.as_str(),
            density: config.scroll.density.to_legacy_int(),
            linespacing: config.scroll.line_spacing,
            topmargin: config.canvas.top_margin,
            bottommargin: config.canvas.bottom_margin,
            fontsize: config.typography.font_size,
            fontsizestrict: config.typography.font_size_strict,
            fontsizenorm: config.typography.font_size_norm,
            fontname: &config.typography.font_name,
            opacity: config.typography.opacity,
            outline: config.typography.outline,
            outlineblur: config.typography.outline_blur,
            outlineopacity: config.typography.outline_opacity,
            shadow: config.typography.shadow,
            bold: config.typography.bold,
            saveblocked: config.output.save_blocked,
            showusernames: config.scroll.show_usernames,
            showmsgbox: config.msgbox.enabled,
            msgboxsize: [config.msgbox.size.width, config.msgbox.size.height],
            msgboxpos: [config.msgbox.pos.x, config.msgbox.pos.y],
            msgboxfontsize: config.msgbox.font_size,
            msgboxduration: config
                .msgbox
                .duration_override
                .map_or(0.0, |d| d.as_secs_f64()),
            giftminprice: config.msgbox.gift_min_price,
            blockmode: block_rules_to_list(config.filter.block_rules),
            statmode: stat_flags_to_list(config.output.stat_mode),
            widthmode: match config.scroll.width_mode {
                WidthMode::Proportional => "proportional",
                WidthMode::LegacyCompat => "legacy",
            },
            blacklist: blacklist_path.map(Path::to_string_lossy),
            blacklistregex: config.filter.blacklist_regex,
            scpriceunit: match config.parse.sc_price_unit {
                ScPriceUnit::Auto => "auto",
                ScPriceUnit::Yuan => "yuan",
                ScPriceUnit::MilliYuan => "milliyuan",
            },
            strict: matches!(config.parse.mode, ParseMode::Strict),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use tempfile::TempDir;

    #[test]
    fn loads_legacy_c_json_with_unquoted_array_identifiers_and_deduplicates_flags() {
        let dir = TempDir::new().unwrap();
        let cfg_path = dir.path().join("DanmakuFactoryConfig.json");
        let legacy_json = r#"{
            "Resolution": [1280, 720],
            "displayarea": 0.75,
            "scrollarea": 0.5,
            "scrolltime": 1.0e1,
            "fixtime": 4.5,
            "scrollspeed": "constant",
            "density": -1,
            "linespacing": -4,
            "topmargin": 12,
            "bottommargin": 16,
            "fontsize": 42,
            "fontsizestrict": true,
            "fontsizenorm": true,
            "fontname": "Noto Sans [CJK]",
            "opacity": 200,
            "outline": 1.5,
            "outlineblur": 0.5,
            "outlineopacity": 240,
            "shadow": 2.0,
            "bold": true,
            "saveblocked": false,
            "showusernames": true,
            "showmsgbox": false,
            "msgboxsize": [420, 900],
            "msgboxpos": [-15, 30],
            "msgboxfontsize": 30,
            "msgboxduration": 7.5,
            "giftminprice": 9.9,
            "giftmergetolerance": 5.0,
            "blockmode": [L2R, top, L2R, color],
            "statmode": [TABLE, HISTOGRAM, TABLE],
            "widthmode": "legacy"
        }"#;
        std::fs::write(&cfg_path, legacy_json).unwrap();

        let mut cfg = Config::default();
        let mut bl = None;
        merge_config_file(&cfg_path, &mut cfg, &mut bl).unwrap();

        assert_eq!(cfg.canvas.resolution, Resolution::new(1280, 720));
        assert_eq!(cfg.canvas.display_area, 0.75);
        assert_eq!(cfg.canvas.scroll_area, 0.5);
        assert_eq!(cfg.scroll.scroll_time, Duration::from_secs(10));
        assert_eq!(cfg.scroll.fix_time, Duration::from_millis(4_500));
        assert_eq!(cfg.scroll.speed_mode, ScrollSpeedMode::ConstantDuration);
        assert_eq!(cfg.scroll.density, DensityMode::NoOverlap);
        assert_eq!(cfg.scroll.line_spacing, -4);
        assert_eq!(cfg.canvas.top_margin, 12);
        assert_eq!(cfg.canvas.bottom_margin, 16);
        assert_eq!(cfg.typography.font_size, 42);
        assert!(cfg.typography.font_size_strict);
        assert!(cfg.typography.font_size_norm);
        assert_eq!(cfg.typography.font_name, "Noto Sans [CJK]");
        assert_eq!(cfg.typography.opacity, 200);
        assert_eq!(cfg.typography.outline, 1.5);
        assert_eq!(cfg.typography.outline_blur, 0.5);
        assert_eq!(cfg.typography.outline_opacity, 240);
        assert_eq!(cfg.typography.shadow, 2.0);
        assert!(cfg.typography.bold);
        assert!(!cfg.output.save_blocked);
        assert!(cfg.scroll.show_usernames);
        assert!(!cfg.msgbox.enabled);
        assert_eq!(cfg.msgbox.size, Resolution::new(420, 900));
        assert_eq!(cfg.msgbox.pos, Point::new(-15, 30));
        assert_eq!(cfg.msgbox.font_size, 30);
        assert_eq!(
            cfg.msgbox.duration_override,
            Some(Duration::from_millis(7_500))
        );
        assert_eq!(cfg.msgbox.gift_min_price, 9.9);
        assert_eq!(
            cfg.filter.block_rules,
            BlockRules::L2R | BlockRules::TOP | BlockRules::COLOR
        );
        assert_eq!(
            cfg.output.stat_mode,
            StatFlags::TABLE | StatFlags::HISTOGRAM
        );
        assert_eq!(cfg.scroll.width_mode, WidthMode::LegacyCompat);
    }

    #[test]
    fn loads_string_and_null_flag_forms_and_resx_resy_overrides() {
        let mut cfg = Config::default();
        let mut bl = None;
        let json = r#"{
            "resolution": [1920, 1080],
            "resx": 2560,
            "resy": 1440,
            "blockmode": "R2L-COLOUR-repeat",
            "statmode": "TABLE-HISTOGRAM"
        }"#;
        merge_config_json_str(json, &mut cfg, &mut bl, None).unwrap();
        assert_eq!(cfg.canvas.resolution, Resolution::new(2560, 1440));
        assert_eq!(
            cfg.filter.block_rules,
            BlockRules::R2L | BlockRules::COLOR | BlockRules::REPEAT
        );
        assert_eq!(
            cfg.output.stat_mode,
            StatFlags::TABLE | StatFlags::HISTOGRAM
        );

        merge_config_json_str(
            r#"{"blockmode": null, "statmode": [null], "msgboxduration": 0.0}"#,
            &mut cfg,
            &mut bl,
            None,
        )
        .unwrap();
        assert_eq!(cfg.filter.block_rules, BlockRules::empty());
        assert_eq!(cfg.output.stat_mode, StatFlags::empty());
        assert_eq!(cfg.msgbox.duration_override, None);
    }

    #[test]
    fn save_and_reload_round_trips_valid_json() {
        let dir = TempDir::new().unwrap();
        let cfg_path = dir.path().join("saved.json");

        let mut original = Config::default();
        original.canvas.resolution = Resolution::new(1600, 900);
        original.canvas.display_area = 0.8;
        original.canvas.scroll_area = 0.6;
        original.canvas.top_margin = 10;
        original.canvas.bottom_margin = 20;
        original.typography.font_name = "PingFang SC".to_string();
        original.typography.font_size = 44;
        original.typography.font_size_strict = true;
        original.typography.opacity = 210;
        original.typography.outline = 1.25;
        original.typography.outline_blur = 0.5;
        original.typography.outline_opacity = 220;
        original.typography.shadow = 0.5;
        original.typography.bold = true;
        original.scroll.scroll_time = Duration::from_millis(9_500);
        original.scroll.fix_time = Duration::from_secs(4);
        original.scroll.speed_mode = ScrollSpeedMode::ConstantDuration;
        original.scroll.density = DensityMode::max_active(40).unwrap();
        original.scroll.line_spacing = -256;
        original.scroll.show_usernames = true;
        original.output.save_blocked = false;
        original.scroll.width_mode = WidthMode::LegacyCompat;
        original.msgbox.enabled = true;
        original.msgbox.size = Resolution::new(480, 800);
        original.msgbox.pos = Point::new(-256, 40);
        original.msgbox.font_size = 32;
        original.msgbox.duration_override = Some(Duration::from_secs(6));
        original.msgbox.gift_min_price = 5.0;
        original.filter.block_rules = BlockRules::R2L | BlockRules::SPECIAL | BlockRules::COLOR;
        original.filter.blacklist_regex = true;
        original.parse.sc_price_unit = ScPriceUnit::Yuan;
        original.parse.mode = ParseMode::Strict;
        original.output.stat_mode = StatFlags::TABLE;

        let bl_expected = Some(PathBuf::from("blacklist.txt"));
        save_config_file(&cfg_path, &original, bl_expected.as_deref()).unwrap();

        let raw_saved = std::fs::read_to_string(&cfg_path).unwrap();
        let _: Value = serde_json::from_str(&raw_saved).expect("saved config must be valid JSON");

        let mut reloaded = Config::default();
        let mut reloaded_bl = None;
        merge_config_file(&cfg_path, &mut reloaded, &mut reloaded_bl).unwrap();
        assert_eq!(reloaded, original);
        assert_eq!(reloaded_bl, bl_expected);
    }
}
