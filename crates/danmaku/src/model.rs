//! Zero-copy public data model (`Pool`, `DanmakuRef`, `DanmakuMut`, `AssPlan`, `ConvertReport`)
//! backed by a crate-private contiguous string arena.

use std::fmt;
use std::iter::FusedIterator;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use bitflags::bitflags;
use serde::{Deserialize, Serialize};

use crate::config::{BlockRules, LimitsConfig};
use crate::error::{Error, LimitKind, Result, Warning};

/// Maximum clamp timestamp in milliseconds (~596 hours, fitting comfortably in 32/64-bit ASS math).
pub(crate) const MAX_ASS_MS: i64 = 2_147_483_640;

/// Default baseline font size in Bilibili XML (`25`).
pub(crate) const BASELINE_FONT_SIZE: i32 = 25;

/// Default white RGB color (`0xFFFFFF`).
pub(crate) const WHITE_RGB: u32 = 0x00FF_FFFF;

/// Default display duration for a `<gift>` without explicit stay time (`5000` ms).
pub(crate) const DEFAULT_GIFT_DURATION_MS: i64 = 5_000;

/// Default display duration for a `<guard>` card when not overridden (`5000` ms).
pub(crate) const DEFAULT_GUARD_DURATION_MS: i64 = 5_000;

/// Convert floating-point seconds to integer milliseconds with nearest-millisecond rounding.
#[inline]
pub(crate) fn seconds_to_ms(secs: f64) -> i64 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0;
    }
    let ms = (secs * 1000.0 + 0.5).floor();
    if ms >= MAX_ASS_MS as f64 {
        MAX_ASS_MS
    } else {
        ms as i64
    }
}

/// Convert floating-point seconds to centisecond-quantized ASS milliseconds (`10` ms steps),
/// matching DanmakuFactory's `GET_ASS_MS_FLT` rounding behavior.
#[inline]
pub(crate) fn seconds_to_ass_ms(secs: f64) -> i64 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0;
    }
    let cs = (secs * 100.0 + 0.55).floor();
    let ms = cs * 10.0;
    if ms >= MAX_ASS_MS as f64 {
        MAX_ASS_MS
    } else {
        ms as i64
    }
}

/// Convert a [`Duration`] to centisecond-quantized ASS milliseconds (`10` ms steps).
#[inline]
pub(crate) fn duration_to_ass_ms(duration: Duration) -> i64 {
    seconds_to_ass_ms(duration.as_secs_f64())
}

/// Quantize a millisecond timestamp to the nearest 10 ms centisecond step (`>= 0`).
#[inline]
pub(crate) fn quantize_ass_ms(ms: i64) -> i64 {
    if ms <= 0 {
        0
    } else {
        ((ms.saturating_add(5)) / 10 * 10).min(MAX_ASS_MS)
    }
}

/// Compact 8-byte slice handle into a [`StringArena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct TextSpan {
    /// Byte start offset in the arena.
    pub(crate) offset: u32,
    /// Byte length in UTF-8.
    pub(crate) len: u32,
}

impl TextSpan {
    /// Canonical empty span (`0..0`).
    pub(crate) const EMPTY: Self = Self { offset: 0, len: 0 };

    /// Return `true` when this span has zero byte length.
    #[inline]
    pub(crate) fn is_empty(self) -> bool {
        self.len == 0
    }
}

/// Contiguous UTF-8 string storage eliminating millions of per-danmaku heap allocations.
#[derive(Debug, Clone, Default)]
pub(crate) struct StringArena {
    buf: String,
    max_bytes: usize,
}

impl StringArena {
    /// Create a new arena bounded by `max_bytes` with an initial byte capacity hint.
    pub(crate) fn with_capacity_and_limit(capacity: usize, max_bytes: usize) -> Self {
        let mut buf = String::new();
        let _ = buf.try_reserve(capacity.min(max_bytes));
        Self { buf, max_bytes }
    }

    /// Create an arena using default limit (`256 MiB`).
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::with_capacity_and_limit(0, LimitsConfig::default().max_arena_bytes)
    }

    /// Total UTF-8 bytes currently interned in the arena.
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.buf.len()
    }

    /// Append `s` into the contiguous buffer and return its [`TextSpan`].
    #[inline]
    pub(crate) fn intern(&mut self, s: &str) -> Result<TextSpan> {
        if s.is_empty() {
            return Ok(TextSpan::EMPTY);
        }
        let new_len = self.buf.len().saturating_add(s.len());
        let cap = self.max_bytes.min(u32::MAX as usize);
        if new_len > cap {
            return Err(Error::ResourceLimitExceeded {
                kind: LimitKind::ArenaBytes,
                limit: cap as u64,
            });
        }
        let offset = self.buf.len() as u32;
        let len = s.len() as u32;
        self.buf.push_str(s);
        Ok(TextSpan { offset, len })
    }

    /// Resolve a [`TextSpan`] created by this arena back to `&str`.
    #[inline]
    pub(crate) fn get(&self, span: TextSpan) -> &str {
        if span.len == 0 {
            return "";
        }
        let start = span.offset as usize;
        let end = start + span.len as usize;
        &self.buf[start..end]
    }
}

bitflags! {
    /// Diagnostic bitflags recording why a danmaku or live-room message was blocked.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    pub struct BlockReasons: u16 {
        /// Blocked because right-to-left scrolling danmaku were disabled (`R2L`).
        const R2L = 1 << 0;
        /// Blocked because left-to-right reverse scrolling danmaku were disabled (`L2R`).
        const L2R = 1 << 1;
        /// Blocked because top-fixed danmaku were disabled (`TOP`).
        const TOP = 1 << 2;
        /// Blocked because bottom-fixed danmaku were disabled (`BOTTOM`).
        const BOTTOM = 1 << 3;
        /// Blocked because Mode-7 special danmaku were disabled (`SPECIAL`).
        const SPECIAL = 1 << 4;
        /// Blocked because colored normal danmaku were disabled (`COLOR`).
        const COLOR = 1 << 5;
        /// Blocked as an on-screen duplicate of an active normal danmaku (`REPEAT`).
        const REPEAT = 1 << 6;
        /// Blocked because the screen density limit was reached (`DENSITY`).
        const DENSITY = 1 << 7;
        /// Blocked by a UID, username, keyword, or regex blacklist rule (`BLACKLIST`).
        const BLACKLIST = 1 << 8;
        /// Already marked blocked in the source input (e.g. ASS `Comment:` or negative mode).
        const PRE_BLOCKED = 1 << 9;
    }
}

impl From<BlockRules> for BlockReasons {
    #[inline]
    fn from(rules: BlockRules) -> Self {
        Self::from_bits_truncate(u16::from(rules.bits()))
    }
}

/// 24-bit RGB color (`0x00RRGGBB`).
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgb(u32);

impl Default for Rgb {
    #[inline]
    fn default() -> Self {
        Self::WHITE
    }
}

impl Rgb {
    /// Standard white (`0xFFFFFF`).
    pub const WHITE: Self = Self(WHITE_RGB);

    /// Construct an RGB color from 8-bit red, green, and blue channels.
    #[inline]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self(((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
    }

    /// Construct from a 24-bit `0xRRGGBB` integer (upper 8 bits are masked off).
    #[inline]
    pub const fn from_u24(raw: u32) -> Self {
        Self(raw & WHITE_RGB)
    }

    /// Return the 24-bit `0x00RRGGBB` integer value.
    #[inline]
    pub const fn as_u32(self) -> u32 {
        self.0
    }

    /// Red channel (`0..=255`).
    #[inline]
    pub const fn r(self) -> u8 {
        ((self.0 >> 16) & 0xFF) as u8
    }

    /// Green channel (`0..=255`).
    #[inline]
    pub const fn g(self) -> u8 {
        ((self.0 >> 8) & 0xFF) as u8
    }

    /// Blue channel (`0..=255`).
    #[inline]
    pub const fn b(self) -> u8 {
        (self.0 & 0xFF) as u8
    }
}

/// Signed timestamp offset applied when ingesting an input source.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct TimeOffset(i64);

impl TimeOffset {
    /// Zero offset (`0 ms`).
    pub const ZERO: Self = Self(0);

    /// Construct a timestamp offset from signed milliseconds.
    #[inline]
    pub const fn from_millis(millis: i64) -> Self {
        Self(millis)
    }

    /// Convert finite floating-point seconds to a millisecond [`TimeOffset`],
    /// rejecting `NaN`, infinities, and magnitudes exceeding `MAX_ASS_MS` (~596 hours).
    pub fn try_from_secs_f64(secs: f64) -> Result<Self> {
        if !secs.is_finite() {
            return Err(Error::InvalidConfig(format!(
                "time offset must be finite, got {secs}"
            )));
        }
        let ms = (secs * 1000.0).round();
        let limit = MAX_ASS_MS as f64;
        if !(-limit..=limit).contains(&ms) {
            return Err(Error::InvalidConfig(format!(
                "time offset {secs}s exceeds supported timestamp range"
            )));
        }
        Ok(Self(ms as i64))
    }

    /// Return the signed offset in milliseconds.
    #[inline]
    pub const fn as_millis(self) -> i64 {
        self.0
    }
}

/// Supported input formats.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputFormat {
    /// Bilibili / BililiveRecorder / blrec / `rust-srec` XML.
    Xml,
    /// AcFun / DanmakuFactory JSON.
    Json,
    /// SubStation Alpha v4+ (`.ass`) subtitle input.
    Ass,
}

impl InputFormat {
    /// Detect input format from file extension (`xml`, `json`, `ass`).
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        let ext = path.as_ref().extension()?.to_str()?;
        Self::from_str(ext).ok()
    }

    /// Canonical lowercase format identifier (`"xml"`, `"json"`, `"ass"`).
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Xml => "xml",
            Self::Json => "json",
            Self::Ass => "ass",
        }
    }
}

impl fmt::Display for InputFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for InputFormat {
    type Err = Error;

    fn from_str(label: &str) -> Result<Self> {
        if label.eq_ignore_ascii_case("xml") {
            Ok(Self::Xml)
        } else if label.eq_ignore_ascii_case("json") {
            Ok(Self::Json)
        } else if label.eq_ignore_ascii_case("ass") {
            Ok(Self::Ass)
        } else {
            Err(Error::UnsupportedFormat(format!(
                "unknown input format '{label}'"
            )))
        }
    }
}

/// Supported output formats.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    /// SubStation Alpha v4+ (`.ass`).
    Ass,
    /// Bilibili-compatible XML (`.xml`).
    Xml,
    /// DanmakuFactory-compatible JSON (`.json`).
    Json,
}

impl OutputFormat {
    /// Detect output format from file extension (`ass`, `xml`, `json`).
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        let ext = path.as_ref().extension()?.to_str()?;
        Self::from_str(ext).ok()
    }

    /// Canonical lowercase format identifier (`"ass"`, `"xml"`, `"json"`).
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ass => "ass",
            Self::Xml => "xml",
            Self::Json => "json",
        }
    }
}

impl fmt::Display for OutputFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for OutputFormat {
    type Err = Error;

    fn from_str(label: &str) -> Result<Self> {
        if label.eq_ignore_ascii_case("ass") {
            Ok(Self::Ass)
        } else if label.eq_ignore_ascii_case("xml") {
            Ok(Self::Xml)
        } else if label.eq_ignore_ascii_case("json") {
            Ok(Self::Json)
        } else {
            Err(Error::UnsupportedFormat(format!(
                "unknown output format '{label}'"
            )))
        }
    }
}

/// Specification of one input file and its optional format override and timestamp offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputFile {
    /// Path to the input file.
    pub path: PathBuf,
    /// Explicit input format override; inferred from `path` extension when `None`.
    pub format: Option<InputFormat>,
    /// Signed timestamp offset applied to all records read from this input.
    pub time_offset: TimeOffset,
}

impl InputFile {
    /// Create an input specification for `path` with inferred format and [`TimeOffset::ZERO`].
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            format: None,
            time_offset: TimeOffset::ZERO,
        }
    }

    /// Set an explicit input format override.
    #[inline]
    pub const fn with_format(mut self, format: InputFormat) -> Self {
        self.format = Some(format);
        self
    }

    /// Set a signed timestamp offset applied to records read from this file.
    #[inline]
    pub const fn with_time_offset(mut self, offset: TimeOffset) -> Self {
        self.time_offset = offset;
        self
    }
}

impl<P: Into<PathBuf>> From<P> for InputFile {
    fn from(path: P) -> Self {
        Self::new(path)
    }
}

/// Standard four-mode normal danmaku display categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NormalMode {
    /// Right-to-left scrolling (Bilibili modes `1`, `2`, `3`).
    R2L,
    /// Left-to-right reverse scrolling (Bilibili mode `6`).
    L2R,
    /// Top-centered stationary (Bilibili mode `5`).
    Top,
    /// Bottom-centered stationary (Bilibili mode `4`).
    Bottom,
}

impl NormalMode {
    /// Corresponding Bilibili XML mode integer (`1`, `6`, `5`, `4`).
    #[inline]
    pub(crate) fn to_bilibili_xml_mode(self) -> u8 {
        match self {
            Self::R2L => 1,
            Self::L2R => 6,
            Self::Top => 5,
            Self::Bottom => 4,
        }
    }

    /// Corresponding JSON mode integer (`1`, `6`, `5`, `4`).
    #[inline]
    pub(crate) fn to_json_mode(self) -> u8 {
        self.to_bilibili_xml_mode()
    }
}

/// Mode-7 advanced/positioned danmaku motion, rotation, and fade parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpecialParams {
    /// Total lifetime in milliseconds.
    pub exist_ms: i64,
    /// Active movement duration in milliseconds.
    pub move_ms: i64,
    /// Initial stationary pause before movement starts, in milliseconds.
    pub pause_ms: i64,
    /// Start X coordinate (`[0.0, 1.0]` proportional or raw pixel).
    pub start_x: f64,
    /// Start Y coordinate (`[0.0, 1.0]` proportional or raw pixel).
    pub start_y: f64,
    /// End X coordinate (`[0.0, 1.0]` proportional or raw pixel).
    pub end_x: f64,
    /// End Y coordinate (`[0.0, 1.0]` proportional or raw pixel).
    pub end_y: f64,
    /// Start ASS alpha (`0` = opaque, `255` = transparent).
    pub fade_start: u8,
    /// End ASS alpha (`0` = opaque, `255` = transparent).
    pub fade_end: u8,
    /// Y-axis 3D rotation (`\fry`).
    pub fr_y: i32,
    /// Z-axis rotation (`\frz`).
    pub fr_z: i32,
}

/// Internal arena-backed Mode-7 record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpecialRecord {
    pub(crate) params: SpecialParams,
    pub(crate) font_name: TextSpan,
}

/// Bilibili Guard / membership tier.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GuardLevel {
    /// Level `1` (`总督`, Governor — 19,998 CNY).
    Governor,
    /// Level `2` (`提督`, Admiral — 1,998 CNY).
    Admiral,
    /// Level `3` (`舰长`, Captain — 198 CNY).
    Captain,
    /// Unrecognized or custom membership tier.
    Other(u32),
}

impl GuardLevel {
    /// Parse a Bilibili guard level integer (`1`, `2`, `3`, ...).
    pub fn from_level(level: u32) -> Self {
        match level {
            1 => Self::Governor,
            2 => Self::Admiral,
            3 => Self::Captain,
            other => Self::Other(other),
        }
    }

    /// Numeric level attribute for XML export.
    pub fn to_level_num(self) -> u32 {
        match self {
            Self::Governor => 1,
            Self::Admiral => 2,
            Self::Captain => 3,
            Self::Other(n) => n,
        }
    }

    /// Default price in milli-yuan (`1000` = 1 CNY) when `price` is omitted on `<guard>`.
    pub fn default_price_milli(self) -> i64 {
        match self {
            Self::Governor => 19_998_000,
            Self::Admiral => 1_998_000,
            Self::Captain => 198_000,
            Self::Other(_) => 18_000,
        }
    }

    /// Default display name when `giftname` is omitted on `<guard>`.
    pub fn default_title(self) -> &'static str {
        match self {
            Self::Governor => "总督",
            Self::Admiral => "提督",
            Self::Captain | Self::Other(_) => "舰长",
        }
    }
}

/// SuperChat (`<sc>`) paid highlighted message metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SuperChat {
    /// Price in milli-yuan (`1000` = 1 CNY).
    pub price_milli: i64,
    /// Display duration in milliseconds.
    pub duration_ms: i64,
}

/// Internal arena-backed live gift (`<gift>`) metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GiftRecord {
    pub(crate) name: TextSpan,
    pub(crate) count: u32,
    pub(crate) price_milli: i64,
    pub(crate) duration_ms: i64,
}

/// Internal arena-backed Guard (`<guard>` / `<toast>`) metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GuardRecord {
    pub(crate) name: TextSpan,
    pub(crate) level: GuardLevel,
    pub(crate) count: u32,
    pub(crate) price_milli: i64,
    pub(crate) duration_ms: i64,
}

/// Internal event-specific payload stored on a [`DanmakuRecord`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RecordPayload {
    Normal(NormalMode),
    Special(Box<SpecialRecord>),
    Code,
    Unknown(i32),
    SuperChat(SuperChat),
    Gift(GiftRecord),
    Guard(GuardRecord),
}

/// Internal danmaku or live-room message record inside a [`Pool`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DanmakuRecord {
    pub(crate) time_ms: i64,
    pub(crate) seq: u32,
    pub(crate) fontsize: i32,
    pub(crate) color: u32,
    pub(crate) blocked: BlockReasons,
    pub(crate) has_user: bool,
    pub(crate) user_uid: Option<u64>,
    pub(crate) user_id_raw: TextSpan,
    pub(crate) user_name: TextSpan,
    pub(crate) text: TextSpan,
    pub(crate) payload: RecordPayload,
}

impl DanmakuRecord {
    #[inline]
    pub(crate) fn is_blocked(&self) -> bool {
        !self.blocked.is_empty()
    }

    #[inline]
    pub(crate) fn is_normal(&self) -> bool {
        matches!(self.payload, RecordPayload::Normal(_))
    }

    #[inline]
    pub(crate) fn is_msgbox(&self) -> bool {
        matches!(
            self.payload,
            RecordPayload::SuperChat(_) | RecordPayload::Gift(_) | RecordPayload::Guard(_)
        )
    }
}

/// Sender identifier associated with a danmaku or live-room message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SenderId<'a> {
    /// Numeric 64-bit Bilibili UID.
    Uid(u64),
    /// Non-numeric user ID or CRC32/hash string.
    Raw(&'a str),
}

/// Zero-copy view of a Mode-7 special danmaku's motion parameters and custom font.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpecialRef<'a> {
    /// Motion, timing, rotation, and fade parameters.
    pub params: SpecialParams,
    /// Custom font family name (`""` when unspecified).
    pub font_name: &'a str,
}

/// Zero-copy view of a live gift (`<gift>`) record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GiftRef<'a> {
    /// Gift display name.
    pub name: &'a str,
    /// Gift item count (`>= 1`).
    pub count: u32,
    /// Total or unit-normalized price in milli-yuan (`1000` = 1 CNY; `0` for silver/free gifts).
    pub price_milli: i64,
    /// Card display duration in milliseconds.
    pub duration_ms: i64,
}

/// Zero-copy view of a Guard / membership (`<guard>` / `<toast>`) record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardRef<'a> {
    /// Membership/role display name (e.g. `"舰长"`, `"提督"`, `"总督"`).
    pub name: &'a str,
    /// Parsed guard tier.
    pub level: GuardLevel,
    /// Membership count/months (`>= 1`).
    pub count: u32,
    /// Price in milli-yuan (`1000` = 1 CNY).
    pub price_milli: i64,
    /// Card display duration in milliseconds.
    pub duration_ms: i64,
}

/// Zero-copy view of the event-specific payload on a [`DanmakuRef`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ItemKindRef<'a> {
    /// Standard scrolling or stationary danmaku.
    Normal(NormalMode),
    /// Mode-7 positioned/animated danmaku.
    Special(SpecialRef<'a>),
    /// Mode-8 script/code danmaku.
    Code,
    /// Unrecognized numeric danmaku mode.
    Unknown(i32),
    /// Paid SuperChat card (`<sc>`).
    SuperChat(SuperChat),
    /// Live gift item (`<gift>`).
    Gift(GiftRef<'a>),
    /// Guard / membership card (`<guard>` / `<toast>`).
    Guard(GuardRef<'a>),
}

/// Event-specific payload when inserting a new record into a [`Pool`] via [`Pool::push`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NewItemKind<'a> {
    /// Standard scrolling or stationary danmaku.
    Normal(NormalMode),
    /// Mode-7 positioned/animated danmaku.
    Special {
        /// Motion, timing, rotation, and fade parameters.
        params: SpecialParams,
        /// Optional custom font family name (`""` when unspecified).
        font_name: &'a str,
    },
    /// Mode-8 script/code danmaku.
    Code,
    /// Unrecognized numeric danmaku mode.
    Unknown(i32),
    /// Paid SuperChat card (`<sc>`).
    SuperChat(SuperChat),
    /// Live gift item (`<gift>`).
    Gift {
        /// Gift display name.
        name: &'a str,
        /// Gift item count (`>= 1`).
        count: u32,
        /// Price in milli-yuan (`1000` = 1 CNY).
        price_milli: i64,
        /// Card display duration in milliseconds.
        duration_ms: i64,
    },
    /// Guard / membership card (`<guard>` / `<toast>`).
    Guard {
        /// Membership/role display name.
        name: &'a str,
        /// Guard tier.
        level: GuardLevel,
        /// Membership count/months (`>= 1`).
        count: u32,
        /// Price in milli-yuan (`1000` = 1 CNY).
        price_milli: i64,
        /// Card display duration in milliseconds.
        duration_ms: i64,
    },
}

/// Borrowed descriptor used to append a record into a [`Pool`] via [`Pool::push`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NewItem<'a> {
    /// Offset from segment start in milliseconds (clamped to `0..=MAX_ASS_MS`).
    pub time_ms: i64,
    /// Relative Bilibili font size (`25` = baseline).
    pub fontsize: i32,
    /// 24-bit RGB text color.
    pub color: Rgb,
    /// Initial block reason flags (`BlockReasons::empty()` when active).
    pub blocked: BlockReasons,
    /// Optional sender display name.
    pub user_name: Option<&'a str>,
    /// Optional sender UID or hash string.
    pub sender_id: Option<SenderId<'a>>,
    /// Message body text.
    pub text: &'a str,
    /// Kind-specific event payload.
    pub kind: NewItemKind<'a>,
}

impl<'a> NewItem<'a> {
    /// Construct an active baseline-sized white normal danmaku at `time_ms`.
    #[inline]
    pub const fn normal(time_ms: i64, mode: NormalMode, text: &'a str) -> Self {
        Self {
            time_ms,
            fontsize: BASELINE_FONT_SIZE,
            color: Rgb::WHITE,
            blocked: BlockReasons::empty(),
            user_name: None,
            sender_id: None,
            text,
            kind: NewItemKind::Normal(mode),
        }
    }

    /// Override the relative Bilibili font size (`25` = baseline).
    #[inline]
    pub const fn with_fontsize(mut self, fontsize: i32) -> Self {
        self.fontsize = fontsize;
        self
    }

    /// Override the 24-bit RGB text color.
    #[inline]
    pub const fn with_color(mut self, color: Rgb) -> Self {
        self.color = color;
        self
    }

    /// Set initial [`BlockReasons`].
    #[inline]
    pub const fn with_blocked(mut self, blocked: BlockReasons) -> Self {
        self.blocked = blocked;
        self
    }

    /// Set the sender display name.
    #[inline]
    pub const fn with_user_name(mut self, user_name: &'a str) -> Self {
        self.user_name = Some(user_name);
        self
    }

    /// Set the sender UID or hash identifier.
    #[inline]
    pub const fn with_sender_id(mut self, sender_id: SenderId<'a>) -> Self {
        self.sender_id = Some(sender_id);
        self
    }
}

/// Zero-copy read-only view of a single danmaku or live-room record inside a [`Pool`].
#[derive(Debug, Clone, Copy)]
pub struct DanmakuRef<'a> {
    arena: &'a StringArena,
    record: &'a DanmakuRecord,
}

impl<'a> DanmakuRef<'a> {
    #[inline]
    fn new(arena: &'a StringArena, record: &'a DanmakuRecord) -> Self {
        Self { arena, record }
    }

    /// Timestamp offset from segment start in milliseconds (`>= 0`).
    #[inline]
    pub const fn time_ms(&self) -> i64 {
        self.record.time_ms
    }

    /// Relative Bilibili font size (`25` = normal baseline).
    #[inline]
    pub const fn fontsize(&self) -> i32 {
        self.record.fontsize
    }

    /// 24-bit RGB text color.
    #[inline]
    pub const fn color(&self) -> Rgb {
        Rgb::from_u24(self.record.color)
    }

    /// Diagnostic bitflags indicating why this item was blocked (empty when active).
    #[inline]
    pub const fn blocked(&self) -> BlockReasons {
        self.record.blocked
    }

    /// Return `true` if this item has any non-empty [`BlockReasons`].
    #[inline]
    pub fn is_blocked(&self) -> bool {
        self.record.is_blocked()
    }

    /// Message body text borrowed directly from the pool's arena.
    #[inline]
    pub fn text(&self) -> &'a str {
        self.arena.get(self.record.text)
    }

    /// Optional sender display name borrowed from the pool's arena.
    #[inline]
    pub fn user_name(&self) -> Option<&'a str> {
        if self.record.has_user && !self.record.user_name.is_empty() {
            Some(self.arena.get(self.record.user_name))
        } else {
            None
        }
    }

    /// Optional sender UID or raw hash string.
    #[inline]
    pub fn sender_id(&self) -> Option<SenderId<'a>> {
        if let Some(uid) = self.record.user_uid {
            Some(SenderId::Uid(uid))
        } else if !self.record.user_id_raw.is_empty() {
            Some(SenderId::Raw(self.arena.get(self.record.user_id_raw)))
        } else {
            None
        }
    }

    /// Event-specific payload view.
    #[inline]
    pub fn kind(&self) -> ItemKindRef<'a> {
        match &self.record.payload {
            RecordPayload::Normal(mode) => ItemKindRef::Normal(*mode),
            RecordPayload::Special(sp) => ItemKindRef::Special(SpecialRef {
                params: sp.params,
                font_name: self.arena.get(sp.font_name),
            }),
            RecordPayload::Code => ItemKindRef::Code,
            RecordPayload::Unknown(m) => ItemKindRef::Unknown(*m),
            RecordPayload::SuperChat(sc) => ItemKindRef::SuperChat(*sc),
            RecordPayload::Gift(g) => ItemKindRef::Gift(GiftRef {
                name: self.arena.get(g.name),
                count: g.count,
                price_milli: g.price_milli,
                duration_ms: g.duration_ms,
            }),
            RecordPayload::Guard(gd) => ItemKindRef::Guard(GuardRef {
                name: self.arena.get(gd.name),
                level: gd.level,
                count: gd.count,
                price_milli: gd.price_milli,
                duration_ms: gd.duration_ms,
            }),
        }
    }

    /// Return `true` if this item is one of the four normal modes (`R2L`, `L2R`, `Top`, `Bottom`).
    #[inline]
    pub fn is_normal(&self) -> bool {
        self.record.is_normal()
    }

    /// Return `true` if this item is a Mode-7 special danmaku.
    #[inline]
    pub fn is_special(&self) -> bool {
        matches!(self.record.payload, RecordPayload::Special(_))
    }

    /// Return `true` if this item belongs to the MsgBox (`SuperChat`, `Gift`, `Guard`).
    #[inline]
    pub fn is_msgbox(&self) -> bool {
        self.record.is_msgbox()
    }
}

/// Panic-free mutable handle to a single record inside a [`Pool`].
#[derive(Debug)]
pub struct DanmakuMut<'a> {
    arena: &'a mut StringArena,
    record: &'a mut DanmakuRecord,
    prepared: &'a mut bool,
}

impl<'a> DanmakuMut<'a> {
    /// Borrow this mutable handle as an immutable [`DanmakuRef`].
    #[inline]
    pub fn as_ref(&self) -> DanmakuRef<'_> {
        DanmakuRef::new(self.arena, self.record)
    }

    /// Timestamp offset from segment start in milliseconds (`>= 0`).
    #[inline]
    pub const fn time_ms(&self) -> i64 {
        self.record.time_ms
    }

    /// Relative Bilibili font size (`25` = normal baseline).
    #[inline]
    pub const fn fontsize(&self) -> i32 {
        self.record.fontsize
    }

    /// 24-bit RGB text color.
    #[inline]
    pub const fn color(&self) -> Rgb {
        Rgb::from_u24(self.record.color)
    }

    /// Diagnostic bitflags indicating why this item was blocked.
    #[inline]
    pub const fn blocked(&self) -> BlockReasons {
        self.record.blocked
    }

    /// Return `true` if this item has any non-empty [`BlockReasons`].
    #[inline]
    pub fn is_blocked(&self) -> bool {
        self.record.is_blocked()
    }

    /// Message body text.
    #[inline]
    pub fn text(&self) -> &str {
        self.arena.get(self.record.text)
    }

    /// Optional sender display name.
    #[inline]
    pub fn user_name(&self) -> Option<&str> {
        self.as_ref().user_name()
    }

    /// Optional sender UID or raw hash string.
    #[inline]
    pub fn sender_id(&self) -> Option<SenderId<'_>> {
        self.as_ref().sender_id()
    }

    /// Event-specific payload view.
    #[inline]
    pub fn kind(&self) -> ItemKindRef<'_> {
        self.as_ref().kind()
    }

    /// Update the timestamp in milliseconds (clamped to `0..=MAX_ASS_MS`).
    #[inline]
    pub fn set_time_ms(&mut self, time_ms: i64) {
        let clamped = time_ms.clamp(0, MAX_ASS_MS);
        if self.record.time_ms != clamped {
            self.record.time_ms = clamped;
            *self.prepared = false;
        }
    }

    /// Update the relative Bilibili font size (`25` = baseline).
    #[inline]
    pub fn set_fontsize(&mut self, fontsize: i32) {
        self.record.fontsize = fontsize;
    }

    /// Update the 24-bit RGB color.
    #[inline]
    pub fn set_color(&mut self, color: Rgb) {
        self.record.color = color.as_u32();
    }

    /// Replace the record's [`BlockReasons`].
    #[inline]
    pub fn set_blocked(&mut self, reasons: BlockReasons) {
        self.record.blocked = reasons;
    }

    /// Add one or more [`BlockReasons`] flags to this record.
    #[inline]
    pub fn add_block_reason(&mut self, reason: BlockReasons) {
        self.record.blocked |= reason;
    }

    /// Clear all [`BlockReasons`] flags on this record, making it active.
    #[inline]
    pub fn clear_blocked(&mut self) {
        self.record.blocked = BlockReasons::empty();
    }

    /// Replace the record's message text, interning into the pool's bounded string arena.
    pub fn set_text(&mut self, text: &str) -> Result<()> {
        if self.arena.get(self.record.text) == text {
            return Ok(());
        }
        self.record.text = self.arena.intern(text)?;
        Ok(())
    }

    /// Replace or clear the sender display name, interning into the pool's bounded string arena.
    pub fn set_user_name(&mut self, user_name: Option<&str>) -> Result<()> {
        match user_name {
            Some(u) if !u.is_empty() => {
                if self.record.has_user && self.arena.get(self.record.user_name) == u {
                    return Ok(());
                }
                self.record.user_name = self.arena.intern(u)?;
                self.record.has_user = true;
            }
            _ => {
                self.record.has_user = false;
                self.record.user_name = TextSpan::EMPTY;
            }
        }
        Ok(())
    }

    /// Replace or clear the sender UID or raw hash string.
    pub fn set_sender_id(&mut self, sender_id: Option<SenderId<'_>>) -> Result<()> {
        match sender_id {
            Some(SenderId::Uid(uid)) => {
                self.record.user_uid = Some(uid);
                self.record.user_id_raw = TextSpan::EMPTY;
            }
            Some(SenderId::Raw(raw)) if !raw.is_empty() => {
                self.record.user_id_raw = self.arena.intern(raw)?;
                self.record.user_uid = None;
            }
            _ => {
                self.record.user_uid = None;
                self.record.user_id_raw = TextSpan::EMPTY;
            }
        }
        Ok(())
    }
}

/// Iterator over [`DanmakuRef`] views in a [`Pool`].
#[derive(Debug, Clone)]
pub struct PoolIter<'a> {
    arena: &'a StringArena,
    inner: std::slice::Iter<'a, DanmakuRecord>,
}

impl<'a> Iterator for PoolIter<'a> {
    type Item = DanmakuRef<'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.inner
            .next()
            .map(|rec| DanmakuRef::new(self.arena, rec))
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<'a> DoubleEndedIterator for PoolIter<'a> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner
            .next_back()
            .map(|rec| DanmakuRef::new(self.arena, rec))
    }
}

impl ExactSizeIterator for PoolIter<'_> {}
impl FusedIterator for PoolIter<'_> {}

/// Arena-backed collection of parsed or programmatically constructed danmaku records.
#[derive(Debug, Clone)]
pub struct Pool {
    pub(crate) arena: StringArena,
    pub(crate) items: Vec<DanmakuRecord>,
    max_items: usize,
    next_seq: u32,
    pub(crate) parsed_count: usize,
    pub(crate) skipped_records: usize,
    pub(crate) warnings: Vec<Warning>,
    pub(crate) prepared: bool,
}

impl Default for Pool {
    fn default() -> Self {
        Self::new()
    }
}

impl Pool {
    /// Construct an empty [`Pool`] bounded by [`LimitsConfig::default()`].
    pub fn new() -> Self {
        Self::with_limits(LimitsConfig::default())
    }

    /// Construct an empty [`Pool`] bounded by `limits`.
    pub fn with_limits(limits: LimitsConfig) -> Self {
        Self::with_limits_and_hints(limits, 0, 0)
    }

    /// Construct a [`Pool`] bounded by `limits` with initial item and arena byte capacity hints.
    pub(crate) fn with_limits_and_hints(
        limits: LimitsConfig,
        item_hint: usize,
        arena_hint: usize,
    ) -> Self {
        let mut items = Vec::new();
        let _ = items.try_reserve(item_hint.min(limits.max_items));
        Self {
            arena: StringArena::with_capacity_and_limit(arena_hint, limits.max_arena_bytes),
            items,
            max_items: limits.max_items,
            next_seq: 0,
            parsed_count: 0,
            skipped_records: 0,
            warnings: Vec::new(),
            prepared: false,
        }
    }

    /// Number of records currently stored in the pool.
    #[inline]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Return `true` if no records are stored.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Total UTF-8 bytes currently interned in the pool's string arena.
    #[inline]
    pub fn arena_bytes(&self) -> usize {
        self.arena.len()
    }

    /// Non-fatal diagnostics accumulated while leniently parsing inputs into this pool.
    #[inline]
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// Borrow the record at `index` as a zero-copy [`DanmakuRef`].
    #[inline]
    pub fn get(&self, index: usize) -> Option<DanmakuRef<'_>> {
        self.items
            .get(index)
            .map(|rec| DanmakuRef::new(&self.arena, rec))
    }

    /// Borrow the record at `index` as a panic-free mutable [`DanmakuMut`].
    pub fn get_mut(&mut self, index: usize) -> Option<DanmakuMut<'_>> {
        let record = self.items.get_mut(index)?;
        Some(DanmakuMut {
            arena: &mut self.arena,
            record,
            prepared: &mut self.prepared,
        })
    }

    /// Iterate over all records in insertion/sorted order.
    #[inline]
    pub fn iter(&self) -> PoolIter<'_> {
        PoolIter {
            arena: &self.arena,
            inner: self.items.iter(),
        }
    }

    /// Append a new record into the pool, enforcing `max_items` and `max_arena_bytes` limits.
    pub fn push(&mut self, item: NewItem<'_>) -> Result<()> {
        if self.items.len() >= self.max_items {
            return Err(Error::ResourceLimitExceeded {
                kind: LimitKind::Items,
                limit: self.max_items as u64,
            });
        }

        let text_span = self.arena.intern(item.text)?;
        let (has_user, user_name) = match item.user_name {
            Some(u) if !u.is_empty() => (true, self.arena.intern(u)?),
            _ => (false, TextSpan::EMPTY),
        };
        let (user_uid, user_id_raw) = match item.sender_id {
            Some(SenderId::Uid(uid)) => (Some(uid), TextSpan::EMPTY),
            Some(SenderId::Raw(raw)) if !raw.is_empty() => (None, self.arena.intern(raw)?),
            _ => (None, TextSpan::EMPTY),
        };

        let payload = match item.kind {
            NewItemKind::Normal(mode) => RecordPayload::Normal(mode),
            NewItemKind::Special { params, font_name } => {
                let font_span = self.arena.intern(font_name)?;
                RecordPayload::Special(Box::new(SpecialRecord {
                    params,
                    font_name: font_span,
                }))
            }
            NewItemKind::Code => RecordPayload::Code,
            NewItemKind::Unknown(m) => RecordPayload::Unknown(m),
            NewItemKind::SuperChat(sc) => RecordPayload::SuperChat(sc),
            NewItemKind::Gift {
                name,
                count,
                price_milli,
                duration_ms,
            } => {
                let name_span = self.arena.intern(name)?;
                RecordPayload::Gift(GiftRecord {
                    name: name_span,
                    count: count.max(1),
                    price_milli,
                    duration_ms,
                })
            }
            NewItemKind::Guard {
                name,
                level,
                count,
                price_milli,
                duration_ms,
            } => {
                let name_span = self.arena.intern(name)?;
                RecordPayload::Guard(GuardRecord {
                    name: name_span,
                    level,
                    count: count.max(1),
                    price_milli,
                    duration_ms,
                })
            }
        };

        self.push_record(DanmakuRecord {
            time_ms: item.time_ms.clamp(0, MAX_ASS_MS),
            seq: 0,
            fontsize: item.fontsize,
            color: item.color.as_u32(),
            blocked: item.blocked,
            has_user,
            user_uid,
            user_id_raw,
            user_name,
            text: text_span,
            payload,
        })
    }

    /// Retain only the records satisfying `f`, preserving relative order.
    pub fn retain(&mut self, mut f: impl FnMut(DanmakuRef<'_>) -> bool) {
        let before = self.items.len();
        let arena = &self.arena;
        self.items.retain(|rec| f(DanmakuRef::new(arena, rec)));
        let removed = before.saturating_sub(self.items.len());
        if removed > 0 {
            self.parsed_count = self.parsed_count.saturating_sub(removed);
            self.prepared = false;
        }
    }

    /// Visit every record mutably in place.
    pub fn for_each_mut(&mut self, mut f: impl FnMut(DanmakuMut<'_>)) {
        for record in &mut self.items {
            f(DanmakuMut {
                arena: &mut self.arena,
                record,
                prepared: &mut self.prepared,
            });
        }
    }

    /// Fallibly visit every record mutably in place, stopping on the first error.
    pub fn try_for_each_mut<E>(
        &mut self,
        mut f: impl FnMut(DanmakuMut<'_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        for record in &mut self.items {
            f(DanmakuMut {
                arena: &mut self.arena,
                record,
                prepared: &mut self.prepared,
            })?;
        }
        Ok(())
    }

    /// Internal fast-path record append enforcing `max_items` and assigning monotonic `seq`.
    #[inline]
    pub(crate) fn push_record(&mut self, mut record: DanmakuRecord) -> Result<()> {
        if self.items.len() >= self.max_items {
            return Err(Error::ResourceLimitExceeded {
                kind: LimitKind::Items,
                limit: self.max_items as u64,
            });
        }
        record.seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.items.push(record);
        self.parsed_count = self.parsed_count.saturating_add(1);
        self.prepared = false;
        Ok(())
    }

    /// Record skipped malformed records during lenient parsing.
    pub(crate) fn record_skipped(&mut self, format: InputFormat, count: usize) {
        if count > 0 {
            self.skipped_records = self.skipped_records.saturating_add(count);
            self.warnings
                .push(Warning::SkippedMalformedRecords { format, count });
        }
    }

    /// Append a non-fatal parse warning.
    pub(crate) fn push_warning(&mut self, warning: Warning) {
        self.warnings.push(warning);
    }
}

impl<'a> IntoIterator for &'a Pool {
    type Item = DanmakuRef<'a>;
    type IntoIter = PoolIter<'a>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Built-in `[V4+ Styles]` style identifier for an [`AssEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AssStyle {
    R2L,
    L2R,
    Top,
    Bottom,
    Special,
    Msg,
    Stat,
}

impl AssStyle {
    /// Exact style name written into ASS `[V4+ Styles]` and `Dialogue:` lines.
    #[inline]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::R2L => "R2L",
            Self::L2R => "L2R",
            Self::Top => "TOP",
            Self::Bottom => "BTM",
            Self::Special => "SP",
            Self::Msg => "MSG",
            Self::Stat => "danmakuFactory_stat",
        }
    }
}

/// ASS coordinate positioning / movement directive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AssMotion {
    Pos {
        x: i32,
        y: i32,
    },
    Move {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    },
    MoveTimed {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        t1_ms: i64,
        t2_ms: i64,
    },
}

/// Payload of a laid-out ASS subtitle event.
#[derive(Debug, Clone)]
pub(crate) enum AssEventBody {
    Normal {
        motion: AssMotion,
        font_size_override: Option<i32>,
        apply_blur: bool,
        user_name: Option<TextSpan>,
        color_rgb: u32,
        force_color_tag: bool,
        text: TextSpan,
    },
    Special {
        motion: AssMotion,
        font_size_override: Option<i32>,
        color_rgb: Option<u32>,
        fr_y: i32,
        fr_z: i32,
        fade: Option<(u8, u8, i64, i64)>,
        font_name: TextSpan,
        text: TextSpan,
    },
    Raw(String),
}

/// Single laid-out ASS `[Events]` entry (`Dialogue:` or `Comment:`).
#[derive(Debug, Clone)]
pub(crate) struct AssEvent {
    pub(crate) is_comment: bool,
    pub(crate) layer: u8,
    pub(crate) start_ms: i64,
    pub(crate) end_ms: i64,
    pub(crate) style: AssStyle,
    pub(crate) body: AssEventBody,
}

/// Summary statistics returned by a conversion run.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ConvertStats {
    /// Total valid records parsed across all inputs (before same-centisecond gift merging).
    pub total_parsed: usize,
    /// Malformed records skipped during lenient parsing.
    pub skipped_records: usize,
    /// Active (unblocked) normal + Mode-7 special danmaku.
    pub active_danmaku: usize,
    /// Normal + Mode-7 special danmaku marked blocked (by filter, blacklist, repeat, density, or source).
    pub blocked_danmaku: usize,
    /// MsgBox items (`SuperChat`, `Gift` after combo merge, `Guard`) rendered or emitted.
    pub msgbox_rendered: usize,
    /// MsgBox items skipped (e.g. `show_msgbox == false`, blocked, below `gift_min_price`, or JSON output).
    pub msgbox_filtered: usize,
    /// Total records or ASS `Dialogue:` / `Comment:` lines written.
    pub emitted_records: usize,
}

/// Complete outcome of a conversion run, pairing [`ConvertStats`] with non-fatal [`Warning`]s.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConvertReport {
    /// Summary conversion counters.
    pub stats: ConvertStats,
    /// Non-fatal diagnostics collected while parsing inputs.
    pub warnings: Vec<Warning>,
}

/// Internal laid-out ASS document plan ready for streaming serialization.
#[derive(Debug, Clone, Default)]
pub(crate) struct LayoutPlan {
    pub(crate) events: Vec<AssEvent>,
    pub(crate) include_stat_style: bool,
    pub(crate) stats: ConvertStats,
}

/// Laid-out ASS subtitle plan borrowing arena text spans and diagnostics from a [`Pool`].
#[derive(Debug)]
pub struct AssPlan<'a> {
    pub(crate) arena: &'a StringArena,
    pub(crate) warnings: &'a [Warning],
    pub(crate) inner: LayoutPlan,
}

impl<'a> AssPlan<'a> {
    /// Summary statistics computed during filtering and ASS layout.
    #[inline]
    pub const fn stats(&self) -> &ConvertStats {
        &self.inner.stats
    }

    /// Number of ASS `Dialogue:` and `Comment:` lines in this plan.
    #[inline]
    pub fn event_count(&self) -> usize {
        self.inner.events.len()
    }
}
