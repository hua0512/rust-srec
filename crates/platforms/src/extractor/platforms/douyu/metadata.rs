use serde::{Deserialize, Serialize};

use crate::media::PlatformMetadata;

use super::URL_REGEX;

#[derive(Deserialize, Serialize)]
pub(super) struct DouyuMetadataV1 {
    /// Canonical numeric room segment captured by `URL_REGEX` (may be a short/vanity ID).
    pub room_key: String,
    /// Authoritative positive numeric `room_id` in canonical decimal form.
    /// Stored as a string so 64-bit IDs survive JSON consumers limited to 53-bit integers.
    pub room_id: String,
}

fn parse_positive_u64(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<u64>().ok().filter(|&id| id > 0)
}

pub(super) fn parse_canonical_room_id(value: &str) -> Option<u64> {
    if value.starts_with('0') {
        return None;
    }
    parse_positive_u64(value)
}

pub(super) fn canonical_room_key(url: &str) -> Option<String> {
    let raw = URL_REGEX.captures(url)?.get(1)?.as_str();
    parse_positive_u64(raw).map(|id| id.to_string())
}

/// Builds versioned Douyu identity metadata when `url` has a valid room segment
/// and `room_id` is strictly positive.
pub(super) fn metadata(url: &str, room_id: u64) -> Option<PlatformMetadata> {
    if room_id == 0 {
        return None;
    }
    let identity = DouyuMetadataV1 {
        room_key: canonical_room_key(url)?,
        room_id: room_id.to_string(),
    };
    Some(PlatformMetadata {
        platform: "douyu".to_owned(),
        schema_version: 1,
        data: serde_json::json!(identity),
    })
}

/// Returns the verified authoritative `room_id` from Douyu `PlatformMetadata`
/// when it matches `url`'s room key, or `None` for another platform, unsupported
/// schema version, mismatched room key, or invalid room ID.
pub fn metadata_room_id(url: &str, metadata: &PlatformMetadata) -> Option<u64> {
    if metadata.platform != "douyu" || metadata.schema_version != 1 {
        return None;
    }
    let expected_room_key = canonical_room_key(url)?;
    let identity = DouyuMetadataV1::deserialize(&metadata.data).ok()?;
    if identity.room_key != expected_room_key {
        return None;
    }
    parse_canonical_room_id(&identity.room_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_vanity_and_large_room_ids() {
        let written = metadata("https://www.douyu.com/6657?from=home", 6_979_222)
            .expect("valid vanity room metadata");
        assert_eq!(written.platform, "douyu");
        assert_eq!(written.schema_version, 1);
        assert_eq!(
            written.data,
            serde_json::json!({
                "room_key": "6657",
                "room_id": "6979222",
            })
        );
        assert_eq!(
            metadata_room_id("https://douyu.com/6657/#chat", &written),
            Some(6_979_222)
        );
        assert_eq!(
            metadata_room_id("https://www.douyu.com/006657", &written),
            Some(6_979_222)
        );

        let large = metadata("https://www.douyu.com/100", 9_007_199_254_740_993)
            .expect("large 64-bit room ID");
        assert_eq!(
            metadata_room_id("https://www.douyu.com/100", &large),
            Some(9_007_199_254_740_993)
        );
    }

    #[test]
    fn rejects_invalid_ids_and_unmatched_urls() {
        assert!(metadata("https://www.douyu.com/6657", 0).is_none());
        for non_room_url in [
            "https://www.douyu.com/",
            "https://www.douyu.com/0",
            "https://example.com/6657",
            "https://www.douyu.com/6657/other",
            "https://www.douyu.com/6657abc",
            "https://www.douyu.com/6657.html",
            "https://www.douyu.com/topic/lpl?rid=6657",
        ] {
            assert!(
                metadata(non_room_url, 6_979_222).is_none(),
                "{non_room_url}"
            );
        }

        let valid = metadata("https://www.douyu.com/6657", 6_979_222).unwrap();
        for other_url in [
            "https://www.douyu.com/6658",
            "https://www.douyu.com/6979222",
            "https://www.douyu.com/6657/other",
            "https://www.douyu.com/6657abc",
            "https://www.douyu.com/6657.html",
        ] {
            assert_eq!(metadata_room_id(other_url, &valid), None, "{other_url}");
        }

        let wrong_platform = PlatformMetadata {
            platform: "huya".to_owned(),
            ..valid.clone()
        };
        assert_eq!(
            metadata_room_id("https://www.douyu.com/6657", &wrong_platform),
            None
        );

        let wrong_version = PlatformMetadata {
            schema_version: 2,
            ..valid
        };
        assert_eq!(
            metadata_room_id("https://www.douyu.com/6657", &wrong_version),
            None
        );

        for bad_id in [
            "",
            "0",
            "06979222",
            "-1",
            "+1",
            "1e3",
            "18446744073709551616",
            "abc",
        ] {
            let malformed = PlatformMetadata {
                platform: "douyu".to_owned(),
                schema_version: 1,
                data: serde_json::json!({
                    "room_key": "6657",
                    "room_id": bad_id,
                }),
            };
            assert_eq!(
                metadata_room_id("https://www.douyu.com/6657", &malformed),
                None,
                "bad_id={bad_id}"
            );
        }
    }
}
