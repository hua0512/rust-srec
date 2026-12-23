use std::sync::LazyLock;

use crate::extractor::error::ExtractorError;
use crate::extractor::platforms::huya::Huya;
use crate::extractor::platforms::huya::models::{RoomData, WebProfileInfo, WebStreamResponse};
use crate::extractor::utils::category_names;
use crate::media::media_info::{MediaInfo, start_time_from_unix};
use regex::Regex;
use rustc_hash::FxHashMap;
use tracing::warn;

pub(super) static ROOM_DATA_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"var TT_ROOM_DATA = (.*?);"#).unwrap());

pub(super) static PROFILE_INFO_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"var TT_PROFILE_INFO = (.*?);"#).unwrap());
pub(super) static STREAM_DATA_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"stream: (\{.+)\n.*?};"#).unwrap());

impl Huya {
    pub(super) async fn parse_web_media_info(
        &self,
        page_content: &str,
    ) -> Result<MediaInfo, ExtractorError> {
        // Extract profile info first (needed for presenter_uid)
        let profile_info_str = PROFILE_INFO_REGEX
            .captures(page_content)
            .and_then(|caps| caps.get(1))
            .map(|m| m.as_str())
            .ok_or_else(|| {
                ExtractorError::ValidationError("Could not find profile info".to_string())
            })?;

        let profile_info: WebProfileInfo =
            serde_json::from_str(profile_info_str).map_err(ExtractorError::JsonError)?;

        if profile_info.lp <= 0 {
            return Err(ExtractorError::StreamerNotFound);
        }

        let presenter_uid = profile_info.lp;
        let live_status = self.parse_live_status(page_content)?;
        let platform_metadata = super::metadata::metadata(&self.extractor.url, presenter_uid);
        let artist = profile_info.nick;

        let avatar_url = if profile_info.avatar.is_empty() {
            None
        } else {
            Some(profile_info.avatar.into_owned())
        };

        if !live_status {
            let mut info = MediaInfo::new(
                self.extractor.url.clone(),
                "直播未开始".to_string(),
                artist.to_string(),
                None,
                avatar_url,
                false,
                vec![],
                None,
                None,
            );
            info.platform_metadata = platform_metadata;
            return Ok(info);
        }

        let stream_data_str = STREAM_DATA_REGEX
            .captures(page_content)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
            .ok_or_else(|| {
                ExtractorError::ValidationError("Could not find stream object".to_string())
            })?;

        let stream_response: WebStreamResponse =
            serde_json::from_str(stream_data_str).map_err(ExtractorError::JsonError)?;

        let stream_container = stream_response.data.first().ok_or_else(|| {
            ExtractorError::ValidationError("No stream data container found".to_string())
        })?;

        let game_live_info = &stream_container.game_live_info;

        let title = &game_live_info.introduction;
        let cover_url = if game_live_info.screenshot.is_empty() {
            None
        } else {
            Some(game_live_info.screenshot.to_string())
        };

        let stream_info_list = &stream_container.game_stream_info_list;
        let default_bitrate = game_live_info.bit_rate as u64;
        let bitrate_info_list = &stream_response.v_multi_stream_info;

        let streams = self.parse_streams(
            stream_info_list,
            bitrate_info_list,
            default_bitrate,
            presenter_uid,
            true,
        )?;

        let mut extras = FxHashMap::default();
        extras.insert("presenter_uid".to_string(), presenter_uid.to_string());

        let mut info = MediaInfo::new(
            self.extractor.url.clone(),
            title.to_string(),
            artist.to_string(),
            cover_url,
            avatar_url,
            true,
            streams,
            Some(self.extractor.get_platform_headers_map()),
            Some(extras),
        );
        info.platform_metadata = platform_metadata;
        info.category = category_names([game_live_info.game_full_name.as_ref()]);
        info.live_start_time = game_live_info.start_time.and_then(start_time_from_unix);
        Ok(info)
    }

    pub(super) fn parse_live_status(&self, response_text: &str) -> Result<bool, ExtractorError> {
        if response_text.contains("找不到这个主播") {
            return Err(ExtractorError::StreamerNotFound);
        }

        if response_text.contains("该主播涉嫌违规，正在整改中") {
            warn!(
                url = %self.extractor.url,
                "huya rectification notice detected, treating as offline"
            );
            return Err(ExtractorError::NoStreamsFound);
        }

        if response_text.is_empty() {
            return Err(ExtractorError::ValidationError(
                "Failed to extract room data".to_string(),
            ));
        }

        let room_data_str = ROOM_DATA_REGEX
            .captures(response_text)
            .and_then(|caps| caps.get(1))
            .map(|m| m.as_str())
            .ok_or(ExtractorError::ValidationError(
                "Failed to extract room data".to_string(),
            ))?;

        let room_data: RoomData =
            serde_json::from_str(room_data_str).map_err(ExtractorError::JsonError)?;

        if room_data.introduction.contains("【回放】") {
            return Ok(false);
        }

        if room_data.state != "ON" {
            return Ok(false);
        }

        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use crate::extractor::default::default_client;
    use crate::extractor::error::ExtractorError;
    use crate::extractor::platforms::huya::{Huya, metadata_presenter_uid};

    fn web_page(lp: i64, state: &str, introduction: &str) -> String {
        let profile = serde_json::json!({
            "lp": lp,
            "nick": "Test Host",
            "avatar": "https://example.com/avatar.jpg",
        });
        let room = serde_json::json!({
            "state": state,
            "introduction": introduction,
        });
        let stream = serde_json::json!({
            "data": [{
                "gameLiveInfo": {
                    "uid": lp,
                    "roomName": "Room",
                    "nick": "Test Host",
                    "screenshot": "https://example.com/cover.jpg",
                    "bitRate": 4000,
                    "introduction": introduction,
                    "gameFullName": "英雄联盟",
                    "startTime": 1_798_000_000,
                },
                "gameStreamInfoList": [{
                    "sCdnType": "AL",
                    "iWebPriorityRate": 100,
                    "sStreamName": "stream1",
                    "sFlvUrl": "https://al.flv.huya.com/src",
                    "sFlvUrlSuffix": "flv",
                    "sFlvAntiCode": "wsSecret=a&wsTime=1",
                    "sHlsUrl": "https://al.hls.huya.com/src",
                    "sHlsUrlSuffix": "m3u8",
                    "sHlsAntiCode": "wsSecret=a&wsTime=1"
                }],
            }],
            "vMultiStreamInfo": [],
        });
        format!(
            "var TT_PROFILE_INFO = {profile};\nvar TT_ROOM_DATA = {room};\nstream: {stream}\n}};"
        )
    }

    #[tokio::test]
    async fn parse_web_media_info_emits_platform_metadata_on_live_and_offline_paths() {
        let url = "https://www.huya.com/LPL";
        let uid = 1_239_521_807_500_i64;
        let extractor = Huya::new(url.to_string(), default_client(), None, None);

        for (case, state, intro, expected_live) in [
            ("live", "ON", "Finals", true),
            ("offline", "OFF", "Finals", false),
            ("replay", "ON", "【回放】Finals", false),
        ] {
            let html = web_page(uid, state, intro);
            let info = extractor.parse_web_media_info(&html).await.unwrap();
            assert_eq!(info.is_live, expected_live, "{case}");
            if expected_live {
                assert_eq!(info.category, Some(vec!["英雄联盟".to_string()]));
                assert_eq!(
                    info.live_start_time.map(|at| at.as_second()),
                    Some(1_798_000_000)
                );
                assert!(
                    info.streams
                        .iter()
                        .all(|s| s.needs_resolution && !s.is_ready()),
                    "Web streams must require get_url re-signing"
                );
            }
            let meta = info.platform_metadata.as_ref().expect("platform_metadata");
            assert_eq!(metadata_presenter_uid(url, meta), Some(uid), "{case}");
        }

        let zero_uid_html = web_page(0, "OFF", "Offline");
        assert!(matches!(
            extractor.parse_web_media_info(&zero_uid_html).await,
            Err(ExtractorError::StreamerNotFound)
        ));

        let rectification_html =
            format!("{}\n该主播涉嫌违规，正在整改中", web_page(uid, "OFF", ""));
        assert!(matches!(
            extractor.parse_web_media_info(&rectification_html).await,
            Err(ExtractorError::NoStreamsFound)
        ));
    }
}
