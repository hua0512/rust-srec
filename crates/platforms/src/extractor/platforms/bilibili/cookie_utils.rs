//! Bilibili cookie and credential utilities.
//!
//! This module provides helper functions for working with Bilibili cookies.

use std::collections::HashMap;

/// Extract a specific cookie value from a cookie string.
///
/// # Example
/// ```
/// use platforms_parser::extractor::platforms::bilibili::cookie_utils::extract_cookie_value;
///
/// let cookies = "SESSDATA=abc123; bili_jct=xyz789";
/// assert_eq!(extract_cookie_value(cookies, "SESSDATA"), Some("abc123".to_string()));
/// ```
pub fn extract_cookie_value(cookies: &str, name: &str) -> Option<String> {
    for cookie in cookies.split(';') {
        let parts: Vec<&str> = cookie.trim().splitn(2, '=').collect();
        if parts.len() == 2 && parts[0] == name {
            return Some(parts[1].to_string());
        }
    }
    None
}

/// Rebuild cookie string with updated values while preserving priority ordering.
///
/// Priority cookies (SESSDATA, bili_jct, DedeUserID, DedeUserID__ckMd5) come first.
pub fn rebuild_cookies(original: &str, updates: &HashMap<String, String>) -> String {
    let mut cookie_map: HashMap<String, String> = HashMap::new();

    // Parse original cookies
    for cookie in original.split(';') {
        let parts: Vec<&str> = cookie.trim().splitn(2, '=').collect();
        if parts.len() == 2 {
            cookie_map.insert(parts[0].to_string(), parts[1].to_string());
        }
    }

    // Apply updates
    for (key, value) in updates {
        cookie_map.insert(key.clone(), value.clone());
    }

    // Rebuild string - ensure important cookies come first
    let priority_cookies = ["SESSDATA", "bili_jct", "DedeUserID", "DedeUserID__ckMd5"];
    let mut result = Vec::new();

    for key in priority_cookies {
        if let Some(value) = cookie_map.remove(key) {
            result.push(format!("{}={}", key, value));
        }
    }

    // Add remaining cookies
    for (key, value) in cookie_map {
        result.push(format!("{}={}", key, value));
    }

    result.join("; ")
}

/// Name under which a cookie string may carry the refresh_token.
const REFRESH_TOKEN_KEY: &str = "refresh_token";

/// Remove refresh_token from a cookie string (for sending to API).
///
/// Since refresh_token is not a real HTTP cookie, it should be removed
/// before using the cookie string for API requests.
pub fn strip_refresh_token(cookies: &str) -> String {
    cookies
        .split(';')
        .filter_map(|part| {
            let parts: Vec<&str> = part.trim().splitn(2, '=').collect();
            if parts.len() == 2 && parts[0] != REFRESH_TOKEN_KEY {
                Some(format!("{}={}", parts[0], parts[1]))
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// API URLs for Bilibili credential management.
pub mod urls {
    /// NAV API for validation
    pub const NAV: &str = "https://api.bilibili.com/x/web-interface/nav";
    /// Live user info API (requires authenticated cookies)
    pub const USER_INFO: &str =
        "https://api.live.bilibili.com/xlive/web-ucenter/user/get_user_info";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rebuild_cookies() {
        let original = "SESSDATA=old; bili_jct=old; other=value";
        let mut updates = HashMap::new();
        updates.insert("SESSDATA".to_string(), "new".to_string());
        updates.insert("bili_jct".to_string(), "new".to_string());

        let result = rebuild_cookies(original, &updates);

        // Should contain new values
        assert!(result.contains("SESSDATA=new"));
        assert!(result.contains("bili_jct=new"));
        assert!(result.contains("other=value"));
    }
}
