use serde::{Deserialize, Serialize};

use crate::media::PlatformMetadata;

#[derive(Deserialize, Serialize)]
pub(super) struct TikTokMetadataV1 {
    pub unique_id: String,
    pub user_id: String,
}

/// Normalizes a TikTok `@handle` to lowercase without a leading `@`.
pub(super) fn canonical_handle(value: &str) -> Option<String> {
    let trimmed = value.trim().trim_start_matches('@');
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.'))
    {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Validates a numeric TikTok `user_id` as a positive 64-bit decimal integer.
pub(super) fn canonical_user_id(value: &str) -> Option<String> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let id = value.parse::<i64>().ok()?;
    (id > 0).then(|| id.to_string())
}

pub(super) fn metadata(unique_id: &str, user_id: &str) -> Option<PlatformMetadata> {
    let identity = TikTokMetadataV1 {
        unique_id: canonical_handle(unique_id)?,
        user_id: canonical_user_id(user_id)?,
    };
    Some(PlatformMetadata {
        platform: "tiktok".to_owned(),
        schema_version: 1,
        data: serde_json::json!(identity),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_normalizes_handle_and_validates_positive_decimal_user_ids() {
        for invalid in ["", "0", "-1", "+1", "1,2", "1e3", "9223372036854775808"] {
            assert!(metadata("creator", invalid).is_none(), "{invalid}");
        }
        for invalid_handle in ["", "@", "bad/handle", "has space"] {
            assert!(
                metadata(invalid_handle, "6799377370085344262").is_none(),
                "{invalid_handle}"
            );
        }

        let meta = metadata("@Stef_Gamingg", "006799377370085344262").unwrap();
        assert_eq!(meta.platform, "tiktok");
        assert_eq!(meta.schema_version, 1);
        let identity: TikTokMetadataV1 = serde_json::from_value(meta.data).unwrap();
        assert_eq!(identity.unique_id, "stef_gamingg");
        assert_eq!(identity.user_id, "6799377370085344262");
    }
}
