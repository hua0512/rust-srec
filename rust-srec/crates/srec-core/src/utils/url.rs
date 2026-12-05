//! URL helpers.

use url::Url;

/// Log only the origin. Paths and even query keys can contain signed material.
/// Relative and malformed URIs have no safe origin to retain.
pub fn redact_url_for_log(input: &str) -> String {
    match Url::parse(input) {
        Ok(url) if url.has_host() => format!("{}/[redacted]", url.origin().ascii_serialization()),
        _ => "[redacted URI]".to_owned(),
    }
}

/// Extracts the `host[:port]` part from an absolute http(s) URL.
///
/// Returns `None` when the URL is not absolute http(s) or has no host.
pub fn extract_host(url: &str) -> Option<String> {
    // Accept only absolute http(s) URLs.
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;

    // host[:port] is until first '/', '?', or '#'.
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let mut host_port = &rest[..end];

    // Strip potential userinfo (user:pass@host).
    if let Some(at) = host_port.rfind('@') {
        host_port = &host_port[at + 1..];
    }

    if host_port.is_empty() {
        None
    } else {
        Some(host_port.to_string())
    }
}

/// Validate and normalize an optional public Web UI base URL (such as
/// `https://srec.example.com` or `https://example.com/srec`).
///
/// Blank input returns `Ok(None)`. Non-empty input must use `http` or `https`,
/// specify a host, and omit embedded credentials, query parameters, and
/// fragments. Trailing slashes are removed so callers can append `/path`.
pub fn normalize_public_url(input: &str) -> Result<Option<String>, &'static str> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed = Url::parse(trimmed).map_err(|_| "public_url must be a valid http(s) URL")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("public_url must use http or https");
    }
    if !parsed.has_host() {
        return Err("public_url must include a host");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("public_url must not include embedded credentials");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("public_url must not include query parameters or fragments");
    }
    Ok(Some(parsed.as_str().trim_end_matches('/').to_owned()))
}

/// Whether `input` is accepted by Telegram's `InlineKeyboardButton.url` validation.
///
/// Telegram rejects non-http(s) schemes, embedded credentials, `localhost`,
/// single-label hostnames, and loopback/unspecified IP addresses with HTTP 400.
pub fn is_telegram_button_url(input: &str) -> bool {
    let Ok(parsed) = Url::parse(input.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Domain(domain)) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            !lower.is_empty()
                && lower != "localhost"
                && !lower.ends_with(".localhost")
                && lower.contains('.')
        }
        Some(url::Host::Ipv4(ip)) => !ip.is_loopback() && !ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => !ip.is_loopback() && !ip.is_unspecified(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_host_and_port() {
        assert_eq!(
            extract_host("https://cdn.example.com:8443/path?x=1"),
            Some("cdn.example.com:8443".to_string())
        );
        // Userinfo never reaches the host.
        assert_eq!(
            extract_host("https://user:pass@cdn.example.com/live"),
            Some("cdn.example.com".to_string())
        );
    }

    #[test]
    fn normalizes_and_rejects_public_urls() {
        assert_eq!(normalize_public_url("   "), Ok(None));
        assert_eq!(
            normalize_public_url(" https://srec.example.com/ "),
            Ok(Some("https://srec.example.com".to_string()))
        );
        assert_eq!(
            normalize_public_url("https://example.com/srec///"),
            Ok(Some("https://example.com/srec".to_string()))
        );
        for invalid in [
            "ftp://srec.example.com",
            "javascript:alert(1)",
            "https://user:pass@srec.example.com",
            "https://srec.example.com?token=1",
            "https://srec.example.com#section",
            "not-a-url",
        ] {
            assert!(normalize_public_url(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn filters_urls_accepted_by_telegram_inline_buttons() {
        for allowed in [
            "https://srec.example.com/sessions/1",
            "http://192.168.1.10:15275/sessions/1",
            "https://[2001:db8::1]/sessions/1",
        ] {
            assert!(is_telegram_button_url(allowed), "{allowed}");
        }
        for rejected in [
            "http://localhost:15275/sessions/1",
            "http://app.localhost/sessions/1",
            "http://rust-srec:15275/sessions/1",
            "http://127.0.0.1:15275/sessions/1",
            "http://0.0.0.0:15275/sessions/1",
            "http://[::1]:15275/sessions/1",
            "http://[::]:15275/sessions/1",
            "https://user:pass@srec.example.com/sessions/1",
            "ftp://srec.example.com/sessions/1",
        ] {
            assert!(!is_telegram_button_url(rejected), "{rejected}");
        }
    }
}
