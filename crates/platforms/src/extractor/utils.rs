use std::collections::HashMap;

use regex::Regex;
use serde::de::{Deserialize, DeserializeOwned, Deserializer};
use serde_json::Value;

use crate::extractor::error::ExtractorError;

#[inline]
pub fn capture_group_1<'a>(re: &Regex, input: &'a str) -> Option<&'a str> {
    re.captures(input)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str())
}

#[inline]
pub fn capture_group_1_owned(re: &Regex, input: &str) -> Option<String> {
    capture_group_1(re, input).map(ToOwned::to_owned)
}

#[inline]
pub fn capture_group_1_or_invalid_url<'a>(
    re: &Regex,
    input: &'a str,
) -> Result<&'a str, ExtractorError> {
    capture_group_1(re, input).ok_or_else(|| ExtractorError::InvalidUrl(input.to_string()))
}

#[inline]
pub fn extras_get_str<'a>(extras: Option<&'a Value>, key: &str) -> Option<&'a str> {
    extras.and_then(|e| e.get(key)).and_then(|v| v.as_str())
}

/// Like [`extras_get_str`], for options where an empty text means the option is not set.
#[inline]
pub fn extras_get_non_empty_str<'a>(extras: Option<&'a Value>, key: &str) -> Option<&'a str> {
    extras_get_str(extras, key).filter(|value| !value.is_empty())
}

#[inline]
pub fn extras_get_bool(extras: Option<&Value>, key: &str) -> Option<bool> {
    extras.and_then(|e| e.get(key)).and_then(|v| {
        if let Some(b) = v.as_bool() {
            Some(b)
        } else if let Some(s) = v.as_str() {
            s.parse::<bool>().ok()
        } else {
            None
        }
    })
}

#[inline]
pub fn extras_get_i64(extras: Option<&Value>, key: &str) -> Option<i64> {
    extras.and_then(|e| e.get(key)).and_then(|v| {
        if let Some(n) = v.as_i64() {
            Some(n)
        } else if let Some(s) = v.as_str() {
            s.parse::<i64>().ok()
        } else {
            None
        }
    })
}

#[inline]
pub fn extras_get_u64(extras: Option<&Value>, key: &str) -> Option<u64> {
    extras.and_then(|e| e.get(key)).and_then(|v| {
        if let Some(n) = v.as_u64() {
            Some(n)
        } else if let Some(s) = v.as_str() {
            s.parse::<u64>().ok()
        } else {
            None
        }
    })
}

/// Reads a field that recording does not depend on. A value of an unexpected
/// type counts as missing, so a site that changes the field cannot make the
/// whole reply unreadable. Combine it with `default` for a missing field.
pub(crate) fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(T::deserialize(Value::deserialize(deserializer)?).ok())
}

/// The category list of a [`MediaInfo`](crate::media::MediaInfo) from the names
/// a site sends: trimmed, without empty names and repeats.
pub(crate) fn category_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<Vec<String>> {
    let mut categories: Vec<String> = Vec::new();
    for name in names {
        let name = name.trim();
        if !name.is_empty() && !categories.iter().any(|known| known == name) {
            categories.push(name.to_owned());
        }
    }
    (!categories.is_empty()).then_some(categories)
}

/// Returns whether a `Cookie` header contains a non-empty value for `name`.
pub(crate) fn has_cookie(input: &str, name: &str) -> bool {
    input.split(';').any(|part| {
        part.split_once('=')
            .is_some_and(|(k, v)| k.trim() == name && !v.trim().is_empty())
    })
}

/// Parse a Cookie header (`a=1; b=2`) into ordered name/value pairs.
///
/// Empty names/values are dropped. Order of first appearance is preserved.
pub fn parse_cookie_header(input: &str) -> Vec<(String, String)> {
    input
        .split(';')
        .filter_map(|part| {
            let part = part.trim();
            if part.is_empty() {
                return None;
            }
            let mut kv = part.splitn(2, '=');
            let name = kv.next()?.trim();
            let value = kv.next()?.trim();
            if name.is_empty() || value.is_empty() {
                return None;
            }
            Some((name.to_string(), value.to_string()))
        })
        .collect()
}

/// Merge Cookie headers. Pairs in `extra` override same-named pairs in `base`.
///
/// Order: base cookies first (with overrides applied in place), then any new
/// names from `extra`. Empty inputs are treated as absent.
pub fn merge_cookie_headers(base: Option<&str>, extra: Option<&str>) -> Option<String> {
    let base = base.map(str::trim).filter(|s| !s.is_empty());
    let extra = extra.map(str::trim).filter(|s| !s.is_empty());

    match (base, extra) {
        (None, None) => None,
        (Some(base), None) => Some(base.to_string()),
        (None, Some(extra)) => Some(extra.to_string()),
        (Some(base), Some(extra)) => {
            let mut parts = parse_cookie_header(base);
            let mut index_by_name: HashMap<String, usize> = HashMap::with_capacity(parts.len());
            for (idx, (name, _)) in parts.iter().enumerate() {
                index_by_name.insert(name.clone(), idx);
            }

            for (name, value) in parse_cookie_header(extra) {
                if let Some(&existing_idx) = index_by_name.get(&name) {
                    parts[existing_idx].1 = value;
                } else {
                    let idx = parts.len();
                    parts.push((name.clone(), value));
                    index_by_name.insert(name, idx);
                }
            }

            Some(
                parts
                    .into_iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        }
    }
}

/// Convenience for non-optional cookie strings (empty string = absent).
#[inline]
pub fn merge_cookie_header_strs(base: &str, extra: &str) -> String {
    merge_cookie_headers(Some(base), Some(extra)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenient_field_of_an_unexpected_type_counts_as_missing() {
        #[derive(serde::Deserialize)]
        struct Reply {
            title: String,
            #[serde(default, deserialize_with = "lenient")]
            viewers: Option<u64>,
        }

        for (json, viewers) in [
            (r#"{"title":"a","viewers":7}"#, Some(7)),
            (r#"{"title":"a","viewers":"7k"}"#, None),
            (r#"{"title":"a","viewers":{"total":7}}"#, None),
            (r#"{"title":"a","viewers":null}"#, None),
            (r#"{"title":"a"}"#, None),
        ] {
            let reply: Reply = serde_json::from_str(json).unwrap();
            assert_eq!(reply.title, "a");
            assert_eq!(reply.viewers, viewers, "{json}");
        }
    }

    #[test]
    fn test_merge_cookie_headers_ignores_empty_parts() {
        let base = "a=1; ; b=2; invalid";
        let extra = "b=3; c=4; =nope; d=";
        assert_eq!(
            merge_cookie_headers(Some(base), Some(extra)).as_deref(),
            Some("a=1; b=3; c=4")
        );
    }
}
