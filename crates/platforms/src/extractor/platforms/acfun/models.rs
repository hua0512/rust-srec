use serde::Deserialize;

use crate::extractor::utils::lenient;

#[derive(Debug, Deserialize)]
pub struct VisitorLoginResponse {
    pub result: i32,
    pub error_msg: Option<String>,
    // Present only when result == 0; error payloads omit these, so they must be
    // Option for deserialization to reach the result check in Acfun::extract.
    #[serde(rename = "userId")]
    pub user_id: Option<i64>,
    #[serde(rename = "acfun.api.visitor_st")]
    pub visitor_st: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct StartPlayResponse {
    pub result: i32,
    pub error_msg: Option<String>,
    pub data: Option<StartPlayData>,
}

#[derive(Debug, Deserialize)]
pub struct StartPlayData {
    pub caption: String,
    #[serde(rename = "videoPlayRes")]
    pub video_play_res: String,
    #[serde(rename = "liveStartTime")]
    pub live_start_time: i64,
}

/// Room details, which recording does not depend on.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveInfo {
    #[serde(default, deserialize_with = "lenient")]
    pub user: Option<LiveUser>,
    /// The same picture on several hosts.
    #[serde(default, deserialize_with = "lenient")]
    pub cover_urls: Option<Vec<String>>,
    #[serde(default, rename = "type", deserialize_with = "lenient")]
    pub category: Option<LiveCategory>,
    /// People watching now.
    #[serde(default, deserialize_with = "lenient")]
    pub online_count: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveUser {
    #[serde(default, deserialize_with = "lenient")]
    pub name: Option<String>,
    /// The profile picture.
    #[serde(default, deserialize_with = "lenient")]
    pub head_url: Option<String>,
}

/// Such as `主机单机` in `游戏直播`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCategory {
    pub name: String,
    pub category_name: String,
}

#[derive(Debug, Deserialize)]
pub struct VideoPlayRes {
    #[serde(rename = "liveAdaptiveManifest")]
    pub live_adaptive_manifest: Vec<LiveAdaptiveManifest>,
}

#[derive(Debug, Deserialize)]
pub struct LiveAdaptiveManifest {
    #[serde(rename = "adaptationSet")]
    pub adaptation_set: AdaptationSet,
}

#[derive(Debug, Deserialize)]
pub struct AdaptationSet {
    pub representation: Vec<Representation>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Representation {
    pub url: String,
    pub bitrate: u32,
    pub media_type: String,
    pub level: u32,
    pub name: String,
    #[expect(dead_code, reason = "marks a quality AcFun does not offer")]
    #[serde(default, deserialize_with = "lenient")]
    pub hidden: Option<bool>,
}
