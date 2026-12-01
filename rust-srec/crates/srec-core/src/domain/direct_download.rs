//! Domain types, validation helpers, and cross-layer ports for one-shot
//! direct FLV / HLS (M3U8) downloads.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::str::FromStr;

use async_trait::async_trait;
use reqwest::header::{HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::domain::filename::sanitize_filename;
use crate::{CoreError, CoreResult};

/// Maximum number of custom HTTP headers accepted on a direct download or parse request.
pub const MAX_CUSTOM_HEADERS: usize = 32;
/// Maximum byte length of a single custom HTTP header name.
pub const MAX_HEADER_NAME_BYTES: usize = 256;
/// Maximum byte length of a single custom HTTP header value.
pub const MAX_HEADER_VALUE_BYTES: usize = 16_384;
/// Maximum number of tasks accepted in a single batch direct-download request.
pub const MAX_DIRECT_DOWNLOAD_BATCH: usize = 50;
/// Maximum character length of a user-supplied direct download display name.
pub const MAX_DIRECT_DOWNLOAD_NAME_CHARS: usize = 256;
/// Maximum UTF-8 byte length of a direct download filename stem, leaving room
/// for timestamp/segment suffixes and the container extension under the 255-byte
/// `NAME_MAX` limit on Linux and macOS.
pub const MAX_DIRECT_FILENAME_STEM_BYTES: usize = 150;
/// Correlation prefix used for pipeline `streamer_id` / `session_id` fields on
/// direct downloads. Uses `-` rather than `:` so placeholder expansion stays
/// valid in Windows paths and rclone/SMB remote paths.
pub const DIRECT_DOWNLOAD_CORRELATION_PREFIX: &str = "direct-";

/// Build the pipeline correlation identifier for a direct download ID.
pub fn direct_download_correlation_id(download_id: &str) -> String {
    format!("{DIRECT_DOWNLOAD_CORRELATION_PREFIX}{download_id}")
}

/// Extract the underlying direct download ID from a pipeline correlation ID.
pub fn strip_direct_download_correlation_id(value: &str) -> Option<&str> {
    value
        .strip_prefix(DIRECT_DOWNLOAD_CORRELATION_PREFIX)
        .filter(|id| !id.is_empty())
}

/// User-selected stream format for a direct download or direct URL parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DirectStreamFormat {
    /// Detect from the URL and/or by probing the HTTP response.
    #[default]
    Auto,
    /// HTTP-FLV stream (live or VOD).
    Flv,
    /// HLS / M3U8 playlist stream (live or VOD).
    Hls,
}

impl DirectStreamFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Flv => "flv",
            Self::Hls => "hls",
        }
    }

    pub fn into_resolved(self) -> Option<ResolvedStreamFormat> {
        match self {
            Self::Auto => None,
            Self::Flv => Some(ResolvedStreamFormat::Flv),
            Self::Hls => Some(ResolvedStreamFormat::Hls),
        }
    }
}

impl fmt::Display for DirectStreamFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DirectStreamFormat {
    type Err = CoreError;

    fn from_str(s: &str) -> CoreResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Ok(Self::Auto),
            "flv" => Ok(Self::Flv),
            "hls" | "m3u8" => Ok(Self::Hls),
            other => Err(CoreError::validation(format!(
                "Unsupported direct stream format '{other}'; expected auto, flv, or hls"
            ))),
        }
    }
}

/// Concrete stream protocol resolved for a direct FLV or HLS download/parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResolvedStreamFormat {
    Flv,
    Hls,
}

impl ResolvedStreamFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flv => "flv",
            Self::Hls => "hls",
        }
    }

    /// Default container extension used when an engine requires an explicit
    /// output format (for example FFmpeg) and the user left it unspecified.
    pub fn default_extension(self) -> &'static str {
        match self {
            Self::Flv => "flv",
            Self::Hls => "ts",
        }
    }
}

impl fmt::Display for ResolvedStreamFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ResolvedStreamFormat {
    type Err = CoreError;

    fn from_str(s: &str) -> CoreResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "flv" => Ok(Self::Flv),
            "hls" | "m3u8" => Ok(Self::Hls),
            other => Err(CoreError::validation(format!(
                "Unknown resolved stream format '{other}'"
            ))),
        }
    }
}

/// Lifecycle state of a direct download task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DirectDownloadStatus {
    /// Queued and waiting for a concurrency slot or probe to finish.
    #[default]
    Pending,
    /// Actively transferring stream data to disk.
    Downloading,
    /// Finished cleanly and output files were finalized.
    Completed,
    /// Ended due to a network, probe, engine, or I/O error.
    Failed,
    /// Stopped by the user or server shutdown.
    Cancelled,
}

impl DirectDownloadStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Downloading => "DOWNLOADING",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Pending | Self::Downloading)
    }

    pub fn is_terminal(self) -> bool {
        !self.is_active()
    }

    pub fn can_retry(self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled)
    }
}

impl fmt::Display for DirectDownloadStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DirectDownloadStatus {
    type Err = CoreError;

    fn from_str(s: &str) -> CoreResult<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "PENDING" => Ok(Self::Pending),
            "DOWNLOADING" => Ok(Self::Downloading),
            "COMPLETED" => Ok(Self::Completed),
            "FAILED" => Ok(Self::Failed),
            "CANCELLED" => Ok(Self::Cancelled),
            other => Err(CoreError::validation(format!(
                "Invalid direct download status '{other}'"
            ))),
        }
    }
}

/// Validate a direct stream URL (`http://` or `https://` with a non-empty host
/// and no whitespace).
pub fn validate_direct_url(raw: &str) -> CoreResult<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::validation("URL cannot be empty"));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(CoreError::validation("URL cannot contain whitespace"));
    }
    let parsed = Url::parse(trimmed).map_err(|_| CoreError::validation("URL is malformed"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(CoreError::validation(
            "URL must start with http:// or https://",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(CoreError::validation("URL credentials are not allowed"));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(CoreError::validation("URL must include a non-empty host"));
    }
    Ok(parsed)
}

/// Headers that control the hop-by-hop connection rather than upstream stream
/// authentication or metadata and must not be injected by callers.
fn is_forbidden_custom_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "connection"
            | "content-length"
            | "host"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

/// Validate and normalize user-supplied HTTP headers for direct stream
/// requests. Rejects invalid header syntax, CR/LF injection, oversized entries,
/// and hop-by-hop headers.
pub fn validate_custom_headers(
    headers: &BTreeMap<String, String>,
) -> CoreResult<BTreeMap<String, String>> {
    if headers.len() > MAX_CUSTOM_HEADERS {
        return Err(CoreError::validation(format!(
            "At most {MAX_CUSTOM_HEADERS} custom headers are allowed"
        )));
    }

    let mut validated = BTreeMap::new();
    let mut seen_lower = HashSet::with_capacity(headers.len());
    for (raw_key, raw_value) in headers {
        let key = raw_key.trim();
        let value = raw_value.trim();
        if key.is_empty() {
            return Err(CoreError::validation("Header name cannot be empty"));
        }
        if key.len() > MAX_HEADER_NAME_BYTES {
            return Err(CoreError::validation(format!(
                "Header name '{key}' exceeds {MAX_HEADER_NAME_BYTES} bytes"
            )));
        }
        if value.len() > MAX_HEADER_VALUE_BYTES {
            return Err(CoreError::validation(format!(
                "Header '{key}' value exceeds {MAX_HEADER_VALUE_BYTES} bytes"
            )));
        }
        if is_forbidden_custom_header(key) {
            return Err(CoreError::validation(format!(
                "Header '{key}' cannot be overridden"
            )));
        }
        if !seen_lower.insert(key.to_ascii_lowercase()) {
            return Err(CoreError::validation(format!(
                "Duplicate HTTP header '{key}'"
            )));
        }
        HeaderName::from_bytes(key.as_bytes())
            .map_err(|_| CoreError::validation(format!("Invalid HTTP header name '{key}'")))?;
        HeaderValue::from_str(value)
            .map_err(|_| CoreError::validation(format!("Invalid HTTP header value for '{key}'")))?;
        validated.insert(key.to_owned(), value.to_owned());
    }

    Ok(validated)
}

/// Merge an optional explicit `cookies` string with custom headers without
/// losing either. Any `Cookie` header already present in `headers` is preserved
/// when `cookies` is absent; when both are supplied, explicit `cookies` wins
/// over a duplicate `Cookie` entry in `headers`.
pub fn merge_cookies_into_headers(
    headers: Option<&BTreeMap<String, String>>,
    cookies: Option<&str>,
) -> CoreResult<BTreeMap<String, String>> {
    let mut merged = match headers {
        Some(map) => validate_custom_headers(map)?,
        None => BTreeMap::new(),
    };
    if let Some(raw_cookies) = cookies.map(str::trim).filter(|c| !c.is_empty()) {
        if raw_cookies.len() > MAX_HEADER_VALUE_BYTES {
            return Err(CoreError::validation(format!(
                "Cookies exceed {MAX_HEADER_VALUE_BYTES} bytes"
            )));
        }
        HeaderValue::from_str(raw_cookies)
            .map_err(|_| CoreError::validation("Invalid Cookie header value"))?;
        merged.retain(|k, _| !k.eq_ignore_ascii_case("cookie"));
        merged.insert("Cookie".to_owned(), raw_cookies.to_owned());
        if merged.len() > MAX_CUSTOM_HEADERS {
            return Err(CoreError::validation(format!(
                "At most {MAX_CUSTOM_HEADERS} custom headers are allowed"
            )));
        }
    }
    Ok(merged)
}

/// Separate any `Cookie` header from the remaining HTTP headers so download
/// engines that take `cookies` and `headers` as separate fields never emit
/// duplicate `Cookie` headers.
pub fn split_cookie_and_headers(
    headers: &BTreeMap<String, String>,
) -> (Option<String>, Vec<(String, String)>) {
    let mut cookie = None;
    let mut rest = Vec::with_capacity(headers.len());
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("cookie") {
            cookie = Some(v.clone());
        } else {
            rest.push((k.clone(), v.clone()));
        }
    }
    (cookie, rest)
}

/// Sanitize and truncate a filename stem to at most `max_bytes` UTF-8 bytes on
/// a character boundary without leaving trailing spaces or dots.
pub fn truncate_filename_stem(raw: &str, max_bytes: usize) -> String {
    let sanitized = sanitize_filename(raw);
    let cut = sanitized.floor_char_boundary(max_bytes);
    let shortened = sanitized[..cut].trim_end_matches([' ', '.']);
    if shortened.is_empty() {
        "unnamed".to_owned()
    } else {
        shortened.to_owned()
    }
}

/// Derive a safe human-readable default display name / filename stem from a
/// direct stream URL, bounded to [`MAX_DIRECT_FILENAME_STEM_BYTES`].
pub fn derive_default_download_name(url: &Url) -> String {
    let host = url.host_str().unwrap_or("stream");
    let segment = url
        .path_segments()
        .and_then(|segments| segments.rev().find(|s| !s.is_empty()));

    if let Some(raw_seg) = segment {
        let lower = raw_seg.to_ascii_lowercase();
        let stem = raw_seg
            .strip_suffix(".m3u8")
            .or_else(|| raw_seg.strip_suffix(".M3U8"))
            .or_else(|| raw_seg.strip_suffix(".m3u"))
            .or_else(|| raw_seg.strip_suffix(".M3U"))
            .or_else(|| raw_seg.strip_suffix(".flv"))
            .or_else(|| raw_seg.strip_suffix(".FLV"))
            .unwrap_or(raw_seg);

        let generic = matches!(
            lower.as_str(),
            "index.m3u8"
                | "playlist.m3u8"
                | "master.m3u8"
                | "live.m3u8"
                | "stream.m3u8"
                | "live.flv"
                | "stream.flv"
                | "index"
                | "playlist"
                | "master"
                | "live"
                | "stream"
        );
        let sanitized = sanitize_filename(stem);
        if !sanitized.is_empty() && sanitized != "unnamed" {
            let candidate = if generic {
                format!("{host}-{sanitized}")
            } else {
                sanitized
            };
            return truncate_filename_stem(&candidate, MAX_DIRECT_FILENAME_STEM_BYTES);
        }
    }

    let fallback = truncate_filename_stem(host, MAX_DIRECT_FILENAME_STEM_BYTES);
    if fallback == "unnamed" {
        "direct-download".to_owned()
    } else {
        fallback
    }
}

/// Strip query string, fragment, and credentials from a URL before logging so
/// signed CDN tokens never leak into logs.
pub fn redact_direct_url(raw: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw) else {
        return "[invalid-url]".to_owned();
    };
    let had_query = parsed.query().is_some();
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    parsed.set_query(None);
    parsed.set_fragment(None);
    if had_query {
        format!("{parsed}?[redacted]")
    } else {
        parsed.to_string()
    }
}

/// Cross-layer port allowing the Layer 2 direct-download orchestrator to
/// enqueue a post-processing DAG from a saved pipeline preset without taking a
/// crate dependency on `srec-pipeline`.
#[async_trait]
pub trait DirectDownloadPipelinePort: Send + Sync {
    /// Verify that `preset_id` refers to an existing saved workflow with a
    /// valid DAG definition before a direct download starts.
    async fn validate_preset(&self, preset_id: &str) -> CoreResult<()>;

    /// Enqueue the saved pipeline preset (`preset_id`) for `output_paths` and
    /// return the created DAG execution ID.
    async fn enqueue_for_direct_download(
        &self,
        download_id: &str,
        download_name: &str,
        preset_id: &str,
        output_paths: Vec<String>,
    ) -> CoreResult<String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_direct_url_hides_query_and_credentials() {
        assert_eq!(
            redact_direct_url(
                "https://user:pass@cdn.example.com/live/ch1.flv?auth_key=secret#frag"
            ),
            "https://cdn.example.com/live/ch1.flv?[redacted]"
        );
    }
}
