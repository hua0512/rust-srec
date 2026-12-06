//! RFC 8216 / RFC 8216bis HLS (M3U8) playlist parser and data model.
//!
//! Single-pass, O(n), panic-free parser covering master (multivariant) and
//! media playlists with native [`jiff::Timestamp`] support for
//! `EXT-X-PROGRAM-DATE-TIME` and `EXT-X-DATERANGE`.
//!
//! Designed to be more tolerant of real-world CDN/origin quirks than strict
//! grammar-only parsers:
//! - Strips UTF-8 BOM, ignores leading blank lines, handles CRLF and missing
//!   trailing newlines, and degrades non-UTF-8 titles lossily.
//! - Parses `#EXT-X-KEY:METHOD=NONE`, preserves all `#EXT-X-KEY` tags on a
//!   segment in [`MediaSegment::keys`], and keeps the usable `identity` key in
//!   [`MediaSegment::key`] even when DRM keys (FairPlay/Widevine) accompany it.
//! - Attaches `#EXT-X-MAP` before the first segment directly to that segment.
//! - Preserves multiple `#EXT-X-DATERANGE` tags per segment and trailing
//!   dateranges/unknown tags that appear after the final segment.
//! - Accepts empty quoted attribute values (`""`), spaces around `=` and `,`,
//!   trailing commas, quoted numeric/resolution/method attributes, commas
//!   inside `#EXTINF` titles, compact ISO-8601 offsets (`+0800`), and
//!   offset-less timestamps (as UTC).

use std::collections::BTreeMap;
use std::fmt;

use jiff::Timestamp;
use jiff::fmt::temporal::DateTimeParser;
use jiff::tz::Offset;
use media_types::Resolution;

/// Error returned when an HLS playlist cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaylistParseError {
    #[error("missing #EXTM3U header")]
    MissingHeader,
    #[error("expected {expected} playlist, got {actual}")]
    UnexpectedPlaylistType {
        expected: &'static str,
        actual: &'static str,
    },
    #[error("invalid {tag} tag: {reason}")]
    InvalidTag { tag: &'static str, reason: String },
}

/// Either a master (multivariant) or a media HLS playlist.
#[derive(Debug, Clone, PartialEq)]
pub enum Playlist {
    MasterPlaylist(MasterPlaylist),
    MediaPlaylist(MediaPlaylist),
}

/// An attribute value from an RFC 8216 §4.2 attribute list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotedOrUnquoted {
    Quoted(String),
    Unquoted(String),
}

impl QuotedOrUnquoted {
    #[inline]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Quoted(value) | Self::Unquoted(value) => value.as_str(),
        }
    }

    #[inline]
    pub fn as_quoted(&self) -> Option<&str> {
        match self {
            Self::Quoted(value) => Some(value.as_str()),
            Self::Unquoted(_) => None,
        }
    }

    #[inline]
    pub fn as_unquoted(&self) -> Option<&str> {
        match self {
            Self::Unquoted(value) => Some(value.as_str()),
            Self::Quoted(_) => None,
        }
    }
}

impl fmt::Display for QuotedOrUnquoted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Quoted(value) => write!(f, "\"{value}\""),
            Self::Unquoted(value) => f.write_str(value),
        }
    }
}

/// An unrecognized `#EXT-...` tag preserved verbatim for platform extensions
/// such as `#EXT-X-BIGO-WEB-PROTECTION`, `#EXT-X-CUE-OUT`, or `#EXT-SCTE35`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtTag {
    /// Tag name after `#EXT-` and before any `:`.
    pub tag: String,
    /// Raw value after `:`, if present.
    pub rest: Option<String>,
}

impl fmt::Display for ExtTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#EXT-{}", self.tag)?;
        if let Some(rest) = &self.rest {
            write!(f, ":{rest}")?;
        }
        Ok(())
    }
}

/// RFC 8216 §4.3.5.2 `#EXT-X-START` tag.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Start {
    pub time_offset: f64,
    pub precise: bool,
    pub other_attributes: BTreeMap<String, QuotedOrUnquoted>,
}

/// RFC 8216 §4.3.4 Master (Multivariant) Playlist.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MasterPlaylist {
    pub version: Option<usize>,
    pub variants: Vec<VariantStream>,
    pub alternatives: Vec<AlternativeMedia>,
    pub session_data: Vec<SessionData>,
    pub session_keys: Vec<Key>,
    pub start: Option<Start>,
    pub independent_segments: bool,
    pub unknown_tags: Vec<ExtTag>,
}

/// RFC 8216 §4.3.4.2 `HDCP-LEVEL` attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HdcpLevel {
    Type0,
    Type1,
    None,
    Other(String),
}

impl HdcpLevel {
    fn parse(s: &str) -> Self {
        match s {
            "TYPE-0" => Self::Type0,
            "TYPE-1" => Self::Type1,
            "NONE" => Self::None,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// RFC 8216 §4.3.4.2 `CLOSED-CAPTIONS` attribute (`NONE` or quoted group ID).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClosedCaptions {
    None,
    GroupId(String),
    Other(String),
}

/// One `#EXT-X-STREAM-INF` or `#EXT-X-I-FRAME-STREAM-INF` entry.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VariantStream {
    pub is_i_frame: bool,
    pub uri: String,
    pub bandwidth: u64,
    pub average_bandwidth: Option<u64>,
    pub codecs: Option<String>,
    pub resolution: Option<Resolution>,
    pub frame_rate: Option<f64>,
    pub hdcp_level: Option<HdcpLevel>,
    pub audio: Option<String>,
    pub video: Option<String>,
    pub subtitles: Option<String>,
    pub closed_captions: Option<ClosedCaptions>,
    pub other_attributes: BTreeMap<String, QuotedOrUnquoted>,
}

/// RFC 8216 §4.3.4.1 `TYPE` attribute on `#EXT-X-MEDIA`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AlternativeMediaType {
    Audio,
    #[default]
    Video,
    Subtitles,
    ClosedCaptions,
    Other(String),
}

impl AlternativeMediaType {
    fn parse(s: &str) -> Self {
        if s.eq_ignore_ascii_case("AUDIO") {
            Self::Audio
        } else if s.eq_ignore_ascii_case("VIDEO") {
            Self::Video
        } else if s.eq_ignore_ascii_case("SUBTITLES") {
            Self::Subtitles
        } else if s.eq_ignore_ascii_case("CLOSED-CAPTIONS") {
            Self::ClosedCaptions
        } else {
            Self::Other(s.to_owned())
        }
    }
}

/// RFC 8216 §4.3.4.1 `INSTREAM-ID` attribute on closed-caption renditions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstreamId {
    Cc(u8),
    Service(u8),
    Other(String),
}

impl InstreamId {
    fn parse(s: &str) -> Self {
        if let Some(n) = s.strip_prefix("CC").and_then(|v| v.parse::<u8>().ok()) {
            Self::Cc(n)
        } else if let Some(n) = s.strip_prefix("SERVICE").and_then(|v| v.parse::<u8>().ok()) {
            Self::Service(n)
        } else {
            Self::Other(s.to_owned())
        }
    }
}

/// RFC 8216 §4.3.4.1 `#EXT-X-MEDIA` rendition tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlternativeMedia {
    pub media_type: AlternativeMediaType,
    pub uri: Option<String>,
    pub group_id: String,
    pub language: Option<String>,
    pub assoc_language: Option<String>,
    pub name: String,
    pub default: bool,
    pub autoselect: bool,
    pub forced: bool,
    pub instream_id: Option<InstreamId>,
    pub characteristics: Option<String>,
    pub channels: Option<String>,
    pub other_attributes: BTreeMap<String, QuotedOrUnquoted>,
}

/// Payload carried by `#EXT-X-SESSION-DATA` (`VALUE` or `URI`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionDataField {
    Value(String),
    Uri(String),
}

/// RFC 8216 §4.3.4.4 `#EXT-X-SESSION-DATA` tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionData {
    pub data_id: String,
    pub field: SessionDataField,
    pub language: Option<String>,
    pub other_attributes: BTreeMap<String, QuotedOrUnquoted>,
}

/// RFC 8216 §4.3.3.5 `#EXT-X-PLAYLIST-TYPE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaPlaylistType {
    Event,
    Vod,
    Other(String),
}

impl MediaPlaylistType {
    fn parse(s: &str) -> Self {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("EVENT") {
            Self::Event
        } else if trimmed.eq_ignore_ascii_case("VOD") {
            Self::Vod
        } else {
            Self::Other(trimmed.to_owned())
        }
    }
}

/// RFC 8216 §4.3.3 Media Playlist.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaPlaylist {
    pub version: Option<usize>,
    pub target_duration: u64,
    pub media_sequence: u64,
    pub discontinuity_sequence: u64,
    pub end_list: bool,
    pub playlist_type: Option<MediaPlaylistType>,
    pub i_frames_only: bool,
    pub start: Option<Start>,
    pub independent_segments: bool,
    pub segments: Vec<MediaSegment>,
    /// Trailing `#EXT-X-DATERANGE` tags that appear after the final segment
    /// (or in a playlist with no segments).
    pub dateranges: Vec<DateRange>,
    /// Unrecognized `#EXT-...` tags appearing before the first segment or
    /// after the final segment.
    pub unknown_tags: Vec<ExtTag>,
}

/// One media segment entry in a [`MediaPlaylist`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaSegment {
    pub uri: String,
    pub duration: f32,
    pub title: Option<String>,
    pub byte_range: Option<ByteRange>,
    pub discontinuity: bool,
    /// RFC 8216bis `#EXT-X-GAP` tag indicating a missing/placeholder segment.
    pub gap: bool,
    /// RFC 8216bis `#EXT-X-BITRATE` tag (kilobits per second).
    pub bitrate: Option<u64>,
    /// Effective `#EXT-X-KEY` for this segment. When multiple `#EXT-X-KEY`
    /// tags precede a segment (for instance an `identity` AES-128 key paired
    /// with a FairPlay or Widevine DRM key), the `identity` key is preferred.
    pub key: Option<Key>,
    /// Every `#EXT-X-KEY` tag preceding this segment in playlist order.
    pub keys: Vec<Key>,
    pub map: Option<Map>,
    pub program_date_time: Option<Timestamp>,
    pub dateranges: Vec<DateRange>,
    pub unknown_tags: Vec<ExtTag>,
}

impl MediaSegment {
    /// Construct an empty segment (convenience alias for [`Default::default`]).
    #[inline]
    pub fn empty() -> Self {
        Self::default()
    }
}

/// RFC 8216 §4.3.2.2 sub-range specification (`<length>[@<offset>]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub length: u64,
    pub offset: Option<u64>,
}

impl fmt::Display for ByteRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.length)?;
        if let Some(offset) = self.offset {
            write!(f, "@{offset}")?;
        }
        Ok(())
    }
}

/// RFC 8216 §4.3.2.4 `#EXT-X-KEY` encryption method.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum KeyMethod {
    #[default]
    None,
    Aes128,
    SampleAes,
    SampleAesCtr,
    Other(String),
}

impl KeyMethod {
    /// Whether this method signals sample-level encryption compatible with
    /// ISO/IEC 23001-7 Common Encryption (`SAMPLE-AES`, `SAMPLE-AES-CTR`, or
    /// the legacy `SAMPLE-AES-CENC` token).
    #[inline]
    pub fn is_sample_aes_cenc(&self) -> bool {
        match self {
            Self::SampleAes | Self::SampleAesCtr => true,
            Self::Other(name) => name.eq_ignore_ascii_case("SAMPLE-AES-CENC"),
            Self::None | Self::Aes128 => false,
        }
    }
}

impl fmt::Display for KeyMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("NONE"),
            Self::Aes128 => f.write_str("AES-128"),
            Self::SampleAes => f.write_str("SAMPLE-AES"),
            Self::SampleAesCtr => f.write_str("SAMPLE-AES-CTR"),
            Self::Other(other) => f.write_str(other),
        }
    }
}

/// RFC 8216 §4.3.2.4 `#EXT-X-KEY` tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Key {
    pub method: KeyMethod,
    pub uri: Option<String>,
    pub iv: Option<String>,
    pub keyformat: Option<String>,
    pub keyformatversions: Option<String>,
    /// Optional `KEYID` attribute (e.g. `0x10111213...`), used by Widevine,
    /// PlayReady, and CENC HLS playlists.
    pub keyid: Option<String>,
}

impl Key {
    /// Whether this key uses the default HLS `identity` key format (omitted or
    /// explicitly `"identity"`, RFC 8216 §4.3.2.4).
    #[inline]
    pub fn is_identity_format(&self) -> bool {
        self.keyformat
            .as_deref()
            .is_none_or(|fmt| fmt.eq_ignore_ascii_case("identity"))
    }
}

/// RFC 8216 §4.3.2.5 `#EXT-X-MAP` media initialization section tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Map {
    pub uri: String,
    pub byte_range: Option<ByteRange>,
    pub other_attributes: BTreeMap<String, QuotedOrUnquoted>,
}

/// RFC 8216 §4.3.2.7 `#EXT-X-DATERANGE` tag.
#[derive(Debug, Clone, PartialEq)]
pub struct DateRange {
    pub id: String,
    pub class: Option<String>,
    pub start_date: Timestamp,
    pub end_date: Option<Timestamp>,
    pub duration: Option<f64>,
    pub planned_duration: Option<f64>,
    pub end_on_next: bool,
    pub x_prefixed: BTreeMap<String, QuotedOrUnquoted>,
    pub other_attributes: BTreeMap<String, QuotedOrUnquoted>,
}

/// Returns `true` when `input` starts with an `#EXTM3U` header and classifies
/// as a master (multivariant) playlist rather than a media playlist.
pub fn is_master_playlist(input: &[u8]) -> bool {
    let text = String::from_utf8_lossy(input);
    let Some((_first, rest)) = strip_header(&text) else {
        return false;
    };
    classify_as_master(rest)
}

/// Parse an HLS playlist (either master or media) from raw bytes.
pub fn parse_playlist(input: &[u8]) -> Result<Playlist, PlaylistParseError> {
    let text = String::from_utf8_lossy(input);
    let (_first, rest) = strip_header(&text).ok_or(PlaylistParseError::MissingHeader)?;

    if classify_as_master(rest) {
        parse_master_lines(rest.lines()).map(Playlist::MasterPlaylist)
    } else {
        parse_media_lines(rest.lines()).map(Playlist::MediaPlaylist)
    }
}

/// Parse an HLS media playlist from raw bytes, rejecting master playlists.
pub fn parse_media_playlist(input: &[u8]) -> Result<MediaPlaylist, PlaylistParseError> {
    match parse_playlist(input)? {
        Playlist::MediaPlaylist(playlist) => Ok(playlist),
        Playlist::MasterPlaylist(_) => Err(PlaylistParseError::UnexpectedPlaylistType {
            expected: "media",
            actual: "master",
        }),
    }
}

/// Parse an HLS master playlist from raw bytes, rejecting media playlists.
pub fn parse_master_playlist(input: &[u8]) -> Result<MasterPlaylist, PlaylistParseError> {
    match parse_playlist(input)? {
        Playlist::MasterPlaylist(playlist) => Ok(playlist),
        Playlist::MediaPlaylist(_) => Err(PlaylistParseError::UnexpectedPlaylistType {
            expected: "master",
            actual: "media",
        }),
    }
}

/// Strip an optional UTF-8 BOM and leading blank lines, then verify the first
/// non-empty line is `#EXTM3U` (optionally followed by whitespace/M3U header
/// attributes). Returns the header line and the remaining slice after its
/// newline.
fn strip_header(text: &str) -> Option<(&str, &str)> {
    let mut s = text.strip_prefix('\u{feff}').unwrap_or(text);
    loop {
        let (line, rest) = match s.split_once('\n') {
            Some((l, r)) => (l, r),
            None => (s, ""),
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if rest.is_empty() {
                return None;
            }
            s = rest;
            continue;
        }
        let is_extm3u = trimmed == "#EXTM3U"
            || trimmed
                .strip_prefix("#EXTM3U")
                .is_some_and(|after| after.starts_with([' ', '\t']));
        return is_extm3u.then_some((trimmed, rest));
    }
}

fn classify_as_master(rest: &str) -> bool {
    let mut has_master_metadata = false;
    let mut has_media_tag = false;

    for raw in rest.lines() {
        let Some((tag, _)) = split_ext_tag(raw.trim()) else {
            continue;
        };
        match tag {
            "X-STREAM-INF" | "X-I-FRAME-STREAM-INF" => return true,
            "X-MEDIA" | "X-SESSION-DATA" | "X-SESSION-KEY" | "X-CONTENT-STEERING" => {
                has_master_metadata = true;
            }
            "INF"
            | "X-TARGETDURATION"
            | "X-MEDIA-SEQUENCE"
            | "X-DISCONTINUITY-SEQUENCE"
            | "X-PLAYLIST-TYPE"
            | "X-ENDLIST"
            | "X-I-FRAMES-ONLY"
            | "X-DISCONTINUITY"
            | "X-GAP"
            | "X-BYTERANGE"
            | "X-KEY"
            | "X-MAP"
            | "X-PROGRAM-DATE-TIME"
            | "X-DATERANGE"
            | "X-BITRATE"
            | "X-PART"
            | "X-PART-INF"
            | "X-SERVER-CONTROL"
            | "X-PRELOAD-HINT"
            | "X-RENDITION-REPORT"
            | "X-SKIP" => {
                has_media_tag = true;
            }
            _ => {}
        }
    }

    has_master_metadata && !has_media_tag
}

fn parse_master_lines<'a>(
    lines: impl Iterator<Item = &'a str>,
) -> Result<MasterPlaylist, PlaylistParseError> {
    let mut playlist = MasterPlaylist::default();
    let mut pending_variant: Option<VariantStream> = None;

    for raw in lines {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(tag_body) = line.strip_prefix("#EXT-") {
            let (tag, rest) = split_tag(tag_body);
            match tag {
                "X-VERSION" => {
                    if let Some(version) = rest.and_then(|v| v.trim().parse::<usize>().ok()) {
                        playlist.version = Some(version);
                    }
                }
                "X-INDEPENDENT-SEGMENTS" => {
                    playlist.independent_segments = true;
                }
                "X-START" => {
                    if let Some(start) = rest.and_then(parse_start) {
                        playlist.start = Some(start);
                    }
                }
                "X-STREAM-INF" => {
                    let attrs = parse_attributes(rest.unwrap_or_default());
                    pending_variant = Some(build_variant(attrs, false));
                }
                "X-I-FRAME-STREAM-INF" => {
                    let attrs = parse_attributes(rest.unwrap_or_default());
                    let variant = build_variant(attrs, true);
                    if !variant.uri.is_empty() {
                        playlist.variants.push(variant);
                    }
                }
                "X-MEDIA" => {
                    if let Some(media) = rest.and_then(parse_alternative_media) {
                        playlist.alternatives.push(media);
                    }
                }
                "X-SESSION-DATA" => {
                    if let Some(data) = rest.and_then(parse_session_data) {
                        playlist.session_data.push(data);
                    }
                }
                "X-SESSION-KEY" => {
                    if let Some(key) = rest.and_then(parse_key) {
                        playlist.session_keys.push(key);
                    }
                }
                "X-CONTENT-STEERING" => {}
                _ => {
                    playlist.unknown_tags.push(ExtTag {
                        tag: tag.to_owned(),
                        rest: rest.map(str::to_owned),
                    });
                }
            }
            continue;
        }

        if line.starts_with('#') {
            continue;
        }

        if let Some(mut variant) = pending_variant.take() {
            variant.uri = line.to_owned();
            playlist.variants.push(variant);
        }
    }

    Ok(playlist)
}

fn build_variant(attrs: Vec<(String, QuotedOrUnquoted)>, is_i_frame: bool) -> VariantStream {
    let mut variant = VariantStream {
        is_i_frame,
        ..VariantStream::default()
    };

    for (key, value) in attrs {
        if key.eq_ignore_ascii_case("BANDWIDTH") {
            variant.bandwidth = parse_u64_lenient(value.as_str()).unwrap_or(0);
        } else if key.eq_ignore_ascii_case("AVERAGE-BANDWIDTH") {
            variant.average_bandwidth = parse_u64_lenient(value.as_str());
        } else if key.eq_ignore_ascii_case("CODECS") {
            variant.codecs = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("RESOLUTION") {
            variant.resolution = parse_resolution(value.as_str());
        } else if key.eq_ignore_ascii_case("FRAME-RATE") {
            variant.frame_rate = value
                .as_str()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0);
        } else if key.eq_ignore_ascii_case("HDCP-LEVEL") {
            variant.hdcp_level = Some(HdcpLevel::parse(value.as_str()));
        } else if key.eq_ignore_ascii_case("AUDIO") {
            variant.audio = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("VIDEO") {
            variant.video = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("SUBTITLES") {
            variant.subtitles = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("CLOSED-CAPTIONS") {
            variant.closed_captions = Some(match value {
                QuotedOrUnquoted::Unquoted(s) if s.eq_ignore_ascii_case("NONE") => {
                    ClosedCaptions::None
                }
                QuotedOrUnquoted::Quoted(s) => ClosedCaptions::GroupId(s),
                QuotedOrUnquoted::Unquoted(s) => ClosedCaptions::Other(s),
            });
        } else if is_i_frame && key.eq_ignore_ascii_case("URI") {
            variant.uri = value.as_str().to_owned();
        } else {
            variant.other_attributes.insert(key, value);
        }
    }

    variant
}

fn parse_alternative_media(rest: &str) -> Option<AlternativeMedia> {
    let attrs = parse_attributes(rest);
    let mut media_type = None;
    let mut uri = None;
    let mut group_id = None;
    let mut language = None;
    let mut assoc_language = None;
    let mut name = None;
    let mut default = false;
    let mut autoselect = false;
    let mut forced = false;
    let mut instream_id = None;
    let mut characteristics = None;
    let mut channels = None;
    let mut other_attributes = BTreeMap::new();

    for (key, value) in attrs {
        if key.eq_ignore_ascii_case("TYPE") {
            media_type = Some(AlternativeMediaType::parse(value.as_str()));
        } else if key.eq_ignore_ascii_case("URI") {
            uri = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("GROUP-ID") {
            group_id = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("LANGUAGE") {
            language = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("ASSOC-LANGUAGE") {
            assoc_language = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("NAME") {
            name = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("DEFAULT") {
            default = parse_yes_no(value.as_str());
        } else if key.eq_ignore_ascii_case("AUTOSELECT") {
            autoselect = parse_yes_no(value.as_str());
        } else if key.eq_ignore_ascii_case("FORCED") {
            forced = parse_yes_no(value.as_str());
        } else if key.eq_ignore_ascii_case("INSTREAM-ID") {
            instream_id = Some(InstreamId::parse(value.as_str()));
        } else if key.eq_ignore_ascii_case("CHARACTERISTICS") {
            characteristics = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("CHANNELS") {
            channels = Some(value.as_str().to_owned());
        } else {
            other_attributes.insert(key, value);
        }
    }

    Some(AlternativeMedia {
        media_type: media_type?,
        uri,
        group_id: group_id?,
        language,
        assoc_language,
        name: name?,
        default,
        autoselect,
        forced,
        instream_id,
        characteristics,
        channels,
        other_attributes,
    })
}

fn parse_session_data(rest: &str) -> Option<SessionData> {
    let attrs = parse_attributes(rest);
    let mut data_id = None;
    let mut value_attr = None;
    let mut uri_attr = None;
    let mut language = None;
    let mut other_attributes = BTreeMap::new();

    for (key, value) in attrs {
        if key.eq_ignore_ascii_case("DATA-ID") {
            data_id = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("VALUE") {
            value_attr = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("URI") {
            uri_attr = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("LANGUAGE") {
            language = Some(value.as_str().to_owned());
        } else {
            other_attributes.insert(key, value);
        }
    }

    let field = match (value_attr, uri_attr) {
        (Some(v), None) => SessionDataField::Value(v),
        (None, Some(u)) => SessionDataField::Uri(u),
        _ => return None,
    };

    Some(SessionData {
        data_id: data_id?,
        field,
        language,
        other_attributes,
    })
}

fn parse_start(rest: &str) -> Option<Start> {
    let attrs = parse_attributes(rest);
    let mut time_offset = None;
    let mut precise = false;
    let mut other_attributes = BTreeMap::new();

    for (key, value) in attrs {
        if key.eq_ignore_ascii_case("TIME-OFFSET") {
            time_offset = value
                .as_str()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite());
        } else if key.eq_ignore_ascii_case("PRECISE") {
            precise = parse_yes_no(value.as_str());
        } else {
            other_attributes.insert(key, value);
        }
    }

    Some(Start {
        time_offset: time_offset?,
        precise,
        other_attributes,
    })
}

fn parse_media_lines<'a>(
    lines: impl Iterator<Item = &'a str>,
) -> Result<MediaPlaylist, PlaylistParseError> {
    let mut playlist = MediaPlaylist::default();
    let mut pending = MediaSegment::default();
    let mut in_segment = false;

    for raw in lines {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        if let Some((tag, rest)) = split_ext_tag(line) {
            match tag {
                "INF" => {
                    let Some(rest) = rest else {
                        return Err(PlaylistParseError::InvalidTag {
                            tag: "EXTINF",
                            reason: "missing ':' separator".to_owned(),
                        });
                    };
                    let (duration, title) = parse_extinf(rest)?;
                    if in_segment {
                        // Drop per-segment attributes attached to a previous `#EXTINF`
                        // that had no URI line before this new `#EXTINF`.
                        pending.byte_range = None;
                        pending.gap = false;
                        pending.discontinuity = false;
                        pending.program_date_time = None;
                    }
                    pending.duration = duration;
                    pending.title = title;
                    in_segment = true;
                }
                "X-VERSION" => {
                    if let Some(version) = rest.and_then(|v| v.trim().parse::<usize>().ok()) {
                        playlist.version = Some(version);
                    }
                }
                "X-TARGETDURATION" => {
                    if let Some(duration) = rest.and_then(parse_target_duration) {
                        playlist.target_duration = duration;
                    }
                }
                "X-MEDIA-SEQUENCE" => {
                    if let Some(seq) = rest.and_then(|v| v.trim().parse::<u64>().ok()) {
                        playlist.media_sequence = seq;
                    }
                }
                "X-DISCONTINUITY-SEQUENCE" => {
                    if let Some(seq) = rest.and_then(|v| v.trim().parse::<u64>().ok()) {
                        playlist.discontinuity_sequence = seq;
                    }
                }
                "X-PLAYLIST-TYPE" => {
                    if let Some(pt) = rest.map(MediaPlaylistType::parse) {
                        playlist.playlist_type = Some(pt);
                    }
                }
                "X-I-FRAMES-ONLY" => {
                    playlist.i_frames_only = true;
                }
                "X-INDEPENDENT-SEGMENTS" => {
                    playlist.independent_segments = true;
                }
                "X-START" => {
                    if let Some(start) = rest.and_then(parse_start) {
                        playlist.start = Some(start);
                    }
                }
                "X-ENDLIST" => {
                    playlist.end_list = true;
                }
                "X-DISCONTINUITY" => {
                    pending.discontinuity = true;
                }
                "X-GAP" => {
                    pending.gap = true;
                }
                "X-BITRATE" => {
                    if let Some(bitrate) = rest.and_then(|v| v.trim().parse::<u64>().ok()) {
                        pending.bitrate = Some(bitrate);
                    }
                }
                "X-BYTERANGE" => {
                    if let Some(range) = rest.and_then(parse_byte_range) {
                        pending.byte_range = Some(range);
                    }
                }
                "X-KEY" => {
                    if let Some(key) = rest.and_then(parse_key) {
                        // RFC 8216 §4.3.2.4 allows multiple EXT-X-KEY tags with
                        // different KEYFORMATs on one segment. `METHOD=NONE`
                        // clears any active key at that position, while an
                        // active `identity` key survives a non-identity DRM
                        // sidecar key on the same segment. Every tag is also
                        // recorded in `pending.keys` in playlist order.
                        let replace_effective = key.method == KeyMethod::None
                            || key.is_identity_format()
                            || pending.key.as_ref().is_none_or(|existing| {
                                existing.method == KeyMethod::None || !existing.is_identity_format()
                            });
                        if replace_effective {
                            pending.key = Some(key.clone());
                        }
                        pending.keys.push(key);
                    }
                }
                "X-MAP" => {
                    if let Some(map) = rest.and_then(parse_map) {
                        pending.map = Some(map);
                    }
                }
                "X-PROGRAM-DATE-TIME" => {
                    if let Some(ts) = rest.and_then(parse_timestamp) {
                        pending.program_date_time = Some(ts);
                    }
                }
                "X-DATERANGE" => {
                    if let Some(dr) = rest.and_then(parse_daterange) {
                        pending.dateranges.push(dr);
                    }
                }
                "X-ALLOW-CACHE" | "X-SERVER-CONTROL" | "X-PART-INF" | "X-PART"
                | "X-PRELOAD-HINT" | "X-RENDITION-REPORT" | "X-SKIP" => {}
                _ => {
                    let ext = ExtTag {
                        tag: tag.to_owned(),
                        rest: rest.map(str::to_owned),
                    };
                    if playlist.segments.is_empty() && !in_segment {
                        playlist.unknown_tags.push(ext);
                    } else {
                        pending.unknown_tags.push(ext);
                    }
                }
            }
            continue;
        }

        if line.starts_with('#') {
            continue;
        }

        if in_segment {
            pending.uri = line.to_owned();
            playlist.segments.push(std::mem::take(&mut pending));
            in_segment = false;
        }
    }

    // Preserve trailing dateranges and unknown tags that appeared after the
    // final segment (or in a segment-less playlist).
    if !pending.dateranges.is_empty() {
        playlist.dateranges.extend(pending.dateranges);
    }
    if !pending.unknown_tags.is_empty() {
        playlist.unknown_tags.extend(pending.unknown_tags);
    }

    Ok(playlist)
}

fn split_ext_tag(line: &str) -> Option<(&str, Option<&str>)> {
    let after_ext = line.strip_prefix("#EXT")?;
    if let Some(after_dash) = after_ext.strip_prefix('-') {
        return Some(split_tag(after_dash));
    }
    // `#EXTINF:...` has no `-` after `#EXT`. Tolerate whitespace before `:` and
    // still recognize malformed `#EXTINF` lines without `:` so the caller can
    // report `InvalidTag` instead of silently skipping them.
    if let Some(after_inf) = after_ext.strip_prefix("INF")
        && (after_inf.is_empty() || after_inf.starts_with([':', ' ', '\t']))
    {
        return Some(("INF", after_inf.trim_start().strip_prefix(':')));
    }
    None
}

fn split_tag(tag_body: &str) -> (&str, Option<&str>) {
    match tag_body.split_once(':') {
        Some((tag, rest)) => (tag.trim(), Some(rest)),
        None => (tag_body.trim(), None),
    }
}

fn parse_yes_no(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case("YES")
}

fn parse_extinf(rest: &str) -> Result<(f32, Option<String>), PlaylistParseError> {
    let (dur_part, title_part) = match rest.split_once(',') {
        Some((dur, title)) => (dur.trim(), Some(title)),
        None => (rest.trim(), None),
    };
    let duration = dur_part
        .parse::<f32>()
        .ok()
        .filter(|d| d.is_finite())
        .map(|d| d.max(0.0))
        .ok_or_else(|| PlaylistParseError::InvalidTag {
            tag: "EXTINF",
            reason: format!("invalid duration '{dur_part}'"),
        })?;
    let title = title_part.and_then(|t| (!t.is_empty()).then(|| t.to_owned()));
    Ok((duration, title))
}

fn parse_target_duration(rest: &str) -> Option<u64> {
    let s = rest.trim();
    if let Ok(n) = s.parse::<u64>() {
        return Some(n);
    }
    let f = s.parse::<f64>().ok()?;
    if f.is_finite() && f >= 0.0 {
        Some(f.ceil() as u64)
    } else {
        None
    }
}

fn parse_u64_lenient(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Ok(n) = s.parse::<u64>() {
        return Some(n);
    }
    let f = s.parse::<f64>().ok()?;
    if f.is_finite() && f >= 0.0 {
        Some(f as u64)
    } else {
        None
    }
}

fn parse_resolution(s: &str) -> Option<Resolution> {
    let (w, h) = s.trim().split_once(['x', 'X'])?;
    Some(Resolution::new(
        w.trim().parse().ok()?,
        h.trim().parse().ok()?,
    ))
}

fn parse_byte_range(s: &str) -> Option<ByteRange> {
    let trimmed = s.trim();
    let (len_str, offset_str) = match trimmed.split_once('@') {
        Some((l, o)) => (l.trim(), Some(o.trim())),
        None => (trimmed, None),
    };
    let length = len_str.parse::<u64>().ok()?;
    let offset = match offset_str {
        Some(o) if !o.is_empty() => Some(o.parse::<u64>().ok()?),
        _ => None,
    };
    Some(ByteRange { length, offset })
}

fn parse_key(rest: &str) -> Option<Key> {
    let attrs = parse_attributes(rest);
    let mut method: Option<KeyMethod> = None;
    let mut uri = None;
    let mut iv = None;
    let mut keyformat = None;
    let mut keyformatversions = None;
    let mut keyid = None;

    for (key, value) in attrs {
        if key.eq_ignore_ascii_case("METHOD") {
            let v = value.as_str();
            method = Some(if v.eq_ignore_ascii_case("NONE") {
                KeyMethod::None
            } else if v.eq_ignore_ascii_case("AES-128") {
                KeyMethod::Aes128
            } else if v.eq_ignore_ascii_case("SAMPLE-AES") {
                KeyMethod::SampleAes
            } else if v.eq_ignore_ascii_case("SAMPLE-AES-CTR") {
                KeyMethod::SampleAesCtr
            } else {
                KeyMethod::Other(v.to_owned())
            });
        } else if key.eq_ignore_ascii_case("URI") {
            uri = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("IV") {
            iv = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("KEYFORMAT") {
            keyformat = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("KEYFORMATVERSIONS") {
            keyformatversions = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("KEYID") {
            keyid = Some(value.as_str().to_owned());
        }
    }

    Some(Key {
        method: method?,
        uri,
        iv,
        keyformat,
        keyformatversions,
        keyid,
    })
}

fn parse_map(rest: &str) -> Option<Map> {
    let attrs = parse_attributes(rest);
    let mut uri = None;
    let mut byte_range = None;
    let mut other_attributes = BTreeMap::new();

    for (key, value) in attrs {
        if key.eq_ignore_ascii_case("URI") {
            uri = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("BYTERANGE") {
            byte_range = parse_byte_range(value.as_str());
        } else {
            other_attributes.insert(key, value);
        }
    }

    Some(Map {
        uri: uri?,
        byte_range,
        other_attributes,
    })
}

fn parse_timestamp(rest: &str) -> Option<Timestamp> {
    let trimmed = rest.trim();
    let parser = DateTimeParser::new();
    parser.parse_timestamp(trimmed).ok().or_else(|| {
        // Non-compliant origins occasionally omit the trailing `Z` offset.
        let dt = parser.parse_datetime(trimmed).ok()?;
        Offset::UTC.to_timestamp(dt).ok()
    })
}

fn parse_daterange(rest: &str) -> Option<DateRange> {
    let attrs = parse_attributes(rest);
    let mut id = None;
    let mut class = None;
    let mut start_date = None;
    let mut end_date = None;
    let mut duration = None;
    let mut planned_duration = None;
    let mut end_on_next = false;
    let mut x_prefixed = BTreeMap::new();
    let mut other_attributes = BTreeMap::new();

    for (key, value) in attrs {
        if key.eq_ignore_ascii_case("ID") {
            id = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("CLASS") {
            class = Some(value.as_str().to_owned());
        } else if key.eq_ignore_ascii_case("START-DATE") {
            start_date = parse_timestamp(value.as_str());
        } else if key.eq_ignore_ascii_case("END-DATE") {
            end_date = parse_timestamp(value.as_str());
        } else if key.eq_ignore_ascii_case("DURATION") {
            duration = value
                .as_str()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0);
        } else if key.eq_ignore_ascii_case("PLANNED-DURATION") {
            planned_duration = value
                .as_str()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0);
        } else if key.eq_ignore_ascii_case("END-ON-NEXT") {
            end_on_next = parse_yes_no(value.as_str());
        } else if key.starts_with("X-") || key.starts_with("x-") {
            x_prefixed.insert(key, value);
        } else {
            other_attributes.insert(key, value);
        }
    }

    Some(DateRange {
        id: id?,
        class,
        start_date: start_date?,
        end_date,
        duration,
        planned_duration,
        end_on_next,
        x_prefixed,
        other_attributes,
    })
}

/// Parse an RFC 8216 §4.2 comma-separated `KEY=VALUE` attribute list.
///
/// Respects quoted strings containing commas or `=`, accepts empty quoted
/// values (`""`), tolerates spaces around `=` and `,` as well as trailing
/// commas, and never panics on malformed or unterminated inputs.
fn parse_attributes(input: &str) -> Vec<(String, QuotedOrUnquoted)> {
    let mut attrs = Vec::new();
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= len {
            break;
        }

        let key_start = i;
        while i < len && bytes[i] != b'=' && bytes[i] != b',' {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            continue;
        }
        let key = input[key_start..i].trim();
        i += 1; // skip '='

        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            if !key.is_empty() {
                attrs.push((key.to_owned(), QuotedOrUnquoted::Unquoted(String::new())));
            }
            break;
        }

        let value = if bytes[i] == b'"' {
            i += 1; // skip opening '"'
            let mut buf = String::new();
            let mut slice_start = i;
            let mut closed = false;
            while i < len {
                if bytes[i] == b'\\'
                    && i + 1 < len
                    && (bytes[i + 1] == b'"' || bytes[i + 1] == b'\\')
                {
                    buf.push_str(&input[slice_start..i]);
                    buf.push(bytes[i + 1] as char);
                    i += 2;
                    slice_start = i;
                } else if bytes[i] == b'"' {
                    buf.push_str(&input[slice_start..i]);
                    i += 1; // skip closing '"'
                    closed = true;
                    break;
                } else {
                    i += 1;
                }
            }
            if !closed && slice_start < len {
                // Unterminated quote: keep whatever followed the opening quote.
                buf.push_str(&input[slice_start..len]);
            }
            while i < len && bytes[i] != b',' {
                i += 1;
            }
            QuotedOrUnquoted::Quoted(buf)
        } else {
            let val_start = i;
            while i < len && bytes[i] != b',' {
                i += 1;
            }
            QuotedOrUnquoted::Unquoted(input[val_start..i].trim().to_owned())
        };

        if !key.is_empty() {
            attrs.push((key.to_owned(), value));
        }

        if i < len && bytes[i] == b',' {
            i += 1;
        }
    }

    attrs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_header_and_handles_bom_leading_blanks_and_crlf() {
        assert_eq!(
            parse_playlist(b"<html>not a playlist</html>"),
            Err(PlaylistParseError::MissingHeader)
        );
        assert_eq!(parse_playlist(b""), Err(PlaylistParseError::MissingHeader));
        assert_eq!(
            parse_playlist(b"#EXTM3U8\n#EXTINF:2.0,\nseg.ts\n"),
            Err(PlaylistParseError::MissingHeader)
        );

        let with_bom = "\u{feff}\r\n\r\n#EXTM3U\r\n#EXT-X-VERSION: 7\r\n#EXT-X-TARGETDURATION: 2\r\n#EXTINF:1.5,\r\nseg0.ts\r\n#EXT-X-ENDLIST";
        let media = parse_media_playlist(with_bom.as_bytes()).expect("BOM + CRLF + no EOF newline");
        assert_eq!(media.version, Some(7));
        assert_eq!(media.target_duration, 2);
        assert!(media.end_list);
        assert_eq!(media.segments.len(), 1);
        assert_eq!(media.segments[0].uri, "seg0.ts");
        assert_eq!(media.segments[0].duration, 1.5);
        assert_eq!(media.segments[0].title, None);
    }

    #[test]
    fn parses_master_variants_alternatives_session_tags_and_stray_uris() {
        // Exercises empty quoted values, quoted RESOLUTION, escaped quotes and
        // backslashes (`\"`, `\\"`), `=` inside quoted values, space before `:`,
        // bare malformed tokens, trailing commas, negative FRAME-RATE rejection,
        // and stray URI lines after EXT-X-MEDIA / EXT-X-I-FRAME-STREAM-INF.
        let input = r#"#EXTM3U
#EXT-X-VERSION:6
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-START:TIME-OFFSET=20.5,PRECISE=YES
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="",LANGUAGE="en",DEFAULT=YES,AUTOSELECT=YES,FORCED=NO,URI="a1.m3u8"
stray-after-media.m3u8
#EXT-X-SESSION-DATA:DATA-ID="NODE",VALUE="edge=\"1\"?k=v\\",LANGUAGE="en"
#EXT-X-SESSION-KEY:METHOD=AES-128,URI="https://example/session.key"
#EXT-X-STREAM-INF :BARE_TOKEN,BANDWIDTH=9008208,AVERAGE-BANDWIDTH=8000000,RESOLUTION="1920x1080",CODECS="avc1.64002A,mp4a.40.2",FRAME-RATE=60.000,HDCP-LEVEL=TYPE-0,CLOSED-CAPTIONS=NONE,IVS-VARIANT-SOURCE="source",
https://example/1080p60.m3u8
stray-after-variant.m3u8
#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=90000,CODECS="",FRAME-RATE=-30.0,URI="iframe.m3u8"
stray-after-iframe.m3u8
"#;
        assert!(is_master_playlist(input.as_bytes()));
        assert!(matches!(
            parse_media_playlist(input.as_bytes()),
            Err(PlaylistParseError::UnexpectedPlaylistType {
                expected: "media",
                actual: "master",
            })
        ));
        let master = parse_master_playlist(input.as_bytes()).expect("master parses");
        assert_eq!(master.version, Some(6));
        assert!(master.independent_segments);
        assert_eq!(
            master.start,
            Some(Start {
                time_offset: 20.5,
                precise: true,
                other_attributes: BTreeMap::new(),
            })
        );
        assert_eq!(master.alternatives.len(), 1);
        assert_eq!(
            master.alternatives[0].media_type,
            AlternativeMediaType::Audio
        );
        assert_eq!(master.alternatives[0].uri.as_deref(), Some("a1.m3u8"));
        assert_eq!(master.alternatives[0].name, "");
        assert!(master.alternatives[0].default);
        assert!(!master.alternatives[0].forced);
        assert_eq!(master.session_data.len(), 1);
        assert_eq!(master.session_data[0].data_id, "NODE");
        assert_eq!(
            master.session_data[0].field,
            SessionDataField::Value("edge=\"1\"?k=v\\".to_owned())
        );
        assert_eq!(master.session_data[0].language.as_deref(), Some("en"));
        assert_eq!(master.session_keys.len(), 1);
        assert_eq!(master.session_keys[0].method, KeyMethod::Aes128);
        assert_eq!(
            master.session_keys[0].uri.as_deref(),
            Some("https://example/session.key")
        );
        assert_eq!(master.variants.len(), 2);

        let v0 = &master.variants[0];
        assert!(!v0.is_i_frame);
        assert_eq!(v0.uri, "https://example/1080p60.m3u8");
        assert_eq!(v0.bandwidth, 9_008_208);
        assert_eq!(v0.average_bandwidth, Some(8_000_000));
        assert_eq!(v0.resolution, Some(Resolution::new(1920, 1080)));
        assert_eq!(v0.codecs.as_deref(), Some("avc1.64002A,mp4a.40.2"));
        assert_eq!(v0.frame_rate, Some(60.0));
        assert_eq!(v0.hdcp_level, Some(HdcpLevel::Type0));
        assert_eq!(v0.closed_captions, Some(ClosedCaptions::None));
        assert_eq!(
            v0.other_attributes.get("IVS-VARIANT-SOURCE"),
            Some(&QuotedOrUnquoted::Quoted("source".to_owned()))
        );

        let v1 = &master.variants[1];
        assert!(v1.is_i_frame);
        assert_eq!(v1.uri, "iframe.m3u8");
        assert_eq!(v1.codecs.as_deref(), Some(""));
        assert_eq!(v1.frame_rate, None);
    }

    #[test]
    fn parses_media_tags_multi_key_method_none_pdt_dateranges_and_trailing_tags() {
        let input = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:2
#EXT-X-MEDIA-SEQUENCE:10
#EXT-X-PLAYLIST-TYPE:EVENT
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-BIGO-WEB-PROTECTION:VERSION=1,SEED=4058585590
#EXT-X-KEY:METHOD=AES-128,URI="key.bin",IV=0x00000000000000000000000000000001
#EXT-X-KEY:METHOD=SAMPLE-AES,URI="skd://fairplay",KEYFORMAT="com.apple.streamingkeydelivery"
#EXT-X-MAP:URI = "init.mp4", BYTERANGE="720@0"
#EXT-X-DATERANGE:ID="meta-1",CLASS="twitch-stream-source",START-DATE="2026-01-01T00:00:00+0000",DURATION=-5.0,PLANNED-DURATION=-1.0,X-CUSTOM="v1"
#EXT-X-DATERANGE:ID="stitched-ad-1",CLASS="twitch-stitched-ad",START-DATE="2026-01-01T00:00:02.500+02:00",DURATION=4.0,END-ON-NEXT=YES
stray-before-extinf.m4s
#EXT-X-PROGRAM-DATE-TIME:2026-01-01T00:00:02.500+0200
#EXT-X-DISCONTINUITY
#EXT-X-BITRATE:2500
#EXTINF :2.0,Amazon, ad
#EXT-X-BYTERANGE:1024@512
seg10.m4s
stray-between-segments.m4s
#EXT-X-KEY:METHOD=SAMPLE-AES,URI="skd://fairplay-2",KEYFORMAT="com.apple.streamingkeydelivery"
#EXT-X-KEY:METHOD=AES-128,URI="key2.bin",KEYFORMAT="identity"
#EXT-X-CUE-OUT:DURATION=10
#EXT-X-DISCONTINUITY
#EXT-X-GAP
#EXT-X-BYTERANGE:64@0
#EXTINF:9.0,unconsumed
#EXTINF:2.0,
seg11.m4s
#EXT-X-KEY:METHOD=NONE
#EXT-X-GAP
#EXT-X-PROGRAM-DATE-TIME:2026-01-01T00:00:04.500
#EXTINF:-1,live
seg12.m4s
#EXT-X-KEY:METHOD=NONE
#EXT-X-KEY:METHOD=SAMPLE-AES,URI="skd://fairplay-only",KEYFORMAT="com.apple.streamingkeydelivery"
#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI="data:text/plain;base64,AAAA",KEYID=0x10111213141516171819202122232425,KEYFORMAT="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"
#EXTINF:2.0,
seg13.m4s
#EXT-X-DATERANGE:ID="trailing-ad",CLASS="twitch-stitched-ad",START-DATE="2026-01-01T00:00:06Z",DURATION=2.0
#EXT-SCTE35: CUE="/DAI=="
"#;
        assert!(!is_master_playlist(input.as_bytes()));
        assert!(matches!(
            parse_master_playlist(input.as_bytes()),
            Err(PlaylistParseError::UnexpectedPlaylistType {
                expected: "master",
                actual: "media",
            })
        ));
        let media = parse_media_playlist(input.as_bytes()).expect("media parses");
        assert_eq!(media.media_sequence, 10);
        assert_eq!(media.playlist_type, Some(MediaPlaylistType::Event));
        assert!(media.independent_segments);
        assert_eq!(
            media.unknown_tags,
            vec![
                ExtTag {
                    tag: "X-BIGO-WEB-PROTECTION".to_owned(),
                    rest: Some("VERSION=1,SEED=4058585590".to_owned()),
                },
                ExtTag {
                    tag: "SCTE35".to_owned(),
                    rest: Some(" CUE=\"/DAI==\"".to_owned()),
                },
            ]
        );
        assert_eq!(media.segments.len(), 4);

        let seg0 = &media.segments[0];
        assert_eq!(seg0.uri, "seg10.m4s");
        assert_eq!(seg0.title.as_deref(), Some("Amazon, ad"));
        assert!(seg0.discontinuity);
        assert_eq!(seg0.bitrate, Some(2500));
        assert_eq!(
            seg0.byte_range,
            Some(ByteRange {
                length: 1024,
                offset: Some(512),
            })
        );
        // Identity AES-128 key survives when a FairPlay key follows it.
        assert_eq!(seg0.keys.len(), 2);
        assert_eq!(seg0.keys[1].method, KeyMethod::SampleAes);
        assert_eq!(
            seg0.keys[1].keyformat.as_deref(),
            Some("com.apple.streamingkeydelivery")
        );
        assert_eq!(
            seg0.key,
            Some(Key {
                method: KeyMethod::Aes128,
                uri: Some("key.bin".to_owned()),
                iv: Some("0x00000000000000000000000000000001".to_owned()),
                keyformat: None,
                keyformatversions: None,
                keyid: None,
            })
        );
        assert_eq!(
            seg0.map,
            Some(Map {
                uri: "init.mp4".to_owned(),
                byte_range: Some(ByteRange {
                    length: 720,
                    offset: Some(0),
                }),
                other_attributes: BTreeMap::new(),
            })
        );
        let expected_ts: Timestamp = "2026-01-01T00:00:02.500+02:00".parse().unwrap();
        assert_eq!(seg0.program_date_time, Some(expected_ts));
        assert_eq!(seg0.dateranges.len(), 2);
        assert_eq!(seg0.dateranges[0].duration, None);
        assert_eq!(seg0.dateranges[0].planned_duration, None);
        assert_eq!(
            seg0.dateranges[0].x_prefixed.get("X-CUSTOM"),
            Some(&QuotedOrUnquoted::Quoted("v1".to_owned()))
        );
        assert_eq!(seg0.dateranges[1].id, "stitched-ad-1");
        assert_eq!(seg0.dateranges[1].start_date, expected_ts);
        assert_eq!(seg0.dateranges[1].duration, Some(4.0));
        assert!(seg0.dateranges[1].end_on_next);

        // Reverse key order (DRM then identity) also selects the identity key,
        // unknown tags after the first segment attach to the segment, and an
        // unconsumed EXTINF drops its per-segment flags on replacement.
        let seg1 = &media.segments[1];
        assert_eq!(seg1.keys.len(), 2);
        assert_eq!(
            seg1.key.as_ref().map(|k| &k.method),
            Some(&KeyMethod::Aes128)
        );
        assert_eq!(
            seg1.key.as_ref().and_then(|k| k.uri.as_deref()),
            Some("key2.bin")
        );
        assert!(!seg1.discontinuity);
        assert!(!seg1.gap);
        assert_eq!(seg1.byte_range, None);
        assert_eq!(seg1.duration, 2.0);
        assert_eq!(seg1.title, None);
        assert_eq!(
            seg1.unknown_tags,
            vec![ExtTag {
                tag: "X-CUE-OUT".to_owned(),
                rest: Some("DURATION=10".to_owned()),
            }]
        );

        let seg2 = &media.segments[2];
        assert_eq!(seg2.key.as_ref().map(|k| &k.method), Some(&KeyMethod::None));
        assert!(seg2.gap);
        assert_eq!(seg2.duration, 0.0);
        assert_eq!(
            seg2.program_date_time,
            Some("2026-01-01T00:00:04.500Z".parse().unwrap())
        );

        // Same-segment METHOD=NONE followed by DRM replaces pending.key with
        // the DRM key instead of leaving METHOD=NONE effective, and retains
        // KEYID + SAMPLE-AES-CTR metadata.
        let seg3 = &media.segments[3];
        assert_eq!(seg3.keys.len(), 3);
        assert_eq!(seg3.keys[0].method, KeyMethod::None);
        assert_eq!(seg3.keys[1].method, KeyMethod::SampleAes);
        assert_eq!(
            seg3.keys[1].keyformat.as_deref(),
            Some("com.apple.streamingkeydelivery")
        );
        assert_eq!(seg3.keys[2].method, KeyMethod::SampleAesCtr);
        assert!(seg3.keys[2].method.is_sample_aes_cenc());
        assert!(KeyMethod::Other("SAMPLE-AES-CENC".to_owned()).is_sample_aes_cenc());
        assert_eq!(
            seg3.keys[2].keyid.as_deref(),
            Some("0x10111213141516171819202122232425")
        );
        assert_eq!(
            seg3.key.as_ref().map(|k| &k.method),
            Some(&KeyMethod::SampleAesCtr)
        );
        assert_eq!(
            seg3.key.as_ref().and_then(|k| k.keyformat.as_deref()),
            Some("urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed")
        );

        assert_eq!(media.dateranges.len(), 1);
        assert_eq!(media.dateranges[0].id, "trailing-ad");
    }

    #[test]
    fn malformed_attributes_quotes_and_non_utf8_titles_degrade_safely() {
        let input =
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000,CODECS=\"unterminated\nvariant.m3u8\n";
        let master = parse_master_playlist(input.as_bytes()).expect("unterminated quote degrades");
        assert_eq!(master.variants.len(), 1);
        assert_eq!(master.variants[0].codecs.as_deref(), Some("unterminated"));

        for bad in [
            "#EXTM3U\n#EXTINF:notanumber,\nseg.ts\n",
            "#EXTM3U\n#EXTINF:NaN,\nseg.ts\n",
            "#EXTM3U\n#EXTINF:inf,\nseg.ts\n",
            "#EXTM3U\n#EXTINF 2.0,\nseg.ts\n",
            "#EXTM3U\n#EXTINF\nseg.ts\n",
        ] {
            assert!(matches!(
                parse_media_playlist(bad.as_bytes()),
                Err(PlaylistParseError::InvalidTag { tag: "EXTINF", .. })
            ));
        }

        // Invalid UTF-8 bytes in an EXTINF title degrade lossily instead of
        // aborting playlist parsing.
        let mut lossy = b"#EXTM3U\n#EXTINF:2.0,bad".to_vec();
        lossy.push(0xFF);
        lossy.extend_from_slice(b"title\nseg.ts\n");
        let media = parse_media_playlist(&lossy).expect("lossy UTF-8 parses");
        assert_eq!(media.segments.len(), 1);
        assert_eq!(media.segments[0].uri, "seg.ts");
        assert_eq!(media.segments[0].title.as_deref(), Some("bad\u{FFFD}title"));
    }
}
