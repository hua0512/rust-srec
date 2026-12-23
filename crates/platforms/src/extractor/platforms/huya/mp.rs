use crate::extractor::error::ExtractorError;
use crate::extractor::utils::category_names;
use crate::media::media_info::{MediaInfo, start_time_from_unix};
use crate::media::stream_info::StreamInfo;
use rustc_hash::FxHashMap;

use super::builder::Huya;
use super::models::*;

impl Huya {
    pub(super) const MP_URL: &'static str = "https://mp.huya.com/cache.php";

    pub(super) async fn get_mp_page(&self, room_id: i64) -> Result<String, ExtractorError> {
        let url = format!(
            "{}?do=profileRoom&m=Live&roomid={}&showSecret=1",
            Self::MP_URL,
            room_id
        );
        let response = self.extractor.get(&url).send().await?;
        let response = Self::check_http_response(response).await?;
        let content = response.text().await?;
        Ok(content)
    }

    pub(super) fn parse_mp_live_status(
        &self,
        response: &MpApiResponse,
    ) -> Result<bool, ExtractorError> {
        if response.status != 200 {
            if response.status == 422
                && (response.message.contains("主播不存在")
                    || response.message.contains("该主播不存在"))
            {
                return Err(ExtractorError::StreamerNotFound);
            }
            return Err(ExtractorError::ValidationError(format!(
                "Failed to get live status: status {}, message: {}",
                response.status, response.message
            )));
        }

        let data = match &response.data {
            Some(data) => data,
            None => return Err(ExtractorError::StreamerNotFound),
        };

        if let Some(live_data) = &data.live_data
            && live_data.introduction.starts_with("【回放】")
        {
            return Ok(false);
        }

        let is_live = data.real_live_status == Some("ON") && data.live_status == Some("ON");

        Ok(is_live)
    }

    pub(crate) fn parse_mp_media_info<'a>(
        &self,
        response_text: &'a str,
    ) -> Result<MediaInfo, ExtractorError> {
        let response: MpApiResponse<'a> =
            serde_json::from_str(response_text).map_err(ExtractorError::JsonError)?;

        if response.status != 200 {
            if response.status == 422
                && (response.message.contains("主播不存在")
                    || response.message.contains("该主播不存在"))
            {
                return Err(ExtractorError::StreamerNotFound);
            }
            return Err(ExtractorError::ValidationError(format!(
                "API error: status {}, message: {}",
                response.status, response.message
            )));
        }

        let data = match &response.data {
            Some(data) => data,
            None => return Err(ExtractorError::StreamerNotFound),
        };

        let profile_info = match &data.profile_info {
            Some(info) => info,
            None => {
                return Err(ExtractorError::ValidationError(
                    "No profile info found".to_string(),
                ));
            }
        };

        let presenter_uid = profile_info.uid;
        let platform_metadata = super::metadata::metadata(&self.extractor.url, presenter_uid);
        let avatar_url = Some(profile_info.avatar180.to_string());
        let artist = profile_info.nick.to_string();

        let live_data = match &data.live_data {
            Some(data) => data,
            None => {
                let mut info = MediaInfo::new(
                    self.extractor.url.clone(),
                    String::new(),
                    artist,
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
        };

        let title = live_data.introduction.to_string();
        let cover_url = Some(live_data.screenshot.to_string());

        let is_live = self.parse_mp_live_status(&response)?;

        if !is_live {
            let mut info = MediaInfo::new(
                self.extractor.url.clone(),
                title,
                artist,
                cover_url,
                avatar_url,
                false,
                vec![],
                None,
                None,
            );
            info.platform_metadata = platform_metadata;
            return Ok(info);
        }

        let stream_data = match &data.stream {
            Some(data) => data,
            None => {
                return Err(ExtractorError::ValidationError(
                    "No stream data found".into(),
                ));
            }
        };

        let stream_info_list = &stream_data.base_steam_info_list;
        let bitrate_info_list = &stream_data.bit_rate_info;
        let default_bitrate = live_data.bit_rate as u64;

        let streams = self.parse_streams(
            stream_info_list,
            bitrate_info_list,
            default_bitrate,
            presenter_uid,
            self.force_origin_quality,
        )?;

        let mut extras = FxHashMap::default();
        extras.insert("presenter_uid".to_string(), presenter_uid.to_string());

        let mut info = MediaInfo::new(
            self.extractor.url.clone(),
            title,
            artist,
            cover_url,
            avatar_url,
            is_live,
            streams,
            Some(self.extractor.get_platform_headers_map()),
            Some(extras),
        );
        info.platform_metadata = platform_metadata;
        info.category = category_names([live_data.game_full_name.as_ref()]);
        info.live_start_time = live_data.start_time.and_then(start_time_from_unix);
        Ok(info)
    }

    pub(super) fn parse_streams(
        &self,
        stream_info_list: &[StreamInfoItem],
        bitrate_info_list: &[BitrateInfo],
        default_bitrate: u64,
        presenter_uid: i64,
        needs_resolution: bool,
    ) -> Result<Vec<StreamInfo>, ExtractorError> {
        let mut streams = Vec::new();

        for stream_info in stream_info_list.iter() {
            if stream_info.s_stream_name.is_empty() {
                continue;
            }

            let stream_name = self.force_origin_quality(stream_info.s_stream_name);

            // Build URLs with anti-code
            let flv_url = format!(
                "{}/{}.{}?{}",
                stream_info.s_flv_url,
                stream_name,
                stream_info.s_flv_url_suffix,
                stream_info.s_flv_anti_code
            );
            let hls_url = format!(
                "{}/{}.{}?{}",
                stream_info.s_hls_url,
                stream_name,
                stream_info.s_hls_url_suffix,
                stream_info.s_hls_anti_code
            );

            let extras = serde_json::json!({
                "cdn": stream_info.s_cdn_type,
                "stream_name": stream_name,
                "presenter_uid": presenter_uid.to_string(),
                "default_bitrate": default_bitrate.to_string(),
            });

            let priority = Self::priority_from_web_rate(stream_info.i_web_priority_rate);

            // Add streams for each bitrate
            if bitrate_info_list.is_empty() {
                streams.extend(Self::create_stream_info(
                    &flv_url,
                    &hls_url,
                    "原画",
                    default_bitrate,
                    priority,
                    false,
                    needs_resolution,
                    &extras,
                ));
            } else {
                for bitrate_info in bitrate_info_list.iter() {
                    if bitrate_info.s_display_name.contains("HDR") {
                        continue;
                    }
                    let add_ratio = bitrate_info.i_bit_rate != 0;
                    streams.extend(Self::create_stream_info(
                        &flv_url,
                        &hls_url,
                        &bitrate_info.s_display_name,
                        if add_ratio {
                            bitrate_info.i_bit_rate.into()
                        } else {
                            default_bitrate
                        },
                        priority,
                        add_ratio,
                        needs_resolution,
                        &extras,
                    ));
                }
            }
        }

        Ok(streams)
    }
}

#[cfg(test)]
mod tests {
    use crate::extractor::default::default_client;
    use crate::extractor::error::ExtractorError;
    use crate::extractor::platforms::huya::{Huya, metadata_presenter_uid};

    #[test]
    fn test_parse_mp_live_status() {
        let extractor = Huya::new(
            "https://www.huya.com/".to_string(),
            default_client(),
            None,
            None,
        );

        let response_str = r#"{"status":200,"message":"","data":{
            "realLiveStatus":"ON","liveStatus":"ON",
            "liveData":{"introduction":"title","screenshot":"","bitRate":0}
        }}"#;
        let mut response: super::super::models::MpApiResponse =
            serde_json::from_str(response_str).unwrap();

        // Test case 1: Live on
        response.data.as_mut().unwrap().real_live_status = Some("ON");
        response.data.as_mut().unwrap().live_status = Some("ON");
        assert!(extractor.parse_mp_live_status(&response).unwrap());

        // Test case 2: Live off
        response.data.as_mut().unwrap().real_live_status = Some("OFF");
        assert!(!extractor.parse_mp_live_status(&response).unwrap());

        // Test case 3: Replay
        response.data.as_mut().unwrap().real_live_status = Some("ON");
        response.data.as_mut().unwrap().live_status = Some("ON");
        response
            .data
            .as_mut()
            .unwrap()
            .live_data
            .as_mut()
            .unwrap()
            .introduction = "【回放】".to_string().into();
        assert!(!extractor.parse_mp_live_status(&response).unwrap());

        // Test case 4: Streamer not found
        response.status = 422;
        response.message = "主播不存在".into();
        let result = extractor.parse_mp_live_status(&response);
        assert!(matches!(result, Err(ExtractorError::StreamerNotFound)));

        // The API escapes every non-ASCII character, and sends a list instead of an object.
        let result = extractor.parse_mp_media_info(
            r#"{"status":422,"message":"\u8be5\u4e3b\u64ad\u4e0d\u5b58\u5728\uff01","data":[]}"#,
        );
        assert!(matches!(result, Err(ExtractorError::StreamerNotFound)));
    }

    #[test]
    fn parse_mp_media_info_emits_platform_metadata_across_live_and_offline_paths() {
        let url = "https://www.huya.com/660000";
        let uid = 1_239_521_807_500_i64;
        let extractor = Huya::new(url.to_string(), default_client(), None, None);

        let cases = [
            (
                "live",
                serde_json::json!({
                    "status": 200,
                    "message": "",
                    "data": {
                        "realLiveStatus": "ON",
                        "liveStatus": "ON",
                        "profileInfo": { "uid": uid, "nick": "Host", "avatar180": "" },
                        "liveData": {
                            "introduction": "Playing", "screenshot": "", "bitRate": 4000,
                            "gameFullName": "英雄联盟", "startTime": 1_798_000_000
                        },
                        "stream": {
                            "baseSteamInfoList": [{
                                "sCdnType": "AL",
                                "iWebPriorityRate": 100,
                                "sStreamName": "stream1-imgplus",
                                "sFlvUrl": "https://al.flv.huya.com/src",
                                "sFlvUrlSuffix": "flv",
                                "sFlvAntiCode": "wsSecret=a&wsTime=1",
                                "sHlsUrl": "https://al.hls.huya.com/src",
                                "sHlsUrlSuffix": "m3u8",
                                "sHlsAntiCode": "wsSecret=a&wsTime=1"
                            }],
                            "bitRateInfo": []
                        }
                    }
                }),
                true,
                Some(uid),
            ),
            (
                "offline_no_live_data",
                serde_json::json!({
                    "status": 200,
                    "message": "",
                    "data": {
                        "realLiveStatus": "OFF",
                        "liveStatus": "OFF",
                        "profileInfo": { "uid": uid, "nick": "Host", "avatar180": "" }
                    }
                }),
                false,
                Some(uid),
            ),
            (
                "offline_status",
                serde_json::json!({
                    "status": 200,
                    "message": "",
                    "data": {
                        "realLiveStatus": "OFF",
                        "liveStatus": "OFF",
                        "profileInfo": { "uid": uid, "nick": "Host", "avatar180": "" },
                        "liveData": { "introduction": "Previous", "screenshot": "", "bitRate": 0 }
                    }
                }),
                false,
                Some(uid),
            ),
            (
                "replay",
                serde_json::json!({
                    "status": 200,
                    "message": "",
                    "data": {
                        "realLiveStatus": "ON",
                        "liveStatus": "ON",
                        "profileInfo": { "uid": uid, "nick": "Host", "avatar180": "" },
                        "liveData": { "introduction": "【回放】Match", "screenshot": "", "bitRate": 0 }
                    }
                }),
                false,
                Some(uid),
            ),
            (
                "non_positive_uid",
                serde_json::json!({
                    "status": 200,
                    "message": "",
                    "data": {
                        "realLiveStatus": "OFF",
                        "liveStatus": "OFF",
                        "profileInfo": { "uid": 0, "nick": "Host", "avatar180": "" }
                    }
                }),
                false,
                None,
            ),
        ];

        for (case, payload, expected_live, expected_uid) in cases {
            let body = payload.to_string();
            let info = extractor.parse_mp_media_info(&body).unwrap();
            assert_eq!(info.is_live, expected_live, "{case}");
            if expected_live {
                assert_eq!(info.category, Some(vec!["英雄联盟".to_string()]));
                assert_eq!(
                    info.live_start_time.map(|at| at.as_second()),
                    Some(1_798_000_000)
                );
                assert!(info.streams.iter().all(crate::media::StreamInfo::is_ready));
                let origin_extractor = Huya::new(
                    url.to_string(),
                    default_client(),
                    None,
                    Some(serde_json::json!({ "api_mode": "MP", "force_origin_quality": true })),
                );
                let origin_info = origin_extractor.parse_mp_media_info(&body).unwrap();
                assert!(
                    origin_info
                        .streams
                        .iter()
                        .all(|s| s.needs_resolution && !s.is_ready()),
                    "MP + force_origin_quality must require get_url re-signing"
                );
            }
            match expected_uid {
                Some(uid) => {
                    let meta = info.platform_metadata.as_ref().expect("platform_metadata");
                    assert_eq!(metadata_presenter_uid(url, meta), Some(uid), "{case}");
                }
                None => assert!(info.platform_metadata.is_none(), "{case}"),
            }
        }
    }
}
