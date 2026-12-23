use jiff::Timestamp;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use super::PlatformMetadata;
use super::stream_info::StreamInfo;

/// Non-fatal reason a room or broadcast cannot currently be recorded.
///
/// Monitoring continues automatically; once the restriction clears or a normal
/// broadcast begins, recording resumes without manual intervention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnrecordableReason {
    /// The room is locked or banned by the platform.
    Banned,
    /// The room is hidden by the platform or broadcaster.
    Hidden,
    /// The room requires a password that has not been verified.
    PasswordProtected,
    /// The broadcast is DRM-protected and cannot be recorded.
    DrmProtected,
    /// The configured account is blocked or forbidden from accessing the room.
    Forbidden,
    /// The broadcast is live but offers no accessible streams (for example,
    /// membership- or guard-only broadcasts without eligible credentials).
    PermissionRestricted,
}

impl UnrecordableReason {
    /// Returns the stable `snake_case` wire identifier for this reason.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Banned => "banned",
            Self::Hidden => "hidden",
            Self::PasswordProtected => "password_protected",
            Self::DrmProtected => "drm_protected",
            Self::Forbidden => "forbidden",
            Self::PermissionRestricted => "permission_restricted",
        }
    }
}

/// Diagnostic details for a room that is temporarily unrecordable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnrecordableInfo {
    pub reason: UnrecordableReason,
    /// Optional timestamp when the restriction is scheduled to lift.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
}

impl UnrecordableInfo {
    pub fn new(reason: UnrecordableReason, until: Option<Timestamp>) -> Self {
        Self { reason, until }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
/// Represents comprehensive information about a media item from a streaming platform.
///
/// This struct contains metadata and streaming details for media content,
/// including both live and on-demand content from various media platforms.
///
/// # Fields
///
/// * `site_url` - The URL of the media platform where the content is hosted
/// * `title` - The title or name of the media content
/// * `artist` - The name of the content creator, performer, or channel
/// * `cover_url` - Optional URL to the media's cover image or thumbnail
/// * `artist_url` - Optional URL to the artist's or creator's profile/channel page
/// * `is_live` - Boolean flag indicating whether the content is a live stream
/// * `streams` - Vector of available stream information with different qualities/formats
/// * `headers` - Optional key-value pairs for HTTP headers (Cookie, User-Agent, Referer, etc.)
/// * `extras` - Optional key-value pairs for additional platform-specific metadata
/// * `unrecordable` - Optional non-fatal diagnostic explaining why the room cannot currently be recorded
///
/// # Examples
///
/// ```rust
/// use rustc_hash::FxHashMap;
/// use platforms_parser::media::media_info::MediaInfo;
///
/// let media = MediaInfo::builder("https://example.com", "Sample Stream", "Sample Artist")
///     .cover_url("https://example.com/cover.jpg")
///     .artist_url("https://example.com/artist")
///     .category("Gaming")
///     .is_live(true)
///     .streams(vec![])
///     .extras(FxHashMap::default())
///     .build();
/// ```
pub struct MediaInfo {
    // Site of the media platform
    pub site_url: String,
    pub title: String,
    pub artist: String,
    #[serde(default, deserialize_with = "deserialize_category")]
    pub category: Option<Vec<String>>,
    pub live_start_time: Option<Timestamp>,
    /// People watching now. Sites that only show a popularity score leave it out.
    #[serde(default)]
    pub viewer_count: Option<u64>,
    pub cover_url: Option<String>,
    pub artist_url: Option<String>,
    pub is_live: bool,
    pub streams: Vec<StreamInfo>,
    pub headers: Option<FxHashMap<String, String>>,
    pub extras: Option<FxHashMap<String, String>>,
    /// Validated platform identity; the consumer owns its persistence and freshness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform_metadata: Option<PlatformMetadata>,
    /// Non-fatal diagnostic when the room or broadcast cannot currently be recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unrecordable: Option<UnrecordableInfo>,
}

/// A start time in Unix seconds. Sites send 0 when they have none.
pub(crate) fn start_time_from_unix(unix_seconds: i64) -> Option<Timestamp> {
    (unix_seconds > 0)
        .then(|| Timestamp::from_second(unix_seconds).ok())
        .flatten()
}

#[derive(Debug, Clone)]
pub struct MediaInfoBuilder {
    site_url: String,
    title: String,
    artist: String,
    category: Option<Vec<String>>,
    live_start_time: Option<Timestamp>,
    viewer_count: Option<u64>,
    cover_url: Option<String>,
    artist_url: Option<String>,
    is_live: bool,
    streams: Vec<StreamInfo>,
    headers: Option<FxHashMap<String, String>>,
    extras: Option<FxHashMap<String, String>>,
    platform_metadata: Option<PlatformMetadata>,
    unrecordable: Option<UnrecordableInfo>,
}

impl MediaInfo {
    pub fn builder(
        site_url: impl Into<String>,
        title: impl Into<String>,
        artist: impl Into<String>,
    ) -> MediaInfoBuilder {
        MediaInfoBuilder::new(site_url, title, artist)
    }

    /// Creates a new `MediaInfo` instance.
    #[expect(
        clippy::too_many_arguments,
        reason = "compatibility constructor mirrors all MediaInfo fields; new code should use the builder"
    )]
    pub fn new(
        site_url: String,
        title: String,
        artist: String,
        cover_url: Option<String>,
        artist_url: Option<String>,
        is_live: bool,
        streams: Vec<StreamInfo>,
        headers: Option<FxHashMap<String, String>>,
        extras: Option<FxHashMap<String, String>>,
    ) -> Self {
        Self {
            site_url,
            title,
            artist,
            category: None,
            live_start_time: None,
            viewer_count: None,
            cover_url,
            artist_url,
            is_live,
            streams,
            headers,
            extras,
            platform_metadata: None,
            unrecordable: None,
        }
    }

    pub fn empty() -> Self {
        Self {
            site_url: "".to_string(),
            title: "".to_string(),
            artist: "".to_string(),
            category: None,
            live_start_time: None,
            viewer_count: None,
            cover_url: None,
            artist_url: None,
            is_live: false,
            streams: vec![],
            headers: None,
            extras: None,
            platform_metadata: None,
            unrecordable: None,
        }
    }

    /// Convert to a serde_json::Value for flexible manipulation
    pub fn to_value(&self) -> Result<serde_json::Value, serde_json::Error> {
        serde_json::to_value(self)
    }

    /// Create from a serde_json::Value
    pub fn from_value(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value)
    }

    /// Returns a beautifully formatted string representation of the MediaInfo.
    ///
    /// This method creates a visually appealing display with box-drawing characters,
    /// organized sections, and proper formatting for all fields.
    ///
    /// # Example
    ///
    /// ```rust
    /// use platforms_parser::media::media_info::MediaInfo;
    ///
    /// let media = MediaInfo::builder("https://example.com", "Sample Stream", "Sample Artist")
    ///     .is_live(true)
    ///     .build();
    ///
    /// println!("{}", media.pretty_print());
    /// ```
    pub fn pretty_print(&self) -> String {
        use std::fmt::Write;

        let mut output = String::new();
        let width = 60;
        let border_top = format!("╔{}╗", "═".repeat(width));
        let border_bottom = format!("╚{}╝", "═".repeat(width));
        let separator = format!("╠{}╣", "═".repeat(width));
        let thin_separator = format!("╟{}╢", "─".repeat(width));

        // Helper to format a line with proper padding
        let format_line = |label: &str, value: &str| -> String {
            let content = format!("  {} {}", label, value);
            let padding = width.saturating_sub(content.len());
            format!("║{}{}║", content, " ".repeat(padding))
        };

        let format_title = |title: &str| -> String {
            let padding_total = width.saturating_sub(title.len());
            let left_pad = padding_total / 2;
            let right_pad = padding_total - left_pad;
            format!(
                "║{}{}{}║",
                " ".repeat(left_pad),
                title,
                " ".repeat(right_pad)
            )
        };

        let empty_line = format!("║{}║", " ".repeat(width));

        // Header
        let _ = writeln!(output, "{}", border_top);
        let _ = writeln!(output, "{}", format_title("📺 MEDIA INFO"));
        let _ = writeln!(output, "{}", separator);

        // Basic Info Section
        let _ = writeln!(output, "{}", format_line("🎬 Title:", &self.title));
        let _ = writeln!(output, "{}", format_line("👤 Artist:", &self.artist));
        let _ = writeln!(output, "{}", format_line("🌐 Site:", &self.site_url));

        // Live Status
        let live_status = if self.is_live {
            "🟢 LIVE"
        } else {
            "⚫ Offline"
        };
        let _ = writeln!(output, "{}", format_line("📡 Status:", live_status));

        // Unrecordable diagnostic (if present)
        if let Some(ref unrecordable) = self.unrecordable {
            let reason_str = match unrecordable.until {
                Some(until) => format!(
                    "{} (until {})",
                    unrecordable.reason.as_str(),
                    until.strftime("%Y-%m-%d %H:%M:%S UTC")
                ),
                None => unrecordable.reason.as_str().to_string(),
            };
            let _ = writeln!(output, "{}", format_line("🚫 Unrecordable:", &reason_str));
        }

        // Category (if present)
        if let Some(ref categories) = self.category
            && !categories.is_empty()
        {
            let category_str = categories.join(", ");
            let _ = writeln!(output, "{}", format_line("🏷️  Category:", &category_str));
        }

        // Live Start Time (if present)
        if let Some(ref start_time) = self.live_start_time {
            let time_str = start_time.strftime("%Y-%m-%d %H:%M:%S UTC").to_string();
            let _ = writeln!(output, "{}", format_line("⏰ Started:", &time_str));
        }

        // Viewers (if present)
        if let Some(viewers) = self.viewer_count {
            let _ = writeln!(
                output,
                "{}",
                format_line("👥 Viewers:", &viewers.to_string())
            );
        }

        // Cover URL (if present)
        if let Some(ref cover) = self.cover_url {
            let display_url = if cover.len() > 40 {
                format!("{}...", &cover[..cover.floor_char_boundary(40)])
            } else {
                cover.clone()
            };
            let _ = writeln!(output, "{}", format_line("🖼️  Cover:", &display_url));
        }

        // Artist URL (if present)
        if let Some(ref artist_url) = self.artist_url {
            let display_url = if artist_url.len() > 40 {
                format!("{}...", &artist_url[..artist_url.floor_char_boundary(40)])
            } else {
                artist_url.clone()
            };
            let _ = writeln!(output, "{}", format_line("🔗 Profile:", &display_url));
        }

        // Streams Section
        if !self.streams.is_empty() {
            let _ = writeln!(output, "{}", thin_separator);
            let _ = writeln!(output, "{}", format_title("📡 STREAMS"));
            let _ = writeln!(output, "{}", empty_line);

            for (i, stream) in self.streams.iter().enumerate() {
                let _ = writeln!(output, "{}", stream.pretty_print(i + 1, width));
            }
        }

        // Headers Section (if present)
        if let Some(ref headers) = self.headers
            && !headers.is_empty()
        {
            let _ = writeln!(output, "{}", thin_separator);
            let _ = writeln!(output, "{}", format_title("📋 HEADERS"));
            let _ = writeln!(output, "{}", empty_line);

            for (key, value) in headers.iter() {
                let display_value = if super::is_sensitive_key(key) {
                    "[redacted]".to_owned()
                } else if value.len() > 35 {
                    format!("{}...", &value[..value.floor_char_boundary(35)])
                } else {
                    value.clone()
                };
                let line = format!("  {}: {}", key, display_value);
                let padding = width.saturating_sub(line.len());
                let _ = writeln!(output, "║{}{}║", line, " ".repeat(padding));
            }
        }

        // Extras Section (if present)
        if let Some(ref extras) = self.extras
            && !extras.is_empty()
        {
            let _ = writeln!(output, "{}", thin_separator);
            let _ = writeln!(output, "{}", format_title("📦 EXTRAS"));
            let _ = writeln!(output, "{}", empty_line);

            for (key, value) in extras.iter() {
                let display_value = if super::is_sensitive_key(key) {
                    "[redacted]".to_owned()
                } else if value.len() > 35 {
                    format!("{}...", &value[..value.floor_char_boundary(35)])
                } else {
                    value.clone()
                };
                let line = format!("  {}: {}", key, display_value);
                let padding = width.saturating_sub(line.len());
                let _ = writeln!(output, "║{}{}║", line, " ".repeat(padding));
            }
        }

        // Footer
        let _ = write!(output, "{}", border_bottom);

        output
    }
}

impl MediaInfoBuilder {
    pub fn new(
        site_url: impl Into<String>,
        title: impl Into<String>,
        artist: impl Into<String>,
    ) -> Self {
        Self {
            site_url: site_url.into(),
            title: title.into(),
            artist: artist.into(),
            category: None,
            live_start_time: None,
            viewer_count: None,
            cover_url: None,
            artist_url: None,
            is_live: false,
            streams: Vec::new(),
            headers: None,
            extras: None,
            platform_metadata: None,
            unrecordable: None,
        }
    }

    pub fn category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(vec![category.into()]);
        self
    }

    pub fn category_opt(mut self, category: Option<Vec<String>>) -> Self {
        self.category = category;
        self
    }

    pub fn category_one_opt(mut self, category: Option<String>) -> Self {
        self.category = category.map(|c| vec![c]);
        self
    }

    pub fn live_start_time_opt(mut self, live_start_time: Option<Timestamp>) -> Self {
        self.live_start_time = live_start_time;
        self
    }

    pub fn live_start_time_unix_seconds(mut self, unix_seconds: i64) -> Self {
        self.live_start_time = start_time_from_unix(unix_seconds);
        self
    }

    /// Accepts seconds or milliseconds.
    pub fn live_start_time_unix(mut self, unix_timestamp: i64) -> Self {
        // Heuristic: "seconds since epoch" is currently ~1.7e9. Anything above
        // 1e10 is almost certainly milliseconds.
        self.live_start_time = if unix_timestamp > 10_000_000_000 {
            Timestamp::from_millisecond(unix_timestamp).ok()
        } else {
            start_time_from_unix(unix_timestamp)
        };
        self
    }

    pub fn viewer_count_opt(mut self, viewer_count: Option<u64>) -> Self {
        self.viewer_count = viewer_count;
        self
    }

    pub fn cover_url(mut self, cover_url: impl Into<String>) -> Self {
        self.cover_url = Some(cover_url.into());
        self
    }

    pub fn cover_url_opt(mut self, cover_url: Option<String>) -> Self {
        self.cover_url = cover_url;
        self
    }

    pub fn artist_url(mut self, artist_url: impl Into<String>) -> Self {
        self.artist_url = Some(artist_url.into());
        self
    }

    pub fn artist_url_opt(mut self, artist_url: Option<String>) -> Self {
        self.artist_url = artist_url;
        self
    }

    pub fn is_live(mut self, is_live: bool) -> Self {
        self.is_live = is_live;
        self
    }

    pub fn streams(mut self, streams: Vec<StreamInfo>) -> Self {
        self.streams = streams;
        self
    }

    pub fn headers(mut self, headers: FxHashMap<String, String>) -> Self {
        self.headers = Some(headers);
        self
    }

    pub fn headers_opt(mut self, headers: Option<FxHashMap<String, String>>) -> Self {
        self.headers = headers;
        self
    }

    pub fn extras(mut self, extras: FxHashMap<String, String>) -> Self {
        self.extras = Some(extras);
        self
    }

    pub fn extras_opt(mut self, extras: Option<FxHashMap<String, String>>) -> Self {
        self.extras = extras;
        self
    }

    pub fn build(self) -> MediaInfo {
        MediaInfo {
            site_url: self.site_url,
            title: self.title,
            artist: self.artist,
            category: self.category,
            live_start_time: self.live_start_time,
            viewer_count: self.viewer_count,
            cover_url: self.cover_url,
            artist_url: self.artist_url,
            is_live: self.is_live,
            streams: self.streams,
            headers: self.headers,
            extras: self.extras,
            platform_metadata: self.platform_metadata,
            unrecordable: self.unrecordable,
        }
    }

    pub fn platform_metadata(mut self, metadata: PlatformMetadata) -> Self {
        self.platform_metadata = Some(metadata);
        self
    }

    pub fn unrecordable(mut self, info: UnrecordableInfo) -> Self {
        self.unrecordable = Some(info);
        self
    }

    pub fn unrecordable_opt(mut self, info: Option<UnrecordableInfo>) -> Self {
        self.unrecordable = info;
        self
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CategoryField {
    One(String),
    Many(Vec<String>),
}

fn deserialize_category<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt = Option::<CategoryField>::deserialize(deserializer)?;
    Ok(opt.map(|v| match v {
        CategoryField::One(s) => vec![s],
        CategoryField::Many(v) => v,
    }))
}

#[cfg(test)]
mod tests {
    use rustc_hash::FxHashMap;
    use serde_json::json;

    use super::MediaInfo;
    use crate::media::{MediaFormat, StreamFormat, StreamInfo};

    #[test]
    fn pretty_print_truncates_multibyte_utf8_safely_and_redacts_secrets() {
        // Place 4-byte emoji ('🔥') and 3-byte CJK ('中') across byte boundaries 35, 40, and 50.
        let cover_straddling_40 = format!("{}🔥tail", "a".repeat(38));
        let artist_straddling_40 = format!("{}中tail", "b".repeat(39));
        let header_straddling_35 = format!("{}🔥tail", "c".repeat(33));
        let extra_straddling_35 = format!("{}中tail", "d".repeat(34));
        let url_straddling_50 = format!(
            "https://user:s3cr3t@cdn.example.com/{}🔥.flv?wsSecret=topsecret&cid=1",
            "e".repeat(12)
        );

        let mut headers = FxHashMap::default();
        headers.insert("Cookie".to_string(), "SESSDATA=leak_cookie".to_string());
        headers.insert("Authorization".to_string(), "OAuth leak_oauth".to_string());
        headers.insert("Referer".to_string(), header_straddling_35);

        let mut media_extras = FxHashMap::default();
        media_extras.insert("session_cookies".to_string(), "AUTH=leak_sess".to_string());
        media_extras.insert("stream_password".to_string(), "leak_room_pw".to_string());
        media_extras.insert("note".to_string(), extra_straddling_35);

        let stream = StreamInfo::builder(url_straddling_50, StreamFormat::Flv, MediaFormat::Flv)
            .quality("原画")
            .bitrate(5_000_000)
            .codec("h264")
            .fps(60.0)
            .extras(json!({
                "pwd": "leak_stream_pwd",
                "cdn": format!("{}🔥cdn", "x".repeat(33))
            }))
            .build();

        let info = MediaInfo::builder("https://example.com", "直播标题", "主播")
            .is_live(true)
            .cover_url(cover_straddling_40)
            .artist_url(artist_straddling_40)
            .headers(headers)
            .extras(media_extras)
            .streams(vec![stream])
            .build();

        let rendered = info.pretty_print();
        for secret in [
            "leak_cookie",
            "leak_oauth",
            "leak_sess",
            "leak_room_pw",
            "leak_stream_pwd",
            "s3cr3t",
            "topsecret",
        ] {
            assert!(
                !rendered.contains(secret),
                "leaked secret: {secret}\n{rendered}"
            );
        }
        assert!(rendered.contains("[redacted]"));
    }
}
