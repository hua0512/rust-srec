//! Strongly typed configuration, write options, and builder for danmaku conversion and ASS layout.

use std::fmt;
use std::num::NonZeroUsize;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use bitflags::bitflags;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::model::OutputFormat;

/// Maximum supported canvas or message-box pixel dimension (`16_384` px).
pub const MAX_CANVAS_DIM: u32 = 16_384;

/// Maximum supported baseline or message-box font pixel height (`4_096` px).
pub const MAX_FONT_SIZE: u32 = 4_096;

/// Maximum configured display duration for scrolling, fixed, or message-box events (`1` hour).
const MAX_DISPLAY_DURATION: Duration = Duration::from_secs(3_600);

/// Maximum `gift_min_price` threshold in CNY yuan (`1_000_000_000.0`).
const MAX_GIFT_MIN_PRICE: f64 = 1_000_000_000.0;

/// Maximum Gaussian blur radius (`\blur`) for outline borders (`100.0`).
const MAX_OUTLINE_BLUR: f64 = 100.0;

/// Video canvas or box dimensions in pixels (`width` x `height`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Resolution {
    /// Horizontal width in pixels.
    pub width: u32,
    /// Vertical height in pixels.
    pub height: u32,
}

impl Resolution {
    /// Construct a `width` x `height` resolution.
    #[inline]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

impl Default for Resolution {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
        }
    }
}

impl fmt::Display for Resolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

impl From<(u32, u32)> for Resolution {
    #[inline]
    fn from((width, height): (u32, u32)) -> Self {
        Self { width, height }
    }
}

impl FromStr for Resolution {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        parse_u32_pair_str(s)
            .ok_or_else(|| Error::InvalidConfig(format!("invalid resolution '{s}' (expected WxH)")))
    }
}

/// Parse a `WxH` unsigned pair string separated by `x`, `X`, `,`, `*`, or `:`.
pub(crate) fn parse_u32_pair_str(spec: &str) -> Option<Resolution> {
    let trimmed = spec.trim();
    let sep_idx = trimmed.find(['x', 'X', ',', '*', ':'])?;
    let (left, rest) = trimmed.split_at(sep_idx);
    let right = &rest[1..];
    let width = left.trim().parse::<u32>().ok()?;
    let height = right.trim().parse::<u32>().ok()?;
    Some(Resolution { width, height })
}

/// 2D integer pixel offset or anchor coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Point {
    /// Horizontal coordinate in pixels.
    pub x: i32,
    /// Vertical coordinate in pixels.
    pub y: i32,
}

impl Point {
    /// Construct an `(x, y)` coordinate.
    #[inline]
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.x, self.y)
    }
}

impl From<(i32, i32)> for Point {
    #[inline]
    fn from((x, y): (i32, i32)) -> Self {
        Self { x, y }
    }
}

impl FromStr for Point {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        parse_i32_pair_str(s)
            .ok_or_else(|| Error::InvalidConfig(format!("invalid point '{s}' (expected XxY)")))
    }
}

/// Parse an `XxY` signed pair string separated by `x`, `X`, `,`, `*`, or `:`.
pub(crate) fn parse_i32_pair_str(spec: &str) -> Option<Point> {
    let trimmed = spec.trim();
    let sep_idx = trimmed.find(['x', 'X', ',', '*', ':'])?;
    let (left, rest) = trimmed.split_at(sep_idx);
    let right = &rest[1..];
    let x = left.trim().parse::<i32>().ok()?;
    let y = right.trim().parse::<i32>().ok()?;
    Some(Point { x, y })
}

/// Velocity curve policy for scrolling (`R2L` and `L2R`) danmaku.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ScrollSpeedMode {
    /// Bilibili-style sublinear velocity curve: an 8-char danmaku (`w_ref = 8 * font_height`)
    /// traverses in `scroll_time`, while longer danmaku scale duration by
    /// `((W + w) / (W + w_ref))^0.65` so long sentences remain comfortable to read.
    #[default]
    BilibiliSmooth,
    /// Legacy C DanmakuFactory constant survival time (`end = start + scroll_time` regardless of length).
    ConstantDuration,
}

impl ScrollSpeedMode {
    /// Canonical snake_case identifier.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BilibiliSmooth => "bilibili_smooth",
            Self::ConstantDuration => "constant_duration",
        }
    }
}

impl fmt::Display for ScrollSpeedMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ScrollSpeedMode {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "smooth" | "bilibili_smooth" | "bilibili-smooth" | "bilibilismooth" | "bilibili"
            | "dampened" => Ok(Self::BilibiliSmooth),
            "constant" | "constant_duration" | "constant-duration" | "constantduration"
            | "legacy" | "fixed" => Ok(Self::ConstantDuration),
            other => Err(Error::InvalidConfig(format!(
                "unknown scroll speed mode '{other}' (expected 'smooth' or 'constant')"
            ))),
        }
    }
}

/// Maximum concurrent normal/special danmaku policy on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DensityMode {
    /// Drop danmaku whenever no non-overlapping lane is free (`-1` in DanmakuFactory).
    NoOverlap,
    /// Allow overlapping fallback lanes when the screen is full (`0` in DanmakuFactory).
    #[default]
    Unlimited,
    /// Cap active normal + special danmaku on screen to at most `N` (`> 0` in DanmakuFactory).
    MaxActive(NonZeroUsize),
}

impl DensityMode {
    /// Construct [`Self::MaxActive`] when `cap >= 1`, returning `None` for `0`.
    #[inline]
    pub const fn max_active(cap: usize) -> Option<Self> {
        match NonZeroUsize::new(cap) {
            Some(nz) => Some(Self::MaxActive(nz)),
            None => None,
        }
    }

    /// Convert from DanmakuFactory's integer `density` convention (`-1`, `0`, `> 0`).
    pub fn from_legacy_int(value: i32) -> Result<Self> {
        match value {
            -1 => Ok(Self::NoOverlap),
            0 => Ok(Self::Unlimited),
            n if n > 0 => {
                let Some(nz) = NonZeroUsize::new(n as usize) else {
                    unreachable!("positive i32 is non-zero");
                };
                Ok(Self::MaxActive(nz))
            }
            other => Err(Error::InvalidConfig(format!(
                "density must be >= -1, got {other}"
            ))),
        }
    }

    /// Convert to DanmakuFactory's integer `density` convention (`-1`, `0`, `> 0`).
    pub fn to_legacy_int(self) -> i32 {
        match self {
            Self::NoOverlap => -1,
            Self::Unlimited => 0,
            Self::MaxActive(n) => i32::try_from(n.get()).unwrap_or(i32::MAX),
        }
    }
}

/// Strategy used to estimate rendered pixel width of danmaku strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WidthMode {
    /// Grapheme-cluster + East Asian Width + proportional ASCII width table + multi-line support.
    #[default]
    Proportional,
    /// Legacy C DanmakuFactory formula (`floor(codepoint_count * height / 1.2)`).
    LegacyCompat,
}

impl WidthMode {
    /// Canonical identifier string.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proportional => "proportional",
            Self::LegacyCompat => "legacy_compat",
        }
    }
}

impl fmt::Display for WidthMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WidthMode {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "proportional" => Ok(Self::Proportional),
            "legacy" | "legacy_compat" | "legacy-compat" | "legacycompat" => Ok(Self::LegacyCompat),
            other => Err(Error::InvalidConfig(format!(
                "unknown width mode '{other}' (expected 'proportional' or 'legacy')"
            ))),
        }
    }
}

/// Interpretation of `price` attributes on XML `<sc>` elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ScPriceUnit {
    /// Automatically distinguish CNY yuan (BililiveRecorder, `rust-srec`, `raw` JSON, `< 10_000`)
    /// from milli-yuan (`>= 10_000` without recorder metadata).
    #[default]
    Auto,
    /// Always interpret `<sc price="...">` as CNY yuan (`1` = 1 CNY).
    Yuan,
    /// Always interpret `<sc price="...">` as milli-yuan (`1000` = 1 CNY).
    MilliYuan,
}

impl ScPriceUnit {
    /// Canonical identifier string.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Yuan => "yuan",
            Self::MilliYuan => "milli_yuan",
        }
    }
}

impl fmt::Display for ScPriceUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ScPriceUnit {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "yuan" => Ok(Self::Yuan),
            "milliyuan" | "milli_yuan" | "milli-yuan" => Ok(Self::MilliYuan),
            other => Err(Error::InvalidConfig(format!(
                "unknown sc-price-unit '{other}' (expected 'auto', 'yuan', or 'milliyuan')"
            ))),
        }
    }
}

/// Parsing strictness for slightly damaged or truncated live-stream recordings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ParseMode {
    /// Recover truncated/unclosed `<i>` documents, strip illegal XML 1.0 control bytes,
    /// and skip individual malformed entries while recording [`crate::Warning`]s.
    #[default]
    Lenient,
    /// Reject truncated XML documents, illegal characters, or malformed records.
    Strict,
}

bitflags! {
    /// User-configurable rules selecting which danmaku categories to block.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    pub struct BlockRules: u8 {
        /// Block right-to-left scrolling danmaku (`R2L`).
        const R2L = 1 << 0;
        /// Block left-to-right reverse scrolling danmaku (`L2R`).
        const L2R = 1 << 1;
        /// Block top-fixed danmaku (`TOP`).
        const TOP = 1 << 2;
        /// Block bottom-fixed danmaku (`BOTTOM`).
        const BOTTOM = 1 << 3;
        /// Block Mode-7 special/advanced danmaku (`SPECIAL`).
        const SPECIAL = 1 << 4;
        /// Block non-white (`color != 0xFFFFFF`) normal danmaku (`COLOR`).
        const COLOR = 1 << 5;
        /// Block duplicate active normal danmaku with identical text (`REPEAT`).
        const REPEAT = 1 << 6;
    }
}

impl FromStr for BlockRules {
    type Err = Error;

    fn from_str(spec: &str) -> Result<Self> {
        let trimmed = spec.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("null")
            || trimmed.eq_ignore_ascii_case("none")
        {
            return Ok(Self::empty());
        }

        let mut rules = Self::empty();
        for raw_part in trimmed.split(['-', ',']) {
            let part = raw_part.trim();
            if part.is_empty() {
                continue;
            }
            match part.to_ascii_uppercase().as_str() {
                "R2L" => rules |= Self::R2L,
                "L2R" => rules |= Self::L2R,
                "TOP" => rules |= Self::TOP,
                "BOTTOM" | "BTM" => rules |= Self::BOTTOM,
                "SPECIAL" | "SP" => rules |= Self::SPECIAL,
                "COLOR" | "COLOUR" => rules |= Self::COLOR,
                "REPEAT" => rules |= Self::REPEAT,
                "NULL" | "NONE" => {}
                other => {
                    return Err(Error::InvalidConfig(format!(
                        "unknown blockmode flag '{other}'"
                    )));
                }
            }
        }
        Ok(rules)
    }
}

bitflags! {
    /// Optional ASS vector statistics overlays rendered in the top-left corner.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    pub struct StatFlags: u8 {
        /// Render live per-category danmaku count table (`TABLE`).
        const TABLE = 1 << 0;
        /// Render 212-bucket timeline density histogram (`HISTOGRAM`).
        const HISTOGRAM = 1 << 1;
    }
}

impl FromStr for StatFlags {
    type Err = Error;

    fn from_str(spec: &str) -> Result<Self> {
        let trimmed = spec.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("null")
            || trimmed.eq_ignore_ascii_case("none")
        {
            return Ok(Self::empty());
        }

        let mut flags = Self::empty();
        for raw_part in trimmed.split(['-', ',']) {
            let part = raw_part.trim();
            if part.is_empty() {
                continue;
            }
            match part.to_ascii_uppercase().as_str() {
                "TABLE" => flags |= Self::TABLE,
                "HISTOGRAM" => flags |= Self::HISTOGRAM,
                "NULL" | "NONE" => {}
                other => {
                    return Err(Error::InvalidConfig(format!(
                        "unknown statmode flag '{other}'"
                    )));
                }
            }
        }
        Ok(flags)
    }
}

/// Convert positive finite `f64` seconds into a [`Duration`].
#[cfg(feature = "cli")]
pub(crate) fn positive_duration_from_secs(label: &str, secs: f64) -> Result<Duration> {
    if !secs.is_finite() || secs <= 0.0 {
        return Err(Error::InvalidConfig(format!(
            "{label} must be > 0.0s, got {secs}"
        )));
    }
    Duration::try_from_secs_f64(secs)
        .map_err(|_| Error::InvalidConfig(format!("{label} duration {secs}s is out of range")))
}

/// Convert non-negative finite `f64` seconds into `Option<Duration>` (`0.0` -> `None`).
#[cfg(feature = "cli")]
pub(crate) fn optional_duration_from_secs(label: &str, secs: f64) -> Result<Option<Duration>> {
    if !secs.is_finite() || secs < 0.0 {
        return Err(Error::InvalidConfig(format!(
            "{label} must be >= 0.0s, got {secs}"
        )));
    }
    if secs == 0.0 {
        return Ok(None);
    }
    Duration::try_from_secs_f64(secs)
        .map(Some)
        .map_err(|_| Error::InvalidConfig(format!("{label} duration {secs}s is out of range")))
}

mod duration_secs {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        duration: &Duration,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_f64(duration.as_secs_f64())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Duration, D::Error> {
        let secs = f64::deserialize(deserializer)?;
        Duration::try_from_secs_f64(secs).map_err(serde::de::Error::custom)
    }
}

mod opt_duration_secs {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        duration: &Option<Duration>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match duration {
            Some(d) => serializer.serialize_some(&d.as_secs_f64()),
            None => serializer.serialize_none(),
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Option<Duration>, D::Error> {
        let opt = Option::<f64>::deserialize(deserializer)?;
        match opt {
            None => Ok(None),
            Some(secs) => {
                if secs == 0.0 {
                    Ok(None)
                } else {
                    Duration::try_from_secs_f64(secs)
                        .map(Some)
                        .map_err(serde::de::Error::custom)
                }
            }
        }
    }
}

/// Canvas resolution, usable area fractions, and vertical margins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CanvasConfig {
    /// Canvas pixel dimensions (`1920x1080` by default).
    pub resolution: Resolution,
    /// Fraction of vertical screen height usable by normal danmaku (`(0.0, 1.0]`, default `1.0`).
    pub display_area: f64,
    /// Fraction of vertical screen height usable by scrolling danmaku (`(0.0, 1.0]`, default `1.0`).
    pub scroll_area: f64,
    /// Extra top vertical pixel offset applied to `R2L`, `L2R`, and `TOP` danmaku.
    pub top_margin: i32,
    /// Extra bottom vertical pixel offset applied to `BOTTOM` danmaku.
    pub bottom_margin: i32,
}

impl Default for CanvasConfig {
    fn default() -> Self {
        Self {
            resolution: Resolution::default(),
            display_area: 1.0,
            scroll_area: 1.0,
            top_margin: 0,
            bottom_margin: 0,
        }
    }
}

/// Font family, sizing, opacity, border, and shadow styling configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TypographyConfig {
    /// Font family name written into `[V4+ Styles]` (default `"Microsoft YaHei"`).
    pub font_name: String,
    /// Baseline font pixel height corresponding to Bilibili size `25` (default `38`).
    pub font_size: u32,
    /// Force every non-special danmaku's input font size to baseline `25`.
    pub font_size_strict: bool,
    /// Normalize all non-special font sizes to `25` if any item has `fontsize <= 0` or `>= res_y`.
    pub font_size_norm: bool,
    /// Text opacity in `1..=255` (`255` = opaque, default `180`; ASS alpha = `255 - opacity`).
    pub opacity: u8,
    /// Outline border thickness in `0.0..=4.0` (default `0.0`).
    pub outline: f64,
    /// Gaussian blur (`\blur`) applied when `outline > 0.0` in `0.0..=100.0` (default `0.0`).
    pub outline_blur: f64,
    /// Outline opacity in `0..=255` (default `255`).
    pub outline_opacity: u8,
    /// Drop shadow depth in `0.0..=4.0` (default `1.0`).
    pub shadow: f64,
    /// Enable bold weight on normal styles (`false` by default).
    pub bold: bool,
}

impl Default for TypographyConfig {
    fn default() -> Self {
        Self {
            font_name: "Microsoft YaHei".to_string(),
            font_size: 38,
            font_size_strict: false,
            font_size_norm: false,
            opacity: 180,
            outline: 0.0,
            outline_blur: 0.0,
            outline_opacity: 255,
            shadow: 1.0,
            bold: false,
        }
    }
}

/// Scrolling/fixed timing, velocity curve, density, spacing, and width measurement configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrollConfig {
    /// Reference duration for a scrolling (`R2L`/`L2R`) danmaku to traverse the screen (default `12s`).
    #[serde(with = "duration_secs")]
    pub scroll_time: Duration,
    /// Duration a stationary (`TOP`/`BOTTOM`) danmaku stays on screen (default `5s`).
    #[serde(with = "duration_secs")]
    pub fix_time: Duration,
    /// Velocity curve policy for scrolling danmaku (`ScrollSpeedMode::BilibiliSmooth` by default).
    pub speed_mode: ScrollSpeedMode,
    /// Overlap/concurrency policy (`DensityMode::Unlimited` by default).
    pub density: DensityMode,
    /// Additional vertical pixel spacing between danmaku tracks (default `0`, may be negative).
    pub line_spacing: i32,
    /// Prefix normal danmaku with the sender's username (`false` by default).
    pub show_usernames: bool,
    /// Text pixel width estimator mode (`WidthMode::Proportional` by default).
    pub width_mode: WidthMode,
}

impl Default for ScrollConfig {
    fn default() -> Self {
        Self {
            scroll_time: Duration::from_secs(12),
            fix_time: Duration::from_secs(5),
            speed_mode: ScrollSpeedMode::BilibiliSmooth,
            density: DensityMode::Unlimited,
            line_spacing: 0,
            show_usernames: false,
            width_mode: WidthMode::Proportional,
        }
    }
}

/// Live gift, SuperChat, and Guard message box (`MSG`) configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MsgBoxConfig {
    /// Render the gift/SuperChat/Guard message box (`true` by default).
    pub enabled: bool,
    /// Message box dimensions in pixels (`500x1080` by default).
    pub size: Resolution,
    /// Top-left anchor position of the message box (`20, 0` by default).
    pub pos: Point,
    /// Base font size inside message cards (default `38`).
    pub font_size: u32,
    /// Optional override for card display duration (`None` = use each event's own duration).
    #[serde(with = "opt_duration_secs")]
    pub duration_override: Option<Duration>,
    /// Minimum gift/SC value in CNY yuan required to display (`0.0` by default).
    pub gift_min_price: f64,
}

impl Default for MsgBoxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            size: Resolution {
                width: 500,
                height: 1080,
            },
            pos: Point { x: 20, y: 0 },
            font_size: 38,
            duration_override: None,
            gift_min_price: 0.0,
        }
    }
}

/// Filtering and blacklist configuration.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterConfig {
    /// Category, color, and repeat block rules.
    pub block_rules: BlockRules,
    /// In-memory blacklist rules (populated directly or via [`Self::extend_from_file`]).
    ///
    /// When `blacklist_regex` is `false`:
    /// - `<123456>` matches numeric sender UID `123456` (full 64-bit `u64`).
    /// - `[Alice]` matches exact sender username `Alice`.
    /// - Any other non-empty rule matches as a case-sensitive substring of the text.
    ///
    /// When `blacklist_regex` is `true`, every rule is compiled into a single-pass `RegexSet`.
    pub blacklist_rules: Vec<String>,
    /// Interpret `blacklist_rules` as UTF-8 regular expressions.
    pub blacklist_regex: bool,
}

impl FilterConfig {
    /// Read newline-delimited blacklist rules from `path` (stripping any UTF-8 BOM and `\r`)
    /// and append non-empty lines to [`Self::blacklist_rules`].
    pub fn extend_from_file(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let content = std::fs::read_to_string(path)
            .map_err(|source| Error::io_path("reading blacklist", path, source))?;
        let content = content.strip_prefix('\u{FEFF}').unwrap_or(&content);
        for line in content.lines() {
            let rule = line.trim_end_matches('\r');
            if !rule.is_empty() {
                self.blacklist_rules.push(rule.to_string());
            }
        }
        Ok(())
    }
}

/// Output formatting and statistics overlay configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    /// Emit blocked danmaku as `Comment:` lines in ASS or negative modes in XML/JSON (`true` by default).
    pub save_blocked: bool,
    /// Optional ASS vector statistics overlays (`TABLE` / `HISTOGRAM`).
    pub stat_mode: StatFlags,
    /// Escape ASCII spaces as `\h` in ordinary ASS lines (`true` by default, matching DanmakuFactory).
    pub escape_spaces_as_hard: bool,
    /// Prepend a UTF-8 BOM (`EF BB BF`) when writing ASS output (`false` by default).
    pub write_utf8_bom: bool,
    /// Use CRLF (`\r\n`) instead of LF (`\n`) when writing ASS output (`false` by default).
    pub crlf_newlines: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            save_blocked: true,
            stat_mode: StatFlags::empty(),
            escape_spaces_as_hard: true,
            write_utf8_bom: false,
            crlf_newlines: false,
        }
    }
}

/// Memory and DoS protection limits applied while reading untrusted inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitsConfig {
    /// Maximum raw input bytes read from a single source (default `512 MiB`).
    pub max_input_bytes: u64,
    /// Maximum decoded text bytes stored in the string arena (default `256 MiB`).
    pub max_arena_bytes: usize,
    /// Maximum number of danmaku/message items collected in one pool (default `2_000_000`).
    pub max_items: usize,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            max_input_bytes: 512 * 1024 * 1024,
            max_arena_bytes: 256 * 1024 * 1024,
            max_items: 2_000_000,
        }
    }
}

/// Input parsing tolerance, SuperChat unit resolution, and resource budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ParseConfig {
    /// Parsing strictness (`ParseMode::Lenient` by default).
    pub mode: ParseMode,
    /// How `<sc price="...">` units are resolved (`ScPriceUnit::Auto` by default).
    pub sc_price_unit: ScPriceUnit,
    /// Resource caps for untrusted inputs.
    pub limits: LimitsConfig,
}

/// Per-operation file writing options (`format`, `overwrite`, and `atomic` staging).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteOptions {
    /// Explicit output format override; inferred from destination extension when `None`.
    pub format: Option<OutputFormat>,
    /// Overwrite an existing destination file (`true` by default).
    pub overwrite: bool,
    /// Write via a sibling temporary file + `sync_all` + atomic publish (`true` by default).
    pub atomic: bool,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl WriteOptions {
    /// Default file write options (`format: None, overwrite: true, atomic: true`).
    #[inline]
    pub const fn new() -> Self {
        Self {
            format: None,
            overwrite: true,
            atomic: true,
        }
    }

    /// Set an explicit [`OutputFormat`] override.
    #[inline]
    pub const fn format(mut self, format: OutputFormat) -> Self {
        self.format = Some(format);
        self
    }

    /// Set an optional [`OutputFormat`] override directly.
    #[inline]
    pub const fn maybe_format(mut self, format: Option<OutputFormat>) -> Self {
        self.format = format;
        self
    }

    /// Configure whether existing destination files may be replaced.
    #[inline]
    pub const fn overwrite(mut self, overwrite: bool) -> Self {
        self.overwrite = overwrite;
        self
    }

    /// Configure whether writes stage through a sibling temporary file with `sync_all` + rename.
    #[inline]
    pub const fn atomic(mut self, atomic: bool) -> Self {
        self.atomic = atomic;
        self
    }
}

/// Top-level danmaku conversion and layout configuration.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Canvas resolution, display/scroll fractions, and margins.
    pub canvas: CanvasConfig,
    /// Font family, sizing, opacity, outline, and shadow settings.
    pub typography: TypographyConfig,
    /// Timing, velocity curve, density, line spacing, usernames, and width estimator settings.
    pub scroll: ScrollConfig,
    /// SuperChat, Gift, and Guard message box settings.
    pub msgbox: MsgBoxConfig,
    /// Block rules and blacklist settings.
    pub filter: FilterConfig,
    /// Output formatting and statistics overlay settings.
    pub output: OutputConfig,
    /// Parsing tolerance, SuperChat unit resolution, and resource limits.
    pub parse: ParseConfig,
}

impl Config {
    /// Start building a [`Config`] with group closures and fluent setters.
    pub fn builder() -> ConfigBuilder {
        ConfigBuilder::default()
    }

    /// Validate all configuration invariants, including regex syntax when `blacklist_regex` is enabled.
    pub fn validate(&self) -> Result<()> {
        let _ = crate::filter::CompiledFilter::compile(&self.filter)?;
        self.validate_scalar_bounds()
    }

    /// Validate numeric, string, duration, and resource limit bounds without compiling regexes.
    pub(crate) fn validate_scalar_bounds(&self) -> Result<()> {
        if !(1..=MAX_CANVAS_DIM).contains(&self.canvas.resolution.width)
            || !(1..=MAX_CANVAS_DIM).contains(&self.canvas.resolution.height)
        {
            return Err(Error::InvalidConfig(format!(
                "canvas resolution width and height must be in 1..={MAX_CANVAS_DIM}, got {}",
                self.canvas.resolution
            )));
        }
        if !self.canvas.display_area.is_finite()
            || self.canvas.display_area <= 0.0
            || self.canvas.display_area > 1.0
        {
            return Err(Error::InvalidConfig(format!(
                "display_area must be in (0.0, 1.0], got {}",
                self.canvas.display_area
            )));
        }
        if !self.canvas.scroll_area.is_finite()
            || self.canvas.scroll_area <= 0.0
            || self.canvas.scroll_area > 1.0
        {
            return Err(Error::InvalidConfig(format!(
                "scroll_area must be in (0.0, 1.0], got {}",
                self.canvas.scroll_area
            )));
        }
        if self.scroll.scroll_time.is_zero() || self.scroll.scroll_time > MAX_DISPLAY_DURATION {
            return Err(Error::InvalidConfig(format!(
                "scroll_time must be in (0s, {}s], got {:?}",
                MAX_DISPLAY_DURATION.as_secs(),
                self.scroll.scroll_time
            )));
        }
        if self.scroll.fix_time.is_zero() || self.scroll.fix_time > MAX_DISPLAY_DURATION {
            return Err(Error::InvalidConfig(format!(
                "fix_time must be in (0s, {}s], got {:?}",
                MAX_DISPLAY_DURATION.as_secs(),
                self.scroll.fix_time
            )));
        }
        if crate::escape::sanitize_ass_tag_value(&self.typography.font_name)
            .trim()
            .is_empty()
        {
            return Err(Error::InvalidConfig(
                "font_name must contain at least one printable non-delimiter character".to_string(),
            ));
        }
        if !(1..=MAX_FONT_SIZE).contains(&self.typography.font_size) {
            return Err(Error::InvalidConfig(format!(
                "typography.font_size must be in 1..={MAX_FONT_SIZE}, got {}",
                self.typography.font_size
            )));
        }
        if self.typography.opacity == 0 {
            return Err(Error::InvalidConfig(
                "opacity must be in 1..=255".to_string(),
            ));
        }
        if !self.typography.outline.is_finite() || !(0.0..=4.0).contains(&self.typography.outline) {
            return Err(Error::InvalidConfig(format!(
                "outline must be in 0.0..=4.0, got {}",
                self.typography.outline
            )));
        }
        if !self.typography.outline_blur.is_finite()
            || !(0.0..=MAX_OUTLINE_BLUR).contains(&self.typography.outline_blur)
        {
            return Err(Error::InvalidConfig(format!(
                "outline_blur must be in 0.0..={MAX_OUTLINE_BLUR}, got {}",
                self.typography.outline_blur
            )));
        }
        if !self.typography.shadow.is_finite() || !(0.0..=4.0).contains(&self.typography.shadow) {
            return Err(Error::InvalidConfig(format!(
                "shadow must be in 0.0..=4.0, got {}",
                self.typography.shadow
            )));
        }
        if !(1..=MAX_FONT_SIZE).contains(&self.msgbox.font_size) {
            return Err(Error::InvalidConfig(format!(
                "msgbox.font_size must be in 1..={MAX_FONT_SIZE}, got {}",
                self.msgbox.font_size
            )));
        }
        if !(1..=MAX_CANVAS_DIM).contains(&self.msgbox.size.width)
            || !(1..=MAX_CANVAS_DIM).contains(&self.msgbox.size.height)
        {
            return Err(Error::InvalidConfig(format!(
                "msgbox.size width and height must be in 1..={MAX_CANVAS_DIM}, got {}",
                self.msgbox.size
            )));
        }
        if self.msgbox.enabled
            && (self.msgbox.size.width <= self.msgbox.font_size
                || self.msgbox.size.height <= self.msgbox.font_size)
        {
            return Err(Error::InvalidConfig(format!(
                "msgbox.size ({}) must exceed msgbox.font_size ({})",
                self.msgbox.size, self.msgbox.font_size
            )));
        }
        if let Some(d) = self.msgbox.duration_override
            && (d.is_zero() || d > MAX_DISPLAY_DURATION)
        {
            return Err(Error::InvalidConfig(format!(
                "msgbox.duration_override must be in (0s, {}s], got {:?}",
                MAX_DISPLAY_DURATION.as_secs(),
                d
            )));
        }
        if !self.msgbox.gift_min_price.is_finite()
            || !(0.0..=MAX_GIFT_MIN_PRICE).contains(&self.msgbox.gift_min_price)
        {
            return Err(Error::InvalidConfig(format!(
                "msgbox.gift_min_price must be in 0.0..={MAX_GIFT_MIN_PRICE}, got {}",
                self.msgbox.gift_min_price
            )));
        }
        if self.parse.limits.max_input_bytes == 0 {
            return Err(Error::InvalidConfig(
                "limits.max_input_bytes must be >= 1".to_string(),
            ));
        }
        if self.parse.limits.max_items == 0 {
            return Err(Error::InvalidConfig(
                "limits.max_items must be >= 1".to_string(),
            ));
        }
        if self.parse.limits.max_arena_bytes == 0
            || self.parse.limits.max_arena_bytes > u32::MAX as usize
        {
            return Err(Error::InvalidConfig(format!(
                "limits.max_arena_bytes must be in 1..={}, got {}",
                u32::MAX,
                self.parse.limits.max_arena_bytes
            )));
        }
        Ok(())
    }
}

/// Fluent builder for [`Config`].
#[derive(Debug, Clone, Default)]
pub struct ConfigBuilder {
    config: Config,
}

impl ConfigBuilder {
    /// Customize [`CanvasConfig`] via a closure.
    pub fn canvas(mut self, f: impl FnOnce(&mut CanvasConfig)) -> Self {
        f(&mut self.config.canvas);
        self
    }

    /// Customize [`TypographyConfig`] via a closure.
    pub fn typography(mut self, f: impl FnOnce(&mut TypographyConfig)) -> Self {
        f(&mut self.config.typography);
        self
    }

    /// Customize [`ScrollConfig`] via a closure.
    pub fn scroll(mut self, f: impl FnOnce(&mut ScrollConfig)) -> Self {
        f(&mut self.config.scroll);
        self
    }

    /// Customize [`MsgBoxConfig`] via a closure.
    pub fn msgbox(mut self, f: impl FnOnce(&mut MsgBoxConfig)) -> Self {
        f(&mut self.config.msgbox);
        self
    }

    /// Customize [`FilterConfig`] via a closure.
    pub fn filter(mut self, f: impl FnOnce(&mut FilterConfig)) -> Self {
        f(&mut self.config.filter);
        self
    }

    /// Customize [`OutputConfig`] via a closure.
    pub fn output(mut self, f: impl FnOnce(&mut OutputConfig)) -> Self {
        f(&mut self.config.output);
        self
    }

    /// Customize [`ParseConfig`] via a closure.
    pub fn parse(mut self, f: impl FnOnce(&mut ParseConfig)) -> Self {
        f(&mut self.config.parse);
        self
    }

    /// Set canvas width and height in pixels.
    pub fn resolution(mut self, width: u32, height: u32) -> Self {
        self.config.canvas.resolution = Resolution { width, height };
        self
    }

    /// Set baseline font family name and pixel height.
    pub fn font(mut self, name: impl Into<String>, size: u32) -> Self {
        self.config.typography.font_name = name.into();
        self.config.typography.font_size = size;
        self
    }

    /// Set text opacity (`1..=255`).
    pub fn opacity(mut self, opacity: u8) -> Self {
        self.config.typography.opacity = opacity;
        self
    }

    /// Set screen density mode.
    pub fn density(mut self, density: DensityMode) -> Self {
        self.config.scroll.density = density;
        self
    }

    /// Set scrolling danmaku velocity curve mode.
    pub fn scroll_speed(mut self, mode: ScrollSpeedMode) -> Self {
        self.config.scroll.speed_mode = mode;
        self
    }

    /// Set text pixel width estimator mode.
    pub fn width_mode(mut self, mode: WidthMode) -> Self {
        self.config.scroll.width_mode = mode;
        self
    }

    /// Enable or disable the gift/SuperChat/Guard message box.
    pub fn show_msgbox(mut self, enabled: bool) -> Self {
        self.config.msgbox.enabled = enabled;
        self
    }

    /// Validate all invariants and return the built [`Config`].
    pub fn build(self) -> Result<Config> {
        self.config.validate()?;
        Ok(self.config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_enforces_bounds_and_accepts_exact_boundaries() {
        let check_invalid = |mutate: fn(&mut Config)| {
            let mut cfg = Config::default();
            mutate(&mut cfg);
            assert!(
                matches!(cfg.validate(), Err(Error::InvalidConfig(_))),
                "expected InvalidConfig for {cfg:?}"
            );
        };
        let check_valid = |mutate: fn(&mut Config)| {
            let mut cfg = Config::default();
            mutate(&mut cfg);
            cfg.validate()
                .unwrap_or_else(|e| panic!("expected valid config, got {e:?} for {cfg:?}"));
        };

        // Canvas resolution: 1..=16_384
        let invalid_resolutions: &[fn(&mut Config)] = &[
            |c| c.canvas.resolution.width = 0,
            |c| c.canvas.resolution.height = 0,
            |c| c.canvas.resolution.width = MAX_CANVAS_DIM + 1,
            |c| c.canvas.resolution.height = MAX_CANVAS_DIM + 1,
            |c| c.canvas.resolution.width = u32::MAX,
            |c| c.canvas.resolution.height = u32::MAX,
        ];
        for &bad in invalid_resolutions {
            check_invalid(bad);
        }
        check_valid(|c| c.canvas.resolution = Resolution::from((1, 1)));
        check_valid(|c| c.canvas.resolution = Resolution::from((MAX_CANVAS_DIM, MAX_CANVAS_DIM)));

        // display_area & scroll_area: (0.0, 1.0]
        for bad_area in [0.0, -0.1, 1.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut c1 = Config::default();
            c1.canvas.display_area = bad_area;
            assert!(matches!(c1.validate(), Err(Error::InvalidConfig(_))));

            let mut c2 = Config::default();
            c2.canvas.scroll_area = bad_area;
            assert!(matches!(c2.validate(), Err(Error::InvalidConfig(_))));
        }
        check_valid(|c| {
            c.canvas.display_area = 0.0001;
            c.canvas.scroll_area = 1.0;
        });

        // scroll_time & fix_time: (0s, 3600s]
        for bad_dur in [Duration::ZERO, Duration::from_secs(3_601)] {
            let mut c1 = Config::default();
            c1.scroll.scroll_time = bad_dur;
            assert!(matches!(c1.validate(), Err(Error::InvalidConfig(_))));

            let mut c2 = Config::default();
            c2.scroll.fix_time = bad_dur;
            assert!(matches!(c2.validate(), Err(Error::InvalidConfig(_))));
        }
        check_valid(|c| {
            c.scroll.scroll_time = Duration::from_micros(100);
            c.scroll.fix_time = Duration::from_secs(3_600);
        });

        // Typography: font_size (1..=4096), font_name, opacity, outline, outline_blur, shadow
        let invalid_typography: &[fn(&mut Config)] = &[
            |c| c.typography.font_size = 0,
            |c| c.typography.font_size = MAX_FONT_SIZE + 1,
            |c| c.typography.font_name = String::new(),
            |c| c.typography.font_name = "\0,\n{}".to_string(),
            |c| c.typography.font_name = "\0,\n ".to_string(),
            |c| c.typography.opacity = 0,
            |c| c.typography.outline = -0.1,
            |c| c.typography.outline = 4.5,
            |c| c.typography.outline = f64::NAN,
            |c| c.typography.outline_blur = -0.1,
            |c| c.typography.outline_blur = 100.1,
            |c| c.typography.outline_blur = f64::INFINITY,
            |c| c.typography.outline_blur = f64::NAN,
            |c| c.typography.shadow = -0.1,
            |c| c.typography.shadow = 4.1,
            |c| c.typography.shadow = f64::NAN,
        ];
        for &bad in invalid_typography {
            check_invalid(bad);
        }
        check_valid(|c| {
            c.typography.font_size = 1;
            c.typography.font_name = "字".repeat(42);
            c.typography.opacity = 1;
            c.typography.outline = 0.0;
            c.typography.outline_blur = 100.0;
            c.typography.shadow = 0.0;
        });
        check_valid(|c| {
            c.typography.font_size = MAX_FONT_SIZE;
            c.typography.opacity = 255;
            c.typography.outline = 4.0;
            c.typography.shadow = 4.0;
        });

        // MsgBox: font_size, size bounds, duration_override, gift_min_price, limits
        let invalid_msgbox_and_limits: &[fn(&mut Config)] = &[
            |c| c.msgbox.font_size = 0,
            |c| c.msgbox.font_size = MAX_FONT_SIZE + 1,
            |c| c.msgbox.size.width = 38,
            |c| c.msgbox.size.height = 38,
            |c| c.msgbox.size.width = MAX_CANVAS_DIM + 1,
            |c| c.msgbox.size.height = MAX_CANVAS_DIM + 1,
            |c| {
                c.msgbox.enabled = false;
                c.msgbox.size.width = 0;
            },
            |c| {
                c.msgbox.enabled = false;
                c.msgbox.size.height = MAX_CANVAS_DIM + 1;
            },
            |c| c.msgbox.duration_override = Some(Duration::ZERO),
            |c| c.msgbox.duration_override = Some(Duration::from_secs(3_601)),
            |c| c.msgbox.gift_min_price = -0.1,
            |c| c.msgbox.gift_min_price = MAX_GIFT_MIN_PRICE + 1.0,
            |c| c.msgbox.gift_min_price = f64::INFINITY,
            |c| c.parse.limits.max_input_bytes = 0,
            |c| c.parse.limits.max_items = 0,
            |c| c.parse.limits.max_arena_bytes = 0,
        ];
        for &bad in invalid_msgbox_and_limits {
            check_invalid(bad);
        }
        check_valid(|c| {
            c.msgbox.enabled = true;
            c.msgbox.font_size = 38;
            c.msgbox.size = Resolution::from((39, 39));
            c.msgbox.duration_override = Some(Duration::from_secs(10));
        });
        check_valid(|c| {
            c.msgbox.enabled = false;
            c.msgbox.size = Resolution::from((1, 1));
        });

        // Regex syntax is validated upfront when blacklist_regex is true.
        let mut bad_regex = Config::default();
        bad_regex.filter.blacklist_regex = true;
        bad_regex.filter.blacklist_rules = vec!["[unclosed".to_string()];
        assert!(matches!(
            bad_regex.validate(),
            Err(Error::InvalidRegex { .. })
        ));
    }

    #[test]
    fn partial_nested_json_deserializes_with_defaults_and_durations() {
        let cfg: Config = serde_json::from_str(
            r#"{
                "typography": { "font_size": 42 },
                "scroll": { "scroll_time": 9.5, "speed_mode": "constant_duration" },
                "msgbox": { "pos": { "x": 16 }, "duration_override": 6.5 }
            }"#,
        )
        .unwrap();

        assert_eq!(cfg.typography.font_size, 42);
        assert_eq!(cfg.typography.font_name, "Microsoft YaHei");
        assert_eq!(cfg.typography.opacity, 180);
        assert_eq!(cfg.canvas.resolution, Resolution::new(1920, 1080));
        assert_eq!(cfg.scroll.scroll_time, Duration::from_millis(9_500));
        assert_eq!(cfg.scroll.fix_time, Duration::from_secs(5));
        assert_eq!(cfg.scroll.speed_mode, ScrollSpeedMode::ConstantDuration);
        assert_eq!(cfg.msgbox.pos, Point::new(16, 0));
        assert_eq!(cfg.msgbox.size, Resolution::new(500, 1080));
        assert_eq!(
            cfg.msgbox.duration_override,
            Some(Duration::from_millis(6_500))
        );

        // Zero duration_override in JSON maps cleanly to None.
        let cfg_zero: Config =
            serde_json::from_str(r#"{"msgbox": {"duration_override": 0.0}}"#).unwrap();
        assert_eq!(cfg_zero.msgbox.duration_override, None);
    }
}
