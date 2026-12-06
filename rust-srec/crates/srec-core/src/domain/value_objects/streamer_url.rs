//! Streamer URL value object.

use serde::{Deserialize, Serialize};

use crate::CoreError as Error;

/// `platform_config.platform_name` of the pseudo-platform, seeded as
/// `platform-streamlink`, that hosts every URL no built-in extractor claims but
/// the `streamlink` CLI can handle.
pub const STREAMLINK_PLATFORM: &str = "streamlink";

/// Whether `platform_name` names the Streamlink pseudo-platform. Callers pass
/// both stored lowercase names and the capitalised names URL detection reports.
pub fn is_streamlink_platform(platform_name: &str) -> bool {
    platform_name.eq_ignore_ascii_case(STREAMLINK_PLATFORM)
}

/// A validated streamer URL.
///
/// This value object ensures that streamer URLs are valid and provides
/// utilities for extracting platform information.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StreamerUrl(String);

impl StreamerUrl {
    /// Prepend `https://` when user input looks like a scheme-less domain URL
    /// (such as `live.bilibili.com/12345` or `//live.bilibili.com/12345`).
    ///
    /// Inputs that already carry a scheme (`http://`, `https://`, `ftp://`,
    /// `javascript:...`), contain whitespace or credentials, or do not start
    /// with a multi-label domain name are returned trimmed without adding a
    /// scheme so [`StreamerUrl::new`] still rejects malformed addresses.
    pub fn normalize_user_input(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
            return trimmed.to_owned();
        }
        let before_delim = trimmed
            .split(&['/', '?', '#'][..])
            .next()
            .unwrap_or_default();
        if before_delim.ends_with(':')
            && trimmed
                .get(before_delim.len()..)
                .is_some_and(|rest| rest.starts_with("//"))
        {
            return trimmed.to_owned();
        }
        let candidate = trimmed.strip_prefix("//").unwrap_or(trimmed);
        if candidate.is_empty() || candidate.starts_with('/') {
            return trimmed.to_owned();
        }
        let authority = candidate
            .split(&['/', '?', '#'][..])
            .next()
            .unwrap_or_default();
        if authority.contains('@') {
            return trimmed.to_owned();
        }
        let host = match authority.split_once(':') {
            Some((host, port)) => {
                if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                    return trimmed.to_owned();
                }
                host
            }
            None => authority,
        };
        if is_plausible_domain_host(host) {
            format!("https://{candidate}")
        } else {
            trimmed.to_owned()
        }
    }

    /// Create a new StreamerUrl from a string, validating it.
    pub fn new(url: impl Into<String>) -> Result<Self, Error> {
        let url = url.into();
        Self::validate(&url)?;
        Ok(Self(Self::normalize(&url)))
    }

    /// Get the URL as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Extract the channel/room identifier from the URL.
    pub fn channel_id(&self) -> Option<String> {
        // For simple cases, we can try to extract from the URL path.
        // However, some platforms might have complex URLs.
        // Ideally, we'd use the platform regexes to capture the ID if they have capture groups.
        // But for now, we'll strip trailing slashes and take the last segment,
        // which works for Twitch, Huya, etc.
        let url = self.0.trim_end_matches('/');
        url.rsplit('/').next().map(|s| s.to_string())
    }

    /// Validate a URL string.
    fn validate(url: &str) -> Result<(), Error> {
        if url.is_empty() {
            return Err(Error::validation("URL cannot be empty"));
        }

        // Basic URL validation
        let Some(rest) = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
        else {
            return Err(Error::validation("URL must start with http:// or https://"));
        };
        if rest.is_empty() || rest.starts_with('/') {
            return Err(Error::validation("URL must include a non-empty host"));
        }

        // Check for valid characters
        if url.contains(char::is_whitespace) {
            return Err(Error::validation("URL cannot contain whitespace"));
        }

        let parsed = url::Url::parse(url).map_err(|_| Error::validation("URL is malformed"))?;
        if parsed.host_str().is_none_or(|host| host.is_empty()) {
            return Err(Error::validation("URL must include a non-empty host"));
        }

        Ok(())
    }

    /// Normalize a URL (remove trailing slashes, lowercase domain).
    fn normalize(url: &str) -> String {
        let url = url.trim_end_matches('/');

        // Find the end of the domain part
        if let Some(pos) = url.find("://") {
            let (scheme, rest) = url.split_at(pos + 3);
            if let Some(path_start) = rest.find('/') {
                let (domain, path) = rest.split_at(path_start);
                format!("{}{}{}", scheme, domain.to_lowercase(), path)
            } else {
                format!("{}{}", scheme, rest.to_lowercase())
            }
        } else {
            url.to_string()
        }
    }
}

impl std::fmt::Display for StreamerUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl AsRef<str> for StreamerUrl {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<StreamerUrl> for String {
    fn from(url: StreamerUrl) -> Self {
        url.0
    }
}

fn is_plausible_domain_host(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    if !host.contains('.') || !host.bytes().any(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_url_normalization() {
        let url = StreamerUrl::new("https://WWW.TWITCH.TV/Streamer123/").unwrap();
        assert_eq!(url.as_str(), "https://www.twitch.tv/Streamer123");
    }

    #[test]
    fn normalize_user_input_prepends_https_only_for_schemeless_domains() {
        for (input, expected) in [
            (
                "live.bilibili.com/4063253",
                "https://live.bilibili.com/4063253",
            ),
            (
                "  live.bilibili.com/4063253  ",
                "https://live.bilibili.com/4063253",
            ),
            (
                "//live.bilibili.com/4063253",
                "https://live.bilibili.com/4063253",
            ),
            ("twitch.tv/SomeOne", "https://twitch.tv/SomeOne"),
            ("example.com:8443/live", "https://example.com:8443/live"),
            (
                "example.com/watch?next=https://other.com",
                "https://example.com/watch?next=https://other.com",
            ),
            ("example.com../live", "example.com../live"),
            (
                "https://LIVE.BILIBILI.COM/5050",
                "https://LIVE.BILIBILI.COM/5050",
            ),
            ("http://live.bilibili.com/6", "http://live.bilibili.com/6"),
            ("ftp://live.bilibili.com/6", "ftp://live.bilibili.com/6"),
            ("javascript:alert(1)", "javascript:alert(1)"),
            ("not-a-url", "not-a-url"),
            ("12345", "12345"),
            ("127.0.0.1/live", "127.0.0.1/live"),
            ("/live/123", "/live/123"),
            ("live.bilibili.com/1 2", "live.bilibili.com/1 2"),
            (
                "user:pass@live.bilibili.com/6",
                "user:pass@live.bilibili.com/6",
            ),
        ] {
            assert_eq!(
                StreamerUrl::normalize_user_input(input),
                expected,
                "input={input:?}"
            );
        }
    }
}
