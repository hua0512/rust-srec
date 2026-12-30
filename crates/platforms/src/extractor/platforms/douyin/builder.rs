use std::sync::LazyLock;

use async_trait::async_trait;
use regex::Regex;
use reqwest::Client;
use tracing::debug;

use crate::extractor::error::ExtractorError;
use crate::extractor::platform_extractor::{Extractor, PlatformExtractor};
use crate::extractor::platforms::douyin::apis::LIVE_DOUYIN_URL;
use crate::extractor::platforms::douyin::utils::extract_rid;
use crate::extractor::utils::{extras_get_bool, extras_get_str};
use crate::media::media_info::MediaInfo;

use super::request::DouyinRequest;

pub static URL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:https?://)?(?:www\.)?live.douyin\.com/([a-zA-Z0-9_\-\.]+)").unwrap()
});

/// Manages the ttwid cookie strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtwidManagementMode {
    /// Use a single, globally shared ttwid across all extractors.
    Global,
    /// Use a separate ttwid for each extractor instance.
    PerExtractor,
}

/// Configuration for the Douyin extractor.
///
/// This struct holds immutable configuration settings.
/// Use `DouyinExtractorBuilder` to construct an instance.
pub struct DouyinExtractorConfig {
    /// The base extractor, holding common configuration like URL, client, headers, and params.
    pub extractor: Extractor,
    /// Force the use of origin quality stream if available.
    pub force_origin_quality: bool,
    /// The management mode for the `ttwid` cookie.
    pub ttwid_management_mode: TtwidManagementMode,
    /// A specific `ttwid` to use instead of an automatically fetched one.
    pub ttwid: Option<String>,
    /// Whether to use double screen stream data if available.
    pub double_screen: bool,
    /// Force the use of mobile API for stream extraction.
    pub force_mobile_api: bool,
    /// Skip interactive game streams (互动玩法), treat as offline.
    pub skip_interactive_games: bool,
}

/// Builder for `DouyinExtractorConfig`.
pub struct Douyin {
    pub(super) extractor: Extractor,
    pub(super) force_origin_quality: bool,
    pub(super) ttwid_management_mode: TtwidManagementMode,
    pub(super) ttwid: Option<String>,
    pub(super) double_screen: bool,
    pub(super) force_mobile_api: bool,
    pub(super) skip_interactive_games: bool,
}

impl Douyin {
    pub fn new(
        url: String,
        client: Client,
        cookies: Option<String>,
        extras: Option<serde_json::Value>,
    ) -> Self {
        let mut extractor = Extractor::new("Douyin", url, client);

        extractor.set_referer_static(LIVE_DOUYIN_URL);

        if let Some(cookies) = cookies {
            extractor.set_cookies_from_string(&cookies);
        }

        let force_origin_quality =
            extras_get_bool(extras.as_ref(), "force_origin_quality").unwrap_or(false);

        let double_screen = extras_get_bool(extras.as_ref(), "double_screen").unwrap_or(true);

        let ttwid_management_mode_str =
            extras_get_str(extras.as_ref(), "ttwid_management_mode").unwrap_or("global");

        let ttwid_management_mode = match ttwid_management_mode_str {
            "global" => TtwidManagementMode::Global,
            _ => TtwidManagementMode::PerExtractor,
        };

        let ttwid = extras_get_str(extras.as_ref(), "ttwid").map(ToOwned::to_owned);

        let force_mobile_api =
            extras_get_bool(extras.as_ref(), "force_mobile_api").unwrap_or(false);
        let skip_interactive_games =
            extras_get_bool(extras.as_ref(), "skip_interactive_games").unwrap_or(true);

        Self {
            extractor,
            force_origin_quality,
            ttwid_management_mode,
            ttwid,
            double_screen,
            force_mobile_api,
            skip_interactive_games,
        }
    }

    pub fn force_origin_quality(mut self, force: bool) -> Self {
        self.force_origin_quality = force;
        self
    }

    pub fn double_screen(mut self, enable: bool) -> Self {
        self.double_screen = enable;
        self
    }

    pub fn ttwid_mode(mut self, mode: TtwidManagementMode) -> Self {
        self.ttwid_management_mode = mode;
        self
    }

    /// Set a specific ttwid to use.
    /// This automatically switches to `PerExtractor` mode.
    pub fn ttwid(mut self, ttwid: String) -> Self {
        self.ttwid = Some(ttwid);
        self.ttwid_management_mode = TtwidManagementMode::PerExtractor;
        self
    }

    /// Force the use of mobile API for stream extraction.
    pub fn force_mobile_api(mut self, enable: bool) -> Self {
        self.force_mobile_api = enable;
        self
    }
}

#[async_trait]
impl PlatformExtractor for Douyin {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        let web_rid = extract_rid(&self.extractor.url)?;
        debug!("extract web_rid: {}", web_rid);

        let mut request = DouyinRequest::new(self.extractor.cookies.clone(), self, web_rid);
        request.extract().await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::extractor::default::default_client;
    use crate::extractor::error::ExtractorError;
    use crate::extractor::platform_extractor::PlatformExtractor;
    use crate::extractor::platforms::douyin::builder::{Douyin, TtwidManagementMode};
    use crate::extractor::platforms::douyin::models::{DouyinAvatarThumb, DouyinUserInfo};
    use crate::extractor::platforms::douyin::request::{DouyinEndpoints, DouyinRequest};
    use crate::extractor::platforms::douyin::utils::GlobalTtwidManager;
    use crate::extractor::test_support::{Reply, serve_in_order};
    use crate::media::media_info::MediaInfo;

    const TEST_URL: &str = "https://live.douyin.com/PenguinVal";

    const LIVE_FLV: &str = "https://example.com/stream_or4.flv?token=test";
    const LIVE_HLS: &str = "https://example.com/stream.m3u8?token=test";

    #[derive(Clone, Copy, Debug)]
    enum StreamSource {
        Legacy,
        Sdk,
        DoubleScreen,
        Origin,
        DoubleScreenOrigin,
    }

    const STREAM_SOURCES: [StreamSource; 5] = [
        StreamSource::Legacy,
        StreamSource::Sdk,
        StreamSource::DoubleScreen,
        StreamSource::Origin,
        StreamSource::DoubleScreenOrigin,
    ];

    fn room_fixture(source: StreamSource, flv: &str, hls: &str) -> Value {
        let quality = json!({
            "name": "Origin", "sdk_key": "origin", "v_codec": "h264",
            "resolution": "1920x1080", "level": 0, "v_bit_rate": 8000000,
            "additional_content": "", "fps": 30, "disable": 0
        });
        let main = json!({
            "flv": flv, "hls": hls, "cmaf": "", "dash": "", "lls": "",
            "tsl": "", "tile": "", "http_ts": "", "ll_hls": "",
            "sdk_params": "", "enableEncryption": false
        });
        let mut stream_data = json!({"data": {"origin": {"main": main}}});
        if matches!(
            source,
            StreamSource::Origin | StreamSource::DoubleScreenOrigin
        ) {
            let mut audio_main = main.clone();
            audio_main["flv"] = json!(format!("{flv}&only_audio=1"));
            audio_main["hls"] = json!("");
            stream_data["data"]["ao"] = json!({"main": audio_main});
        }
        let empty_pull_data = json!({
            "options": {"default_quality": quality, "qualities": [quality]},
            "stream_data": "{}"
        });
        let mut pull_data = empty_pull_data.clone();
        pull_data["stream_data"] = json!(stream_data.to_string());
        let mut room = json!({
            "id_str": "room_123", "status": 2, "title": "Test Room",
            "cover": {"url_list": ["https://example.com/cover.jpg"]},
            "stream_url": {
                "flv_pull_url": {}, "hls_pull_url_map": {}, "hls_pull_url": "",
                "default_resolution": "origin", "stream_orientation": 0,
                "live_core_sdk_data": {"pull_data": empty_pull_data}, "pull_datas": {},
                "extra": {
                    "height": 1080, "width": 1920, "fps": 30, "max_bitrate": 8000000,
                    "min_bitrate": 0, "default_bitrate": 8000000, "bitrate_adapt_strategy": 0,
                    "anchor_interact_profile": 0, "audience_interact_profile": 0,
                    "hardware_encode": false, "video_profile": 0, "h265_enable": false,
                    "gop_sec": 2, "bframe_enable": false, "roi": false,
                    "sw_roi": false, "bytevc1_enable": false
                }
            }
        });
        match source {
            StreamSource::Legacy => {
                room["stream_url"]["flv_pull_url"] = json!({"origin": flv});
                room["stream_url"]["hls_pull_url_map"] = json!({"origin": hls});
            }
            StreamSource::Sdk | StreamSource::Origin => {
                room["stream_url"]["live_core_sdk_data"]["pull_data"] = pull_data;
            }
            StreamSource::DoubleScreen | StreamSource::DoubleScreenOrigin => {
                room["stream_url"]["pull_datas"] = json!({"main": pull_data});
            }
        }
        room
    }

    fn parse_room_fixture(room: Value, mobile: bool, source: StreamSource) -> MediaInfo {
        let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None)
            .force_origin_quality(matches!(
                source,
                StreamSource::Origin | StreamSource::DoubleScreenOrigin
            ));
        let mut request =
            DouyinRequest::new(config.extractor.cookies.clone(), &config, "123".to_string());
        let mut response = json!({"data": {"user": {
            "id_str": "123", "sec_uid": "sec_123", "nickname": "Test User",
            "avatar_thumb": {"url_list": ["https://example.com/avatar.jpg"]}
        }}});
        if mobile {
            response["data"]["room"] = room;
            request.parse_app_response(&response.to_string()).unwrap()
        } else {
            response["data"]["data"] = json!([room]);
            request.parse_pc_response(&response.to_string()).unwrap()
        }
    }

    const REFLOW_LIVE_ROOM: &str = include_str!("fixtures/reflow_live_room.json");
    const REFLOW_ENDED_ROOM: &str = include_str!("fixtures/reflow_ended_room.json");

    fn pc_identity_body(user_id: &str, room: Value) -> Value {
        json!({
            "status_code": 0,
            "data": {
                "user": {"id_str": user_id, "sec_uid": "sec_uid", "nickname": "Broadcaster"},
                "enter_room_id": "7654321",
                "data": [room]
            }
        })
    }

    #[test]
    fn platform_identity_survives_live_offline_and_filtered_results() {
        let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None);
        for case in ["live", "ended", "prompt", "interactive"] {
            let mut room = room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS);
            if case == "ended" {
                room["status"] = json!(4);
            }
            if case == "interactive" {
                room["scene_type_info"] = json!({"is_union_live_room": false});
                room["toolbar_data"] = json!({"entrance_list": [{"text": "互动玩法"}]});
            }
            let mut body = pc_identity_body("9007199254740993", room);
            if case == "prompt" {
                body["data"]["prompts"] = json!("直播已结束");
            }
            let mut request = DouyinRequest::new(
                config.extractor.cookies.clone(),
                &config,
                "page-id".to_string(),
            );
            let info = request.parse_pc_response(&body.to_string()).unwrap();
            assert_eq!(info.is_live, case == "live", "{case}");
            let metadata = info.platform_metadata.unwrap();
            assert_eq!(
                metadata.data,
                json!({"web_rid": "page-id", "user_id": "9007199254740993"}),
                "{case}"
            );
        }
    }

    #[test]
    fn forced_mobile_result_keeps_the_pc_broadcaster_identity_and_category() {
        let config =
            Douyin::new(TEST_URL.to_string(), default_client(), None, None).force_mobile_api(true);
        let mut pc = pc_identity_body(
            "9007199254740993",
            room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS),
        );
        pc["data"]["data"][0]["game_data"] =
            json!({"game_tag_info": {"is_game": 1, "game_tag_id": 2, "game_tag_name": "无畏契约"}});
        pc["data"]["partition_road_map"] = json!({
            "partition": {"id_str": "1", "type": 1, "title": "射击游戏"},
            "sub_partition": {"partition": {"id_str": "2", "type": 1, "title": ""}}
        });
        for app_body in [REFLOW_LIVE_ROOM, REFLOW_ENDED_ROOM] {
            let mut request = DouyinRequest::new(
                config.extractor.cookies.clone(),
                &config,
                "page-id".to_string(),
            );
            request
                .extract_user_info_from_pc_response(&pc.to_string())
                .unwrap();
            let info = request.parse_app_response(app_body).unwrap();
            assert_eq!(
                info.category,
                info.is_live
                    .then(|| ["无畏契约", "射击游戏"].map(String::from).to_vec())
            );
            assert_eq!(
                info.platform_metadata.unwrap().data["user_id"],
                "9007199254740993"
            );
        }
    }

    #[test]
    fn unverified_response_cannot_establish_platform_identity() {
        let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None);
        for id in ["", "0", "-1", "not-a-uid"] {
            let mut request = DouyinRequest::new(
                config.extractor.cookies.clone(),
                &config,
                "page-id".to_string(),
            );
            let body = pc_identity_body(id, room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS));
            assert!(
                request
                    .parse_pc_response(&body.to_string())
                    .unwrap()
                    .platform_metadata
                    .is_none()
            );
        }
        let mut body = pc_identity_body("123", room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS));
        // The platform's error envelope: the prompt still means offline, but the reply
        // cannot verify who the broadcaster is.
        body["status_code"] = json!(30003);
        body["data"]["prompts"] = json!("直播已结束");
        for forced_mobile in [false, true] {
            let mut request = DouyinRequest::new(
                config.extractor.cookies.clone(),
                &config,
                "page-id".to_string(),
            );
            if forced_mobile {
                request
                    .extract_user_info_from_pc_response(&body.to_string())
                    .unwrap();
            } else {
                let info = request.parse_pc_response(&body.to_string()).unwrap();
                assert!(!info.is_live);
            }
            assert!(request.platform_metadata.is_none());
        }
        body["status_code"] = json!(0);
        body["data"]["user"] = Value::Null;
        body["data"]["prompts"] = json!("直播已结束");
        let mut request = DouyinRequest::new(
            config.extractor.cookies.clone(),
            &config,
            "page-id".to_string(),
        );
        assert!(
            request
                .parse_pc_response(&body.to_string())
                .unwrap()
                .platform_metadata
                .is_none()
        );
    }

    fn parse_app_body(body: &str) -> MediaInfo {
        let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None);
        let mut request =
            DouyinRequest::new(config.extractor.cookies.clone(), &config, "123".to_string());
        request.parse_app_response(body).unwrap()
    }

    fn has_reflow_tag(url: &str) -> bool {
        url::Url::parse(url).is_ok_and(|url| {
            url.query_pairs()
                .any(|(key, value)| key == "rtm_expr_tag" && value == "reflow_room_info")
        })
    }

    #[test]
    fn test_finished_room_is_offline_despite_live_status_and_streams() {
        for mobile in [false, true] {
            let mut room = room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS);
            room["finish_time"] = json!(1787737453_i64);
            let info = parse_room_fixture(room, mobile, StreamSource::Sdk);
            assert!(!info.is_live);
            assert!(info.streams.is_empty());
            assert_eq!(info.title, "Test Room");
            assert_eq!(info.artist, "Test User");
            assert_eq!(
                info.cover_url.as_deref(),
                Some("https://example.com/cover.jpg")
            );
        }
    }

    #[test]
    fn test_live_room_with_missing_null_or_zero_finish_time() {
        for mobile in [false, true] {
            for source in STREAM_SOURCES {
                for finish_time in [None, Some(Value::Null), Some(json!(0))] {
                    let mut room = room_fixture(source, LIVE_FLV, LIVE_HLS);
                    if let Some(finish_time) = finish_time {
                        room["finish_time"] = finish_time;
                    }
                    let info = parse_room_fixture(room, mobile, source);
                    assert!(info.is_live, "mobile={mobile}, source={source:?}");
                    assert!(info.streams.iter().any(|stream| stream.url == LIVE_FLV));
                    assert!(info.streams.iter().any(|stream| stream.url == LIVE_HLS));
                    if matches!(
                        source,
                        StreamSource::Origin | StreamSource::DoubleScreenOrigin
                    ) {
                        assert_eq!(info.streams[0].url, LIVE_FLV);
                        assert_eq!(info.streams[0].priority, 0);
                    }
                }
            }
        }
    }

    #[test]
    fn test_live_room_with_heartbeat_finish_time_is_live() {
        for mobile in [false, true] {
            for source in STREAM_SOURCES {
                for (finish_time, last_ping_time) in [
                    (1787737453_i64, 1787737453_i64),
                    (1787737400_i64, 1787737453_i64),
                ] {
                    let mut room = room_fixture(source, LIVE_FLV, LIVE_HLS);
                    room["finish_time"] = json!(finish_time);
                    room["last_ping_time"] = json!(last_ping_time);
                    room["finish_reason"] = json!(0);
                    let info = parse_room_fixture(room, mobile, source);
                    assert!(info.is_live, "mobile={mobile}, source={source:?}");
                    assert!(info.streams.iter().any(|stream| stream.url == LIVE_FLV));
                }
            }
        }
    }

    #[test]
    fn test_end_markers_make_live_status_room_offline() {
        for mobile in [false, true] {
            for (finish_time, last_ping_time, finish_reason) in [
                (json!(1787737453_i64), json!(1787737453_i64), json!(1)),
                (json!(0), json!(0), json!(5)),
                (json!(1787737453_i64), json!(0), json!(0)),
                (json!(1787737453_i64), Value::Null, json!(0)),
                (json!(1787737453_i64), json!(1787737400_i64), json!(0)),
            ] {
                let mut room = room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS);
                room["finish_time"] = finish_time.clone();
                room["last_ping_time"] = last_ping_time.clone();
                room["finish_reason"] = finish_reason.clone();
                let info = parse_room_fixture(room, mobile, StreamSource::Sdk);
                assert!(
                    !info.is_live,
                    "mobile={mobile}, finish_time={finish_time}, last_ping_time={last_ping_time}, finish_reason={finish_reason}"
                );
                assert!(info.streams.is_empty());
                assert_eq!(info.title, "Test Room");
            }
        }
    }

    #[test]
    fn test_empty_legacy_urls_are_dropped() {
        for mobile in [false, true] {
            for (flv, hls, expected) in [(LIVE_FLV, "", LIVE_FLV), ("", LIVE_HLS, LIVE_HLS)] {
                let info = parse_room_fixture(
                    room_fixture(StreamSource::Legacy, flv, hls),
                    mobile,
                    StreamSource::Legacy,
                );
                assert!(info.is_live);
                assert!(!info.streams.is_empty());
                assert!(info.streams.iter().all(|stream| stream.url == expected));
            }
        }
    }

    #[test]
    fn test_reflow_live_room_is_live() {
        let info = parse_app_body(REFLOW_LIVE_ROOM);
        assert!(info.is_live);
        assert!(!info.streams.is_empty());
        assert!(
            info.streams
                .iter()
                .all(|stream| has_reflow_tag(&stream.url))
        );
        assert_eq!(info.title, "Test Room");
        assert_eq!(
            info.live_start_time.map(|at| at.as_second()),
            Some(1_699_959_206)
        );
    }

    #[test]
    fn web_room_reports_when_it_opened_and_who_is_watching() {
        for (display_type, viewers) in [(1, Some(4321)), (3, None)] {
            let mut room = room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS);
            room["id_str"] = json!(((1_798_000_000_u64 << 32) | 0x1234_5678).to_string());
            room["room_view_stats"] = json!({
                "is_hidden": false, "display_type": display_type, "display_value": 4321
            });
            let info = parse_room_fixture(room, false, StreamSource::Sdk);
            assert_eq!(
                info.live_start_time.map(|at| at.as_second()),
                Some(1_798_000_000)
            );
            assert_eq!(info.viewer_count, viewers, "display_type {display_type}");
        }
    }

    #[test]
    fn test_reflow_ended_room_is_offline() {
        let info = parse_app_body(REFLOW_ENDED_ROOM);
        assert!(!info.is_live);
        assert!(info.streams.is_empty());
        assert_eq!(info.title, "Test Room");
    }

    #[test]
    fn test_reflow_streamer_identity_comes_from_room_owner() {
        for body in [REFLOW_LIVE_ROOM, REFLOW_ENDED_ROOM] {
            let info = parse_app_body(body);
            assert_eq!(info.artist, "Test User");
            assert_eq!(
                info.artist_url.as_deref(),
                Some("https://p3-webcast.example.com/avatar.image")
            );
        }

        // An ended room answered with a prompt also names the owner.
        let mut body: Value = serde_json::from_str(REFLOW_ENDED_ROOM).unwrap();
        body["data"]["prompts"] = json!("直播已结束");
        let info = parse_app_body(&body.to_string());
        assert!(!info.is_live);
        assert_eq!(info.artist, "Test User");
    }

    #[test]
    fn test_reflow_streamer_identity_without_owner_stays_empty() {
        for owner in [
            Value::Null,
            json!({}),
            json!({"nickname": "", "avatar_thumb": null}),
        ] {
            let mut body: Value = serde_json::from_str(REFLOW_LIVE_ROOM).unwrap();
            body["data"]["room"]["owner"] = owner.clone();
            let info = parse_app_body(&body.to_string());
            assert!(info.is_live, "owner={owner}");
            assert_eq!(info.artist, "", "owner={owner}");
            assert_eq!(info.artist_url, None, "owner={owner}");
        }
    }

    #[test]
    fn test_reflow_replay_room_is_offline() {
        for is_replay in [json!(true), json!(false), Value::Null] {
            let mut body: Value = serde_json::from_str(REFLOW_LIVE_ROOM).unwrap();
            body["data"]["room"]["is_replay"] = is_replay.clone();
            let info = parse_app_body(&body.to_string());
            let expect_live = is_replay != json!(true);
            assert_eq!(info.is_live, expect_live, "is_replay={is_replay}");
            assert_eq!(
                info.streams.is_empty(),
                !expect_live,
                "is_replay={is_replay}"
            );
        }
    }

    #[test]
    fn test_user_identity_takes_precedence_over_room_owner() {
        for mobile in [false, true] {
            let mut room = room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS);
            room["owner"] = json!({
                "nickname": "Owner Name",
                "avatar_thumb": {"url_list": ["https://example.com/owner.jpg"]}
            });
            let info = parse_room_fixture(room, mobile, StreamSource::Sdk);
            assert_eq!(info.artist, "Test User");
            assert_eq!(
                info.artist_url.as_deref(),
                Some("https://example.com/avatar.jpg")
            );
        }
    }

    #[tokio::test]
    #[ignore]
    async fn test_extract_live() {
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .init();

        let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None);
        let media_info = config.extract().await;

        if let Ok(media_info) = media_info {
            println!("{}", media_info.pretty_print());
        } else {
            println!("{:?}", media_info);
        }
    }

    #[tokio::test]
    #[ignore]
    async fn test_request_cookie_logic() {
        GlobalTtwidManager::set_global_ttwid("global_ttwid_for_test");
        let config_global = Douyin::new(TEST_URL.to_string(), default_client(), None, None)
            .ttwid_mode(TtwidManagementMode::Global);

        let mut request_global = DouyinRequest::new(
            config_global.extractor.cookies.clone(),
            &config_global,
            "123".to_string(),
        );
        request_global.ensure_ttwid().await.unwrap();
        assert_eq!(
            request_global.cookies.get("ttwid"),
            Some(&"global_ttwid_for_test".to_string())
        );

        let config_per_extractor_set =
            Douyin::new(TEST_URL.to_string(), default_client(), None, None)
                .ttwid("preset_ttwid".to_string());

        let mut request_per_extractor_set = DouyinRequest::new(
            config_per_extractor_set.extractor.cookies.clone(),
            &config_per_extractor_set,
            "123".to_string(),
        );
        request_per_extractor_set.ensure_ttwid().await.unwrap();
        assert_eq!(
            request_per_extractor_set.cookies.get("ttwid"),
            Some(&"preset_ttwid".to_string())
        );
    }

    #[test]
    fn test_is_account_banned() {
        let banned_user = DouyinUserInfo {
            id_str: "1",
            sec_uid: "1",
            nickname: "账号已注销".to_string(),
            avatar_thumb: Some(DouyinAvatarThumb {
                url_list: vec!["http://example.com/aweme_default_avatar.png".into()],
            }),
        };
        assert!(banned_user.is_cancelled());

        let active_user = DouyinUserInfo {
            id_str: "2",
            sec_uid: "2",
            nickname: "ActiveUser".to_string(),
            avatar_thumb: Some(DouyinAvatarThumb {
                url_list: vec!["http://example.com/real_avatar.png".into()],
            }),
        };
        assert!(!active_user.is_cancelled());
    }

    #[test]
    fn test_parse_pc_response_stream_ended() {
        let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None);
        let mut request =
            DouyinRequest::new(config.extractor.cookies.clone(), &config, "123".to_string());

        let json_response = r#"{
            "data": {
                "prompts": "直播已结束",
                "user": {
                    "id_str": "12345",
                    "sec_uid": "sec_uid_123",
                    "nickname": "Test User",
                    "avatar_thumb": {
                        "url_list": ["http://example.com/avatar.jpg"]
                    }
                },
                "data": [{
                    "id_str": "room_123",
                    "status": 4,
                    "title": "Test Room Title",
                    "cover": {
                        "url_list": ["http://example.com/cover.jpg"]
                    },
                    "stream_url": null
                }],
                "enter_room_id": "room_123"
            }
        }"#;

        let result = request.parse_pc_response(json_response);
        assert!(
            result.is_ok(),
            "Should return Ok for stream ended with data"
        );
        let media_info = result.unwrap();
        assert!(!media_info.is_live, "Should be offline");
        assert_eq!(media_info.title, "Test Room Title");
        assert_eq!(media_info.artist, "Test User");
    }

    #[tokio::test]
    async fn test_parse_pc_response_ended_no_user() {
        let json_response = r#"{
            "data": {
                "prompts": "直播已结束",
                "user": null,
                "data": [],
                "partition_road_map": {},
                "enter_room_id": "123"
            }
        }"#;

        let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None);
        let mut request =
            DouyinRequest::new(config.extractor.cookies.clone(), &config, "123".to_string());

        let result = request.parse_pc_response(json_response);
        assert!(
            result.is_ok(),
            "Should successfully parse ended stream with no user data as offline"
        );
        let media_info = result.unwrap();
        assert!(!media_info.is_live);
    }

    #[tokio::test]
    async fn a_private_room_is_unrecordable_and_an_ended_one_is_offline() {
        use crate::media::UnrecordableReason;

        let user = json!({
            "id_str": "12345", "sec_uid": "sec_uid_123", "nickname": "Test User"
        });
        let private = "你不在主播设置的可见范围内";
        // Each room is asked for with the user's own `ttwid`, which the global
        // mode must not replace: only the listed replies are served.
        for (prompt, user, enter_mode, force_mobile, requests) in [
            (private, &user, 0, false, 1),
            (private, &Value::Null, 0, false, 1),
            (private, &user, 0, true, 2),
            (private, &user, 1, true, 1),
            (private, &Value::Null, 0, true, 1),
            ("直播已结束", &user, 0, false, 1),
            ("直播已结束", &user, 0, true, 2),
        ] {
            let body = json!({
                "status_code": 0,
                "data": {
                    "prompts": prompt, "user": user, "data": [],
                    "enter_room_id": "7654321", "enter_mode": enter_mode
                }
            });
            let replies = (0..requests)
                .map(|_| Reply::json("200 OK", body.to_string()))
                .collect();
            let (base, received) = serve_in_order(replies).await;
            let config = Douyin::new(
                TEST_URL.to_string(),
                default_client(),
                None,
                Some(json!({"ttwid": "own_device", "ttwid_management_mode": "global"})),
            )
            .force_mobile_api(force_mobile);
            let mut request =
                DouyinRequest::new(Default::default(), &config, "PenguinVal".to_string())
                    .with_endpoints(local_endpoints(&base));
            let info = request.extract().await.unwrap();

            let case = format!("{prompt}, user={user}, mode={enter_mode}, mobile={force_mobile}");
            assert!(!info.is_live, "{case}");
            assert_eq!(
                info.unrecordable.map(|info| info.reason),
                (prompt == private).then_some(UnrecordableReason::PermissionRestricted),
                "{case}"
            );
            let received = received.lock().unwrap();
            assert_eq!(received.len(), requests, "{case}");
            assert!(
                received.iter().all(|r| r.contains("ttwid=own_device")),
                "{case}"
            );
        }
    }

    #[test]
    fn refused_room_reports_the_platform_prompt_in_both_modes() {
        let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None);
        let mut request =
            DouyinRequest::new(config.extractor.cookies.clone(), &config, "123".to_string());
        let body = r#"{"data":{"prompts":"该内容\u6682\u65f6无法查看"},"status_code":4001038}"#;

        for error in [
            request.parse_pc_response(body).unwrap_err(),
            request
                .extract_user_info_from_pc_response(body)
                .unwrap_err(),
        ] {
            assert!(
                matches!(&error, ExtractorError::ValidationError(message) if message.contains("该内容暂时无法查看")),
                "{error:?}"
            );
        }
    }

    #[test]
    fn negative_v_bit_rate_maps_to_zero_without_wrapping() {
        let mut room = room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS);
        room["stream_url"]["live_core_sdk_data"]["pull_data"]["options"]["qualities"][0]["v_bit_rate"] =
            json!(-1);
        let info = parse_room_fixture(room, false, StreamSource::Sdk);
        assert!(!info.streams.is_empty());
        for s in &info.streams {
            assert_eq!(s.bitrate, 0);
        }
    }

    fn local_endpoints(base: &str) -> DouyinEndpoints {
        let base = base.trim_end_matches('/');
        DouyinEndpoints {
            enter_url: format!("{base}/webcast/room/web/enter/").into(),
            info_by_user_url: format!("{base}/webcast/room/info_by_user/").into(),
            reflow_url: format!("{base}/webcast/room/reflow/info/").into(),
            ttwid_register_url: format!("{base}/ttwid/union/register/").into(),
        }
    }

    fn app_only_pc_body(user_id: &str, enter_room_id: &str) -> String {
        json!({
            "status_code": 0,
            "data": {
                "data": [],
                "enter_room_id": enter_room_id,
                "enter_mode": 1,
                "room_status": 1,
                "user": {
                    "id_str": user_id,
                    "sec_uid": "MS4wLjABAAAA_test_sec_uid",
                    "nickname": "Radio Host",
                    "avatar_thumb": {"url_list": ["https://example.com/radio-avatar.jpg"]}
                }
            }
        })
        .to_string()
    }

    fn user_room_live_body(room_id: &str) -> String {
        let mut room = room_fixture(StreamSource::Sdk, LIVE_FLV, LIVE_HLS);
        room["id_str"] = json!(room_id);
        room["finish_time"] = json!(1796842739_i64);
        room["last_ping_time"] = json!(1796842739_i64);
        room["finish_reason"] = json!(0);
        room["is_replay"] = json!(false);
        // Exercise null-tolerant fields observed/possible on sparse radio room payloads:
        // missing `extra`, null `pull_datas`, and null optional fields in `stream_data`.
        room["stream_url"].as_object_mut().unwrap().remove("extra");
        room["stream_url"]["pull_datas"] = Value::Null;
        room["stream_url"]["live_core_sdk_data"]["pull_data"]["stream_data"] = json!(
            json!({
                "data": {
                    "origin": {
                        "main": {
                            "flv": LIVE_FLV,
                            "hls": LIVE_HLS,
                            "tile": Value::Null,
                            "enableEncryption": Value::Null
                        }
                    }
                }
            })
            .to_string()
        );
        room["owner"] = json!({
            "nickname": "Owner Fallback",
            "avatar_thumb": {"url_list": ["https://example.com/owner.jpg"]}
        });
        json!({"status_code": 0, "data": room}).to_string()
    }

    #[tokio::test]
    async fn app_only_room_falls_back_to_info_by_user_with_room_id_and_identity() {
        for (force_mobile, user_id, enter_room_id, expected_param) in [
            (false, "545777454208924", "", ("user_id", "545777454208924")),
            // `"0"` pins `normalize_room_id` filtering zero room IDs; stale non-empty
            // room IDs on app-only rooms must also route to `info_by_user` rather than reflow.
            (true, "545777454208924", "0", ("user_id", "545777454208924")),
            (
                true,
                "545777454208924",
                "9999999999999999999",
                ("user_id", "545777454208924"),
            ),
            (false, "0", "", ("sec_user_id", "MS4wLjABAAAA_test_sec_uid")),
        ] {
            let (base, received) = serve_in_order(vec![
                ("200 OK", app_only_pc_body(user_id, enter_room_id)),
                ("200 OK", user_room_live_body("7717367058983389971")),
            ])
            .await;

            let config = Douyin::new(
                "https://live.douyin.com/cc520qaq".to_string(),
                default_client(),
                None,
                None,
            )
            .ttwid("test_ttwid".to_string())
            .force_mobile_api(force_mobile);
            let mut request = DouyinRequest::new(
                config.extractor.cookies.clone(),
                &config,
                "cc520qaq".to_string(),
            )
            .with_endpoints(local_endpoints(&base));

            let info = request.extract().await.unwrap();
            assert!(info.is_live, "force_mobile={force_mobile}, uid={user_id}");
            assert!(info.streams.iter().any(|s| s.url == LIVE_FLV));
            assert!(info.streams.iter().any(|s| s.url == LIVE_HLS));
            assert_eq!(
                info.extras
                    .as_ref()
                    .and_then(|e| e.get("id_str"))
                    .map(String::as_str),
                Some("7717367058983389971")
            );
            assert_eq!(info.artist, "Radio Host");
            assert_eq!(
                info.artist_url.as_deref(),
                Some("https://example.com/radio-avatar.jpg")
            );
            if user_id != "0" {
                assert_eq!(
                    info.platform_metadata.unwrap().data,
                    json!({"web_rid": "cc520qaq", "user_id": user_id})
                );
            } else {
                assert!(info.platform_metadata.is_none());
            }

            let reqs = received.lock().unwrap();
            assert_eq!(reqs.len(), 2);
            let target = reqs[1]
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap();
            let parsed = url::Url::parse(&format!("http://localhost{target}")).unwrap();
            assert_eq!(parsed.path(), "/webcast/room/info_by_user/");
            let query: Vec<(String, String)> = parsed.query_pairs().into_owned().collect();
            assert!(query.contains(&("aid".to_string(), "6383".to_string())));
            assert!(query.contains(&("device_platform".to_string(), "web".to_string())));
            assert!(query.contains(&(expected_param.0.to_string(), expected_param.1.to_string())));
            if user_id == "0" {
                assert!(
                    !query.iter().any(|(k, _)| k == "user_id"),
                    "zero uid must not be sent: {query:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn info_by_user_distinguishes_offline_errors_schema_drift_and_verify_challenge() {
        let pc_body = app_only_pc_body("545777454208924", "0");
        let config = Douyin::new(
            "https://live.douyin.com/cc520qaq".to_string(),
            default_client(),
            None,
            None,
        )
        .ttwid("test_ttwid".to_string());

        // Offline empty object {} and offline prompt both preserve cached user & metadata.
        for body in [
            r#"{"status_code": 0, "data": {}}"#,
            r#"{"status_code": 0, "data": {"prompts": "直播已结束"}}"#,
        ] {
            let mut request = DouyinRequest::new(
                config.extractor.cookies.clone(),
                &config,
                "cc520qaq".to_string(),
            );
            request
                .extract_user_info_from_pc_response(&pc_body)
                .unwrap();
            let info = request.parse_user_room_response(body).unwrap();
            assert!(!info.is_live, "body={body}");
            assert_eq!(info.artist, "Radio Host");
            assert_eq!(
                info.artist_url.as_deref(),
                Some("https://example.com/radio-avatar.jpg")
            );
            assert_eq!(
                info.platform_metadata.unwrap().data,
                json!({"web_rid": "cc520qaq", "user_id": "545777454208924"})
            );
        }

        // Error envelopes, missing `data`, unrecognized JSON (e.g. challenge bodies), and
        // non-offline prompts (even under status_code=0) must fail validation rather than
        // misreporting offline.
        for (body, expected_substr) in [
            (r#"{"status_code": 10002, "data": {}}"#, "Unknown error"),
            (
                r#"{"status_code": 10011, "data": {"message": "Request params error", "prompts": "当前服务繁忙，请稍后重试"}}"#,
                "当前服务繁忙，请稍后重试",
            ),
            (
                r#"{"status_code": 0, "data": {"prompts": "房间异常"}}"#,
                "房间异常",
            ),
            (r#"{"status_code": 0}"#, "Missing data"),
            (r#"{}"#, "Unknown error"),
            (r#"{"code": "10000", "type": "verify"}"#, "Unknown error"),
        ] {
            let mut request = DouyinRequest::new(
                config.extractor.cookies.clone(),
                &config,
                "cc520qaq".to_string(),
            );
            let err = request.parse_user_room_response(body).unwrap_err();
            assert!(
                matches!(err, ExtractorError::ValidationError(ref msg) if msg.contains(expected_substr)),
                "body={body}, expected={expected_substr}, err={err:?}"
            );
        }

        // Non-empty data with broken schema must surface JsonError rather than silent offline.
        let mut request = DouyinRequest::new(
            config.extractor.cookies.clone(),
            &config,
            "cc520qaq".to_string(),
        );
        let err = request
            .parse_user_room_response(r#"{"status_code": 0, "data": {"id_str": 123}}"#)
            .unwrap_err();
        assert!(matches!(err, ExtractorError::JsonError(_)), "err={err:?}");

        // Verification challenge headers (with empty or JSON challenge body) must fail validation.
        for challenge_body in ["", r#"{"code":"10000","type":"verify"}"#] {
            let (base, _) = serve_in_order(vec![
                Reply::json("200 OK", pc_body.clone()),
                Reply::raw("200 OK", "application/json", challenge_body)
                    .header("bdturing-verify", r#"{"code":"10000","type":"verify"}"#),
            ])
            .await;
            let mut request = DouyinRequest::new(
                config.extractor.cookies.clone(),
                &config,
                "cc520qaq".to_string(),
            )
            .with_endpoints(local_endpoints(&base));
            let err = request.extract().await.unwrap_err();
            assert!(
                matches!(err, ExtractorError::ValidationError(ref msg) if msg.contains("Verification challenge")),
                "challenge_body={challenge_body}, err={err:?}"
            );
        }
    }

    #[tokio::test]
    async fn pc_empty_room_routing_handles_web_offline_and_preserves_reflow_fallback() {
        // Explicit web offline (room_status=2) with empty data finishes in a single request
        // for both default and force_mobile_api modes.
        let offline_pc = json!({
            "status_code": 0,
            "data": {
                "data": [],
                "enter_room_id": "",
                "enter_mode": 0,
                "room_status": 2,
                "user": {
                    "id_str": "12345",
                    "sec_uid": "sec_12345",
                    "nickname": "Offline Host"
                }
            }
        })
        .to_string();
        for force_mobile in [false, true] {
            let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None)
                .ttwid("test_ttwid".to_string())
                .force_mobile_api(force_mobile);
            let (base, received) = serve_in_order(vec![("200 OK", offline_pc.clone())]).await;
            let mut request = DouyinRequest::new(
                config.extractor.cookies.clone(),
                &config,
                "PenguinVal".to_string(),
            )
            .with_endpoints(local_endpoints(&base));
            let info = request.extract().await.unwrap();
            assert!(!info.is_live, "force_mobile={force_mobile}");
            assert_eq!(info.artist, "Offline Host");
            assert_eq!(received.lock().unwrap().len(), 1);
        }

        let config = Douyin::new(TEST_URL.to_string(), default_client(), None, None)
            .ttwid("test_ttwid".to_string());

        // Non-app-only empty data with a valid enter_room_id and sec_uid still falls back to reflow/info.
        let reflow_pc = json!({
            "status_code": 0,
            "data": {
                "data": [],
                "enter_room_id": "7000000000000000001",
                "enter_mode": 0,
                "room_status": 0,
                "user": {
                    "id_str": "100000000000",
                    "sec_uid": "MS4wLjABAAAA_test_sec_uid",
                    "nickname": "Test User"
                }
            }
        })
        .to_string();
        let (base, received) = serve_in_order(vec![
            Reply::json("200 OK", reflow_pc),
            Reply::json("200 OK", REFLOW_LIVE_ROOM),
        ])
        .await;
        let mut request = DouyinRequest::new(
            config.extractor.cookies.clone(),
            &config,
            "PenguinVal".to_string(),
        )
        .with_endpoints(local_endpoints(&base));
        let info = request.extract().await.unwrap();
        assert!(info.is_live);
        {
            let reqs = received.lock().unwrap();
            assert_eq!(reqs.len(), 2);
            let second_line = reqs[1].lines().next().unwrap_or("");
            assert!(
                second_line.contains("/webcast/room/reflow/info/"),
                "second_line={second_line}"
            );
            assert!(
                second_line.contains("room_id=7000000000000000001"),
                "second_line={second_line}"
            );
        }

        // When sec_uid is blank/empty, reflow cannot run; route to info_by_user using user_id.
        let missing_sec_pc = json!({
            "status_code": 0,
            "data": {
                "data": [],
                "enter_room_id": "7000000000000000001",
                "enter_mode": 0,
                "room_status": 0,
                "user": {
                    "id_str": "545777454208924",
                    "sec_uid": "   ",
                    "nickname": "Radio Host"
                }
            }
        })
        .to_string();
        let (base, received) = serve_in_order(vec![
            ("200 OK", missing_sec_pc),
            ("200 OK", user_room_live_body("7717367058983389971")),
        ])
        .await;
        let mut request = DouyinRequest::new(
            config.extractor.cookies.clone(),
            &config,
            "PenguinVal".to_string(),
        )
        .with_endpoints(local_endpoints(&base));
        let info = request.extract().await.unwrap();
        assert!(info.is_live);
        let reqs = received.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(
            reqs[1]
                .lines()
                .next()
                .unwrap_or("")
                .contains("/webcast/room/info_by_user/")
        );
    }

    #[tokio::test]
    async fn web_enter_degraded_ttwid_retries_once_and_aligns_web_request_hygiene() {
        let make_pc_body = |qualities: serde_json::Map<String, Value>| {
            json!({
                "status_code": 0,
                "data": {
                    "enter_room_id": "7717367058983389971",
                    "enter_mode": 0,
                    "room_status": 0,
                    "user": {"id_str": "545777454208924", "sec_uid": "MS4wLjABAAAA_test", "nickname": "Host"},
                    "data": [{
                        "id_str": "7717367058983389971",
                        "status": 2,
                        "title": "Live",
                        "stream_url": {
                            "live_core_sdk_data": {
                                "pull_data": {
                                    "options": {"qualities": []},
                                    "stream_data": json!({"data": qualities}).to_string()
                                }
                            }
                        }
                    }]
                }
            })
            .to_string()
        };

        let degraded_body = make_pc_body(serde_json::Map::from_iter([(
            "origin".to_string(),
            json!({"main": {"flv": "https://pull-flv.example.com/stream_hd.flv", "hls": ""}}),
        )]));
        let upgraded_body = make_pc_body(serde_json::Map::from_iter([
            (
                "origin".to_string(),
                json!({"main": {"flv": "https://pull-flv.example.com/stream_or4.flv", "hls": ""}}),
            ),
            (
                "uhd".to_string(),
                json!({"main": {"flv": "https://pull-flv.example.com/stream_uhd.flv", "hls": ""}}),
            ),
        ]));
        let sd_only_body = make_pc_body(serde_json::Map::from_iter([(
            "sd".to_string(),
            json!({"main": {"flv": "https://pull-flv.example.com/stream_sd.flv", "hls": ""}}),
        )]));

        // 1. Auto-fetched anonymous ttwid (with a non-auth cookie) hitting degraded bucket rotates
        // ttwid once, upgrades streams, sends a single Cookie header, sets `browser_name=Chrome`,
        // omits `hevc_supported`, drops degraded Set-Cookie state, and sorts/percent-encodes query.
        let (base, received) = serve_in_order(vec![
            Reply::json("200 OK", "{}").header("set-cookie", "ttwid=bad_bucket; Path=/"),
            Reply::json("200 OK", degraded_body.clone())
                .header("set-cookie", "degraded_sticky=1; Path=/"),
            Reply::json("200 OK", "{}").header("set-cookie", "ttwid=good_bucket; Path=/"),
            Reply::json("200 OK", upgraded_body),
        ])
        .await;
        let config = Douyin::new(
            TEST_URL.to_string(),
            default_client(),
            Some("s_v_web_id=visitor_1".to_string()),
            None,
        )
        .ttwid_mode(TtwidManagementMode::PerExtractor);
        let mut req = DouyinRequest::new(
            config.extractor.cookies.clone(),
            &config,
            "PenguinVal".to_string(),
        )
        .with_endpoints(local_endpoints(&base));
        let info = req.extract().await.unwrap();
        assert!(info.is_live);
        assert_eq!(
            info.streams[0].url,
            "https://pull-flv.example.com/stream_or4.flv"
        );
        {
            let reqs = received.lock().unwrap();
            assert_eq!(reqs.len(), 4);
            let first_enter = &reqs[1];
            let target = first_enter
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap();
            let (query_without_sig, encoded_sig) = target
                .split_once('?')
                .unwrap()
                .1
                .rsplit_once("&a_bogus=")
                .expect("web/enter must carry a_bogus");
            assert!(query_without_sig.contains("browser_name=Chrome"));
            let keys: Vec<&str> = query_without_sig
                .split('&')
                .map(|pair| pair.split('=').next().unwrap())
                .collect();
            let mut sorted_keys = keys.clone();
            sorted_keys.sort_unstable();
            assert_eq!(keys, sorted_keys, "query params must be sorted");
            assert!(!encoded_sig.is_empty());
            assert!(!encoded_sig.contains("%25"), "must not double-encode");
            assert!(
                encoded_sig
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric()
                        || matches!(b, b'-' | b'_' | b'.' | b'~' | b'%')),
                "a_bogus must be RFC-3986 percent-encoded: {encoded_sig}"
            );
            let lower_first = first_enter.to_ascii_lowercase();
            assert_eq!(
                lower_first.matches("\r\ncookie:").count(),
                1,
                "must emit exactly one Cookie header"
            );
            assert!(!lower_first.contains("hevc_supported="));
            assert!(lower_first.contains("ttwid=bad_bucket"));
            let lower_retry = reqs[3].to_ascii_lowercase();
            assert_eq!(lower_retry.matches("\r\ncookie:").count(), 1);
            assert!(lower_retry.contains("ttwid=good_bucket"));
            assert!(!lower_retry.contains("ttwid=bad_bucket"));
            assert!(!lower_retry.contains("degraded_sticky=1"));
        }

        // 2. Refresh/retry failure, same-ttwid echo, still-degraded retry, or sd-only downgrade
        // all preserve the original 720p live MediaInfo and stop after at most 1 retry.
        for (replies, expected_reqs) in [
            (
                vec![
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=bad_bucket; Path=/"),
                    Reply::json("200 OK", degraded_body.clone()),
                    Reply::json("500 Internal Server Error", "{}"),
                ],
                3,
            ),
            (
                vec![
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=bad_bucket; Path=/"),
                    Reply::json("200 OK", degraded_body.clone()),
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=bad_bucket; Path=/"),
                ],
                3,
            ),
            (
                vec![
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=bad_bucket; Path=/"),
                    Reply::json("200 OK", degraded_body.clone()),
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=good_bucket; Path=/"),
                    Reply::json("500 Internal Server Error", "{}"),
                ],
                4,
            ),
            (
                vec![
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=bad_bucket; Path=/"),
                    Reply::json("200 OK", degraded_body.clone()),
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=good_bucket; Path=/"),
                    Reply::json("200 OK", degraded_body.clone()),
                ],
                4,
            ),
            (
                vec![
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=bad_bucket; Path=/"),
                    Reply::json("200 OK", degraded_body.clone()),
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=good_bucket; Path=/"),
                    Reply::json("200 OK", sd_only_body),
                ],
                4,
            ),
        ] {
            let (base_fb, received_fb) = serve_in_order(replies).await;
            let anon_cfg = Douyin::new(TEST_URL.to_string(), default_client(), None, None)
                .ttwid_mode(TtwidManagementMode::PerExtractor);
            let mut req_fb = DouyinRequest::new(
                anon_cfg.extractor.cookies.clone(),
                &anon_cfg,
                "PenguinVal".to_string(),
            )
            .with_endpoints(local_endpoints(&base_fb));
            let kept = req_fb.extract().await.unwrap();
            assert!(kept.is_live);
            assert_eq!(
                kept.streams[0].url,
                "https://pull-flv.example.com/stream_hd.flv"
            );
            assert_eq!(received_fb.lock().unwrap().len(), expected_reqs);
        }

        // 3. Explicit ttwid (builder or cookie) and auth cookies never trigger a refresh retry
        // and still emit exactly one Cookie header.
        for (cookies, explicit_ttwid, expected_reqs) in [
            (None, Some("explicit_ttwid".to_string()), 1),
            (Some("ttwid=cookie_ttwid".to_string()), None, 1),
            (Some("sessionid=auth_cookie".to_string()), None, 2),
            (Some("sessionid_ss=auth_cookie".to_string()), None, 2),
        ] {
            let replies = if expected_reqs == 1 {
                vec![Reply::json("200 OK", degraded_body.clone())]
            } else {
                vec![
                    Reply::json("200 OK", "{}").header("set-cookie", "ttwid=bad_bucket; Path=/"),
                    Reply::json("200 OK", degraded_body.clone()),
                ]
            };
            let (base_no_retry, received_no_retry) = serve_in_order(replies).await;
            let mut cfg = Douyin::new(TEST_URL.to_string(), default_client(), cookies, None)
                .ttwid_mode(TtwidManagementMode::PerExtractor);
            if let Some(t) = explicit_ttwid {
                cfg = cfg.ttwid(t);
            }
            let mut req_no = DouyinRequest::new(
                cfg.extractor.cookies.clone(),
                &cfg,
                "PenguinVal".to_string(),
            )
            .with_endpoints(local_endpoints(&base_no_retry));
            let res = req_no.extract().await.unwrap();
            assert!(res.is_live);
            let reqs = received_no_retry.lock().unwrap();
            assert_eq!(reqs.len(), expected_reqs);
            let enter_req = reqs.last().unwrap().to_ascii_lowercase();
            assert_eq!(enter_req.matches("\r\ncookie:").count(), 1);
        }
    }
}
