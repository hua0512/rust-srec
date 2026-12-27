use crate::media::{StreamFormat, formats::MediaFormat};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::fmt;

/// StreamInfo represents a media stream with all its properties and metadata.
///
/// ## Serialization
///
/// StreamInfo implements Serde's Serialize and Deserialize traits, allowing it to be
/// easily converted to and from various formats:
///
/// ### JSON Serialization
/// ```rust
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     use serde_json;
///     use platforms_parser::media::{StreamInfo, StreamFormat, formats::MediaFormat};
///
///     // Create a sample StreamInfo
///     let stream_info = StreamInfo::builder(
///         "https://example.com/stream",
///         StreamFormat::Hls,
///         MediaFormat::Mp4,
///     )
///     .quality("1080p")
///     .bitrate(5_000_000)
///     .priority(1)
///     .codec("h264")
///     .fps(30.0)
///     .build();
///
///     // Serialize to JSON
///     let json_string = serde_json::to_string(&stream_info)?;
///     let pretty_json = serde_json::to_string_pretty(&stream_info)?;
///
///     // Deserialize from JSON
///     let stream_info: StreamInfo = serde_json::from_str(&json_string)?;
///     Ok(())
/// }
/// ```
///
/// ### Other formats
/// The struct can be serialized to any format supported by Serde, including:
/// - YAML (with serde_yaml)
/// - TOML (with toml)
/// - CBOR (with serde_cbor)
/// - MessagePack (with rmp-serde)
///
/// ### Field serialization notes
/// - `stream_format` and `media_format` are serialized as strings using their `as_str()` methods
/// - `extras` field is optional and will serialize as `null` when `None`
/// - All numeric fields maintain their precision during serialization
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct StreamInfo {
    // Url of the stream
    pub url: String,
    // Name of the stream
    pub stream_format: StreamFormat,
    pub media_format: MediaFormat,
    // Quality of the stream, e.g., "1080p", "720p", etc.
    pub quality: String,
    // Bitrate of the stream in bits per second
    pub bitrate: u64,
    // Selection priority: lower is better. StreamSelector sorts ascending,
    // then ties are broken by bitrate (higher = better).
    pub priority: u32,
    pub extras: Option<serde_json::Value>,
    pub codec: String,
    pub fps: f64,
    pub is_headers_needed: bool,
    /// Indicates if this stream contains only audio (no video)
    #[serde(default)]
    pub is_audio_only: bool,
    /// Only chosen automatically when the user's first preferred format is
    /// this stream's `stream_format`. Platforms set it on variants that most
    /// recordings should not switch to unasked, such as a format that only
    /// some download engines record, so adding them leaves default
    /// selection unchanged. Selection code must drop such a stream before
    /// ranking by quality, CDN or priority.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub format_opt_in: bool,
    /// Ordered backup URLs for the same stream variant to try if `url` fails to
    /// start (for example, an unmodified CDN URL when `url` carries an
    /// experimental query override).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback_urls: Vec<String>,
    /// Whether `PlatformExtractor::get_url` must resolve or re-sign this stream
    /// before download engines may use [`Self::url`].
    ///
    /// Some platforms emit a non-empty placeholder or un-signed URL during
    /// `extract()` (for example, Huya WUP/Web before `getCdnTokenInfo`).
    /// Multi-source consumers must check [`Self::is_ready`] rather than
    /// `!url.is_empty()` before treating a candidate as directly downloadable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_resolution: bool,
    /// When the server stops accepting [`Self::url`], for platforms whose
    /// signed URLs state it. `None` means unknown, not unlimited.
    ///
    /// It describes `url` only: each of [`Self::fallback_urls`] may carry its
    /// own expiry. The time comes from the platform's clock, so it can already
    /// have passed on a machine whose clock runs ahead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
}

#[derive(Debug, Clone)]
pub struct StreamInfoBuilder {
    url: String,
    stream_format: StreamFormat,
    media_format: MediaFormat,
    quality: String,
    bitrate: u64,
    priority: u32,
    extras: Option<serde_json::Value>,
    codec: String,
    fps: f64,
    is_headers_needed: bool,
    is_audio_only: bool,
    format_opt_in: bool,
    fallback_urls: Vec<String>,
    needs_resolution: bool,
    expires_at: Option<Timestamp>,
}

impl StreamInfo {
    pub fn builder(
        url: impl Into<String>,
        stream_format: StreamFormat,
        media_format: MediaFormat,
    ) -> StreamInfoBuilder {
        StreamInfoBuilder::new(url, stream_format, media_format)
    }

    /// Returns `true` when [`Self::url`] is non-empty and ready for download
    /// engines without an additional `PlatformExtractor::get_url` call.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.url.is_empty() && !self.needs_resolution
    }

    /// Convert to a serde_json::Value for flexible manipulation
    pub fn to_value(&self) -> Result<serde_json::Value, serde_json::Error> {
        serde_json::to_value(self)
    }

    /// Create from a serde_json::Value
    pub fn from_value(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value)
    }

    /// Returns a beautifully formatted multi-line string representation of the StreamInfo.
    ///
    /// # Arguments
    /// * `index` - The 1-based index of this stream in a list
    /// * `width` - The desired width for padding (use 0 for no padding)
    ///
    /// # Example
    ///
    /// ```rust
    /// use platforms_parser::media::{StreamInfo, StreamFormat, formats::MediaFormat};
    ///
    /// let stream = StreamInfo::builder("https://example.com/stream.m3u8", StreamFormat::Hls, MediaFormat::Ts)
    ///     .quality("1080p")
    ///     .bitrate(5_000_000)
    ///     .codec("h264")
    ///     .fps(30.0)
    ///     .build();
    ///
    /// println!("{}", stream.pretty_print(1, 60));
    /// ```
    pub fn pretty_print(&self, index: usize, width: usize) -> String {
        use std::fmt::Write;

        let mut output = String::new();

        // Stream header with markers
        let audio_marker = if self.is_audio_only { " 🔊" } else { "" };
        let priority_marker = if self.priority > 0 {
            format!(" [P:{}]", self.priority)
        } else {
            String::new()
        };
        let stream_header = format!(
            "  Stream #{}: {} | {}{}{}",
            index, self.quality, self.stream_format, audio_marker, priority_marker
        );
        if width > 0 {
            let padding = width.saturating_sub(stream_header.len());
            let _ = writeln!(output, "║{}{}║", stream_header, " ".repeat(padding));
        } else {
            let _ = writeln!(output, "{}", stream_header);
        }

        // Details line
        let codec_display = if self.codec.is_empty() {
            "N/A"
        } else {
            &self.codec
        };
        let details = format!(
            "    └─ Format: {} | Codec: {} | {}fps | {}kbps",
            self.media_format,
            codec_display,
            self.fps as u32,
            self.bitrate / 1000
        );
        if width > 0 {
            let details_padding = width.saturating_sub(details.len());
            let _ = writeln!(output, "║{}{}║", details, " ".repeat(details_padding));
        } else {
            let _ = writeln!(output, "{}", details);
        }

        // URL line (redacted and truncated safely on UTF-8 char boundaries)
        let redacted_url = super::redact_url_for_display(&self.url);
        let url_display = if redacted_url.len() > 50 {
            format!(
                "{}...",
                &redacted_url[..redacted_url.floor_char_boundary(50)]
            )
        } else {
            redacted_url
        };
        let url_line = format!("    └─ URL: {}", url_display);
        if width > 0 {
            let url_padding = width.saturating_sub(url_line.len());
            let _ = write!(output, "║{}{}║", url_line, " ".repeat(url_padding));
        } else {
            let _ = write!(output, "{}", url_line);
        }

        if let Some(extras_obj) = self
            .extras
            .as_ref()
            .and_then(|v| v.as_object())
            .filter(|m| !m.is_empty())
        {
            for (key, value) in extras_obj {
                let _ = writeln!(output);
                let raw_val = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                let val_display = if super::is_sensitive_key(key) {
                    "[redacted]".to_owned()
                } else if raw_val.len() > 35 {
                    format!("{}...", &raw_val[..raw_val.floor_char_boundary(35)])
                } else {
                    raw_val
                };
                let extra_line = format!("    └─ {}: {}", key, val_display);
                if width > 0 {
                    let extra_padding = width.saturating_sub(extra_line.len());
                    let _ = write!(output, "║{}{}║", extra_line, " ".repeat(extra_padding));
                } else {
                    let _ = write!(output, "{}", extra_line);
                }
            }
        }

        output
    }
}

impl StreamInfoBuilder {
    pub fn new(
        url: impl Into<String>,
        stream_format: StreamFormat,
        media_format: MediaFormat,
    ) -> Self {
        Self {
            url: url.into(),
            stream_format,
            media_format,
            quality: String::new(),
            bitrate: 0,
            priority: 0,
            extras: None,
            codec: String::new(),
            fps: 0.0,
            is_headers_needed: false,
            is_audio_only: false,
            format_opt_in: false,
            fallback_urls: Vec::new(),
            needs_resolution: false,
            expires_at: None,
        }
    }

    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    pub fn quality(mut self, quality: impl Into<String>) -> Self {
        self.quality = quality.into();
        self
    }

    pub fn bitrate(mut self, bitrate: u64) -> Self {
        self.bitrate = bitrate;
        self
    }

    pub fn priority(mut self, priority: u32) -> Self {
        self.priority = priority;
        self
    }

    pub fn extras(mut self, extras: serde_json::Value) -> Self {
        self.extras = Some(extras);
        self
    }

    pub fn extras_opt(mut self, extras: Option<serde_json::Value>) -> Self {
        self.extras = extras;
        self
    }

    pub fn codec(mut self, codec: impl Into<String>) -> Self {
        self.codec = codec.into();
        self
    }

    pub fn fps(mut self, fps: f64) -> Self {
        self.fps = fps;
        self
    }

    pub fn is_headers_needed(mut self, is_headers_needed: bool) -> Self {
        self.is_headers_needed = is_headers_needed;
        self
    }

    pub fn is_audio_only(mut self, is_audio_only: bool) -> Self {
        self.is_audio_only = is_audio_only;
        self
    }

    /// See [`StreamInfo::format_opt_in`].
    pub fn format_opt_in(mut self, format_opt_in: bool) -> Self {
        self.format_opt_in = format_opt_in;
        self
    }

    /// See [`StreamInfo::fallback_urls`].
    pub fn fallback_urls(mut self, fallback_urls: Vec<String>) -> Self {
        self.fallback_urls = fallback_urls;
        self
    }

    /// See [`StreamInfo::needs_resolution`].
    pub fn needs_resolution(mut self, needs_resolution: bool) -> Self {
        self.needs_resolution = needs_resolution;
        self
    }

    /// See [`StreamInfo::expires_at`].
    pub fn expires_at(mut self, expires_at: Option<Timestamp>) -> Self {
        self.expires_at = expires_at;
        self
    }

    pub fn build(self) -> StreamInfo {
        StreamInfo {
            url: self.url,
            stream_format: self.stream_format,
            media_format: self.media_format,
            quality: self.quality,
            bitrate: self.bitrate,
            priority: self.priority,
            extras: self.extras,
            codec: self.codec,
            fps: self.fps,
            is_headers_needed: self.is_headers_needed,
            is_audio_only: self.is_audio_only,
            format_opt_in: self.format_opt_in,
            fallback_urls: self.fallback_urls,
            needs_resolution: self.needs_resolution,
            expires_at: self.expires_at,
        }
    }
}

impl fmt::Display for StreamInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(extras) = &self.extras {
            if let Some(cdn) = extras.get("cdn").and_then(|v| v.as_str()) {
                write!(
                    f,
                    "{:?} ({}) - {} (CDN: {})",
                    self.stream_format, self.media_format, self.quality, cdn
                )
            } else {
                write!(
                    f,
                    "{:?} ({}) - {}",
                    self.stream_format, self.media_format, self.quality
                )
            }
        } else {
            write!(
                f,
                "{:?} ({}) - {}",
                self.stream_format, self.media_format, self.quality
            )
        }
    }
}
