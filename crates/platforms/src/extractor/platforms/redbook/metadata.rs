use serde::{Deserialize, Serialize};

use crate::media::PlatformMetadata;

const PLATFORM_NAME: &str = "redbook";
const USER_ID_HEX_LEN: usize = 24;

#[derive(Debug, Deserialize, Serialize)]
struct RedBookMetadataV1 {
    /// Canonical URL source key (case-preserving for Base62 short codes and room IDs).
    source_key: String,
    /// Verified lowercase 24-hex Xiaohongshu broadcaster `user_id`.
    user_id: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DeeplinkInfo {
    pub(crate) room_id: Option<String>,
    pub(crate) host_id: Option<String>,
    pub(crate) host_nickname: Option<String>,
    pub(crate) host_avatar: Option<String>,
    pub(crate) flv_url: Option<String>,
}

pub(crate) fn valid_room_id(room_id: &str) -> bool {
    !room_id.is_empty()
        && room_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Validates and lowercases a 24-character hexadecimal Xiaohongshu `user_id`.
pub fn canonical_user_id(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (trimmed.len() == USER_ID_HEX_LEN && trimmed.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| trimmed.to_ascii_lowercase())
}

pub(crate) fn parse_normalized_url(raw: &str) -> Option<reqwest::Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("://") {
        reqwest::Url::parse(trimmed).ok()
    } else {
        reqwest::Url::parse(&format!("https://{trimmed}")).ok()
    }
}

pub(crate) fn is_short_link_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "xhslink.com" | "www.xhslink.com" | "xhslink.cn" | "www.xhslink.cn"
    )
}

pub(crate) fn is_livestream_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "www.xiaohongshu.com"
            | "xiaohongshu.com"
            | "live-room.xiaohongshu.com"
            | "www.rednote.com"
            | "rednote.com"
    )
}

fn is_profile_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "www.xiaohongshu.com" | "xiaohongshu.com" | "www.rednote.com" | "rednote.com"
    )
}

/// Extracts the lowercased 24-hex `user_id` from a Xiaohongshu or RedNote profile URL.
pub fn extract_profile_user_id(url: &str) -> Option<String> {
    let parsed = parse_normalized_url(url)?;
    let host = parsed.host_str()?;
    if !is_profile_host(host) {
        return None;
    }
    let rest = parsed.path().strip_prefix("/user/profile/")?;
    let uid = rest.trim_end_matches('/');
    if uid.contains('/') {
        return None;
    }
    canonical_user_id(uid)
}

/// Extracts `(room_id, optional_host_id)` from a trusted livestream URL.
///
/// Reads `host_id`, `emceeUserId`, or `anchor_id` from query parameters and
/// strictly ignores `appuid` (which identifies the sharer rather than the host).
pub(crate) fn parse_room_from_url(url: &reqwest::Url) -> Option<(String, Option<String>)> {
    let host = url.host_str()?;
    if !is_livestream_host(host) {
        return None;
    }
    let path = url
        .path()
        .strip_prefix("/hina/livestream/")
        .or_else(|| url.path().strip_prefix("/livestream/"))?
        .trim_end_matches('/');
    // App share links can insert a dynamic route before the room ID.
    let room_id = match path.split_once('/') {
        Some((route, room_id)) if route.starts_with("dynpath") && valid_room_id(route) => room_id,
        Some(_) => return None,
        None => path,
    };
    if !valid_room_id(room_id) {
        return None;
    }
    let host_id = host_id_from_query(url);
    Some((room_id.to_owned(), host_id))
}

fn host_id_from_query(url: &reqwest::Url) -> Option<String> {
    let mut fallback_emcee = None;
    let mut fallback_anchor = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "host_id" => {
                if let Some(uid) = canonical_user_id(&value) {
                    return Some(uid);
                }
            }
            "emceeUserId" if fallback_emcee.is_none() => {
                fallback_emcee = canonical_user_id(&value);
            }
            "anchor_id" if fallback_anchor.is_none() => {
                fallback_anchor = canonical_user_id(&value);
            }
            _ => {}
        }
    }
    fallback_emcee.or(fallback_anchor)
}

/// Parses an `xhsdiscover://` or `qnpr8hbhw393f9://` live deeplink.
///
/// Strictly ignores `appuid`, which identifies the user who shared the link.
pub(crate) fn parse_deeplink(link: &str) -> DeeplinkInfo {
    let trimmed = link.trim();
    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return DeeplinkInfo::default();
    };
    if !matches!(
        parsed.scheme().to_ascii_lowercase().as_str(),
        "xhsdiscover" | "qnpr8hbhw393f9"
    ) {
        return DeeplinkInfo::default();
    }

    let mut info = DeeplinkInfo {
        host_id: host_id_from_query(&parsed),
        ..DeeplinkInfo::default()
    };
    let mut fallback_play_url = None;
    for (key, value) in parsed.query_pairs() {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.as_ref() {
            "room_id" if info.room_id.is_none() && valid_room_id(value) => {
                info.room_id = Some(value.to_owned());
            }
            "host_nickname" if info.host_nickname.is_none() => {
                info.host_nickname = Some(value.to_owned());
            }
            "host_avatar" if info.host_avatar.is_none() => {
                info.host_avatar = Some(value.to_owned());
            }
            "flvUrl" if info.flv_url.is_none() && is_http_stream_url(value) => {
                info.flv_url = Some(value.to_owned());
            }
            "play_url" if fallback_play_url.is_none() && is_http_stream_url(value) => {
                fallback_play_url = Some(value.to_owned());
            }
            _ => {}
        }
    }
    if info.flv_url.is_none() {
        info.flv_url = fallback_play_url;
    }
    info
}

fn is_http_stream_url(raw: &str) -> bool {
    reqwest::Url::parse(raw)
        .ok()
        .is_some_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// Parses a short link URL into its canonical `short:{kind}/{code}` key,
/// preserving the exact ASCII case of Base62 `{code}`.
pub(crate) fn canonical_short_link_key(url: &str) -> Option<String> {
    let parsed = parse_normalized_url(url)?;
    let host = parsed.host_str()?;
    if !is_short_link_host(host) {
        return None;
    }
    let path = parsed.path().trim_matches('/');
    let (kind, code) = path.split_once('/')?;
    if code.contains('/') || !valid_room_id(code) {
        return None;
    }
    let kind_lower = kind.to_ascii_lowercase();
    if !matches!(kind_lower.as_str(), "m" | "o" | "a" | "n") {
        return None;
    }
    Some(format!("short:{kind_lower}/{code}"))
}

/// Canonical URL key binding persisted RedBook `PlatformMetadata` to the
/// streamer URL that produced it.
///
/// Preserves exact ASCII case for Base62 short codes and room IDs, while
/// lowercasing hosts, short-link types, and 24-hex profile IDs.
pub(crate) fn canonical_source_key(url: &str) -> Option<String> {
    if let Some(uid) = extract_profile_user_id(url) {
        return Some(format!("profile:{uid}"));
    }
    if let Some(short_key) = canonical_short_link_key(url) {
        return Some(short_key);
    }
    let parsed = parse_normalized_url(url)?;
    let (room_id, _) = parse_room_from_url(&parsed)?;
    Some(format!("room:{room_id}"))
}

/// Builds versioned RedBook identity metadata when `url` has a canonical source
/// key and `user_id` is a valid 24-hex Xiaohongshu user ID.
pub(super) fn metadata(url: &str, user_id: &str) -> Option<PlatformMetadata> {
    let identity = RedBookMetadataV1 {
        source_key: canonical_source_key(url)?,
        user_id: canonical_user_id(user_id)?,
    };
    Some(PlatformMetadata {
        platform: PLATFORM_NAME.to_owned(),
        schema_version: 1,
        data: serde_json::json!(identity),
    })
}

/// Returns the verified broadcaster `user_id` from RedBook `PlatformMetadata`
/// when it matches `url`'s canonical source key, or `None` for another
/// platform, unsupported schema version, mismatched source key, or invalid ID.
pub fn metadata_user_id(url: &str, metadata: &PlatformMetadata) -> Option<String> {
    if metadata.platform != PLATFORM_NAME || metadata.schema_version != 1 {
        return None;
    }
    let expected_key = canonical_source_key(url)?;
    let identity = RedBookMetadataV1::deserialize(&metadata.data).ok()?;
    if identity.source_key != expected_key {
        return None;
    }
    canonical_user_id(&identity.user_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UID_UPPER: &str = "5C0A7ED2000000000701D3BD";
    const UID_LOWER: &str = "5c0a7ed2000000000701d3bd";
    const SHARER_UID: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn round_trips_short_livestream_and_profile_keys_with_base62_case_preservation() {
        let short_meta =
            metadata("https://XHSLINK.COM/M/AbCd123_xY?from=share", UID_UPPER).unwrap();
        assert_eq!(short_meta.platform, "redbook");
        assert_eq!(short_meta.schema_version, 1);
        assert_eq!(
            short_meta.data,
            serde_json::json!({
                "source_key": "short:m/AbCd123_xY",
                "user_id": UID_LOWER,
            })
        );
        // Same Base62 code with different host/kind casing matches.
        assert_eq!(
            metadata_user_id("https://xhslink.cn/m/AbCd123_xY/", &short_meta).as_deref(),
            Some(UID_LOWER)
        );
        // Different Base62 code casing must not collide.
        assert_eq!(
            metadata_user_id("https://xhslink.com/m/abcd123_xy", &short_meta),
            None
        );

        let room_meta = metadata(
            "https://www.rednote.com/hina/livestream/dynpathTest/570574639368374994?foo=1",
            UID_LOWER,
        )
        .unwrap();
        assert_eq!(room_meta.data["source_key"], "room:570574639368374994");
        for equivalent in [
            "https://www.xiaohongshu.com/livestream/570574639368374994",
            "https://live-room.xiaohongshu.com/livestream/dynpathExample/570574639368374994?source=share_out_of_app",
            "https://www.xiaohongshu.com/hina/livestream/570574639368374994/",
        ] {
            assert_eq!(
                metadata_user_id(equivalent, &room_meta).as_deref(),
                Some(UID_LOWER),
                "{equivalent}"
            );
        }

        let profile_url = format!("https://www.rednote.com/user/profile/{UID_UPPER}?xsec=1");
        assert_eq!(
            extract_profile_user_id(&profile_url).as_deref(),
            Some(UID_LOWER)
        );
        let profile_meta = metadata(&profile_url, UID_UPPER).unwrap();
        assert_eq!(
            metadata_user_id(
                &format!("https://www.xiaohongshu.com/user/profile/{UID_LOWER}/"),
                &profile_meta
            )
            .as_deref(),
            Some(UID_LOWER)
        );
    }

    #[test]
    fn rejects_invalid_user_ids_mismatched_urls_and_wrong_metadata_envelope() {
        for bad_uid in [
            "",
            "123",
            "5c0a7ed2000000000701d3b",
            "5c0a7ed2000000000701d3bzz",
            "zzzzzzzzzzzzzzzzzzzzzzzz",
        ] {
            assert!(
                metadata("https://xhslink.com/m/abc", bad_uid).is_none(),
                "{bad_uid}"
            );
        }
        for bad_url in [
            "https://xhslink.com/z/abc",
            "https://xhslink.com/m/abc/extra",
            "https://www.xiaohongshu.com/livestream/",
            "https://www.xiaohongshu.com/livestream/room123/extra",
            "https://www.xiaohongshu.com/livestream/dynpathExample/room123/extra",
            "https://www.xiaohongshu.com/livestream/room%2F123",
            "https://example.invalid/livestream/123456",
            "https://www.xiaohongshu.com/user/profile/not-hex",
            "https://www.xiaohongshu.com/user/profile/5c0a7ed2000000000701d3bd/extra",
        ] {
            assert!(metadata(bad_url, UID_LOWER).is_none(), "{bad_url}");
        }

        let valid = metadata("https://xhslink.com/m/abc", UID_LOWER).unwrap();
        assert_eq!(
            metadata_user_id(
                "https://xhslink.com/m/abc",
                &PlatformMetadata {
                    platform: "douyu".to_owned(),
                    ..valid.clone()
                }
            ),
            None
        );
        assert_eq!(
            metadata_user_id(
                "https://xhslink.com/m/abc",
                &PlatformMetadata {
                    schema_version: 2,
                    ..valid.clone()
                }
            ),
            None
        );
        assert_eq!(metadata_user_id("https://xhslink.com/o/abc", &valid), None);
    }

    #[test]
    fn deeplink_and_room_url_ignore_sharer_appuid() {
        let deeplink = format!(
            "xhsdiscover://live_audience?room_id=570574639368374994&appuid={SHARER_UID}&host_id={UID_UPPER}&host_nickname=Host&flvUrl=http%3A%2F%2Flive.xhscdn.com%2Flive%2F570574639368374994.flv"
        );
        let parsed = parse_deeplink(&deeplink);
        assert_eq!(parsed.room_id.as_deref(), Some("570574639368374994"));
        assert_eq!(parsed.host_id.as_deref(), Some(UID_LOWER));
        assert_eq!(parsed.host_nickname.as_deref(), Some("Host"));
        assert_eq!(
            parsed.flv_url.as_deref(),
            Some("http://live.xhscdn.com/live/570574639368374994.flv")
        );

        let sharer_only = format!(
            "qnpr8hbhw393f9://live_audience?room_id=570574639368374994&appuid={SHARER_UID}"
        );
        assert_eq!(parse_deeplink(&sharer_only).host_id, None);

        let room_url = reqwest::Url::parse(&format!(
            "https://www.xiaohongshu.com/livestream/570574639368374994?appuid={SHARER_UID}&emceeUserId={UID_UPPER}"
        ))
        .unwrap();
        assert_eq!(
            parse_room_from_url(&room_url),
            Some(("570574639368374994".to_owned(), Some(UID_LOWER.to_owned())))
        );

        let room_sharer_only = reqwest::Url::parse(&format!(
            "https://www.xiaohongshu.com/livestream/570574639368374994?appuid={SHARER_UID}"
        ))
        .unwrap();
        assert_eq!(
            parse_room_from_url(&room_sharer_only),
            Some(("570574639368374994".to_owned(), None))
        );
    }
}
