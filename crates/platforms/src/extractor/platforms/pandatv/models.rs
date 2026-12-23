use serde::Deserialize;

use crate::extractor::utils::lenient;

#[derive(Deserialize, Debug)]
pub struct PandaTvBjResponse {
    pub result: bool,
    pub message: Option<String>,
    pub media: Option<PandaTvMedia>,
    #[serde(rename = "bjInfo")]
    pub bj_info: Option<PandaTvBjInfo>,
}

#[derive(Deserialize, Debug)]
pub struct PandaTvMedia {
    #[serde(rename = "userId")]
    pub user_id: String,
    #[serde(rename = "isAdult")]
    pub is_adult: bool,
    #[serde(rename = "isPw")]
    pub is_pw: bool,
    #[serde(rename = "isLive")]
    pub is_live: bool,
    #[serde(rename = "onAirType")]
    pub on_air_type: Option<String>,
    #[serde(rename = "liveType")]
    pub live_type: Option<String>,
    #[serde(rename = "thumbUrl")]
    pub thumb_url: String,
    #[serde(rename = "userImg")]
    pub user_img: String,
}

#[derive(Deserialize, Debug)]
pub struct PandaTvBjInfo {
    pub id: String,
    pub nick: String,
    #[serde(rename = "channelTitle")]
    pub channel_title: String,
}

/// Only `result` is guaranteed on every `/v1/live/play` reply. Error responses
/// (e.g. `castEnd`, region blocks, wrong password) carry `result == false` and
/// `message` but omit the success payload, so every other field is `Option` to
/// keep the `result`/`message` check in `PandaTV::get_live_info` reachable.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PandaTvLiveResponse {
    pub media: Option<PandaTvLiveMedia>,
    #[serde(rename = "PlayList")]
    pub play_list: Option<PandaTvLivePlayList>,
    pub chat_server: Option<PandaTvLiveChatServer>,
    pub result: bool,
    pub message: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PandaTvLiveMedia {
    pub category: String,
    /// People watching now.
    #[serde(default, deserialize_with = "lenient")]
    pub user: Option<u64>,
    #[expect(dead_code, reason = "size of the source video")]
    #[serde(default, deserialize_with = "lenient")]
    pub size_width: Option<u32>,
    #[expect(dead_code, reason = "size of the source video")]
    #[serde(default, deserialize_with = "lenient")]
    pub size_height: Option<u32>,
    pub start_time: String,
    pub is_live: bool,
    pub on_air_type: String,
    pub live_type: String,
}

#[derive(Deserialize, Debug)]
pub struct PandaTvLivePlayList {
    pub hls: Vec<PandaTvLiveHlsStream>,
}

#[derive(Deserialize, Debug)]
pub struct PandaTvLiveHlsStream {
    pub url: String,
}

#[derive(Deserialize, Debug)]
pub struct PandaTvLiveChatServer {
    pub t: i64,
    pub token: String,
}
