use serde::{Deserialize, Serialize};

use crate::media::PlatformMetadata;

use super::URL_REGEX;

#[derive(Deserialize, Serialize)]
pub(super) struct HuyaMetadataV1 {
    /// Lowercased room segment captured by `URL_REGEX` (numeric room ID or vanity slug).
    pub room_key: String,
    /// Broadcaster's positive `presenter_uid` in canonical decimal form.
    /// Stored as a string so 64-bit UIDs survive JSON consumers limited to 53-bit integers.
    pub presenter_uid: String,
}

pub(super) fn canonical_room_key(url: &str) -> Option<String> {
    URL_REGEX
        .captures(url)?
        .get(1)
        .map(|m| m.as_str().to_ascii_lowercase())
}

fn parse_positive_uid(value: &str) -> Option<i64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<i64>().ok().filter(|&uid| uid > 0)
}

/// Builds versioned Huya identity metadata when `url` has a valid room segment
/// and `presenter_uid` is strictly positive.
pub(super) fn metadata(url: &str, presenter_uid: i64) -> Option<PlatformMetadata> {
    if presenter_uid <= 0 {
        return None;
    }
    let identity = HuyaMetadataV1 {
        room_key: canonical_room_key(url)?,
        presenter_uid: presenter_uid.to_string(),
    };
    Some(PlatformMetadata {
        platform: "huya".to_owned(),
        schema_version: 1,
        data: serde_json::json!(identity),
    })
}

/// Returns the verified broadcaster `presenter_uid` from Huya `PlatformMetadata`
/// when it matches `url`'s room key, or `None` for another platform, unsupported
/// schema version, mismatched room key, or invalid UID.
pub fn metadata_presenter_uid(url: &str, metadata: &PlatformMetadata) -> Option<i64> {
    if metadata.platform != "huya" || metadata.schema_version != 1 {
        return None;
    }
    let expected_room_key = canonical_room_key(url)?;
    let identity = HuyaMetadataV1::deserialize(&metadata.data).ok()?;
    if identity.room_key != expected_room_key {
        return None;
    }
    parse_positive_uid(&identity.presenter_uid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_large_uids_and_case_insensitive_room_keys() {
        let written = metadata("https://www.huya.com/LPL?from=home", 9_007_199_254_740_993)
            .expect("valid metadata");
        assert_eq!(written.platform, "huya");
        assert_eq!(written.schema_version, 1);
        assert_eq!(
            written.data,
            serde_json::json!({
                "room_key": "lpl",
                "presenter_uid": "9007199254740993",
            })
        );
        assert_eq!(
            metadata_presenter_uid("https://huya.com/lpl/", &written),
            Some(9_007_199_254_740_993)
        );

        let vanity = metadata("https://www.huya.com/4amgodv", 1_239_521_807_500)
            .expect("digit-prefixed vanity slug");
        assert_eq!(vanity.data["room_key"], "4amgodv");
        assert_eq!(
            metadata_presenter_uid("https://www.huya.com/4AMGodV#chat", &vanity),
            Some(1_239_521_807_500)
        );
        assert_eq!(
            metadata_presenter_uid("https://www.huya.com/4", &vanity),
            None
        );

        let numeric = metadata("https://www.huya.com/4", 1_239_521_807_500).unwrap();
        assert_eq!(
            metadata_presenter_uid("https://www.huya.com/4amgodv", &numeric),
            None
        );
    }

    #[test]
    fn rejects_invalid_uids_and_unmatched_urls() {
        for uid in [0, -1, i64::MIN] {
            assert!(metadata("https://www.huya.com/660000", uid).is_none());
        }
        for non_room_url in [
            "https://www.huya.com/",
            "https://example.com/660000",
            "https://www.huya.com/660000/other",
            "https://www.huya.com/660000.html",
            "https://www.huya.com/g/lol",
        ] {
            assert!(metadata(non_room_url, 12345).is_none(), "{non_room_url}");
        }

        let valid = metadata("https://www.huya.com/660000", 1_239_521_807_500).unwrap();
        for other_url in [
            "https://www.huya.com/660001",
            "https://www.huya.com/660000/other",
            "https://www.huya.com/660000.html",
            "https://www.huya.com/g/lol",
        ] {
            assert_eq!(
                metadata_presenter_uid(other_url, &valid),
                None,
                "{other_url}"
            );
        }

        let wrong_platform = PlatformMetadata {
            platform: "douyin".to_owned(),
            ..valid.clone()
        };
        assert_eq!(
            metadata_presenter_uid("https://www.huya.com/660000", &wrong_platform),
            None
        );

        let wrong_version = PlatformMetadata {
            schema_version: 2,
            ..valid
        };
        assert_eq!(
            metadata_presenter_uid("https://www.huya.com/660000", &wrong_version),
            None
        );

        for bad_uid in ["", "0", "-1", "+1", "1e3", "9223372036854775808", "abc"] {
            let malformed = PlatformMetadata {
                platform: "huya".to_owned(),
                schema_version: 1,
                data: serde_json::json!({
                    "room_key": "660000",
                    "presenter_uid": bad_uid,
                }),
            };
            assert_eq!(
                metadata_presenter_uid("https://www.huya.com/660000", &malformed),
                None,
                "bad_uid={bad_uid}"
            );
        }
    }
}
