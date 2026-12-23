use serde::Deserialize;

use crate::extractor::utils::lenient;

#[derive(Debug, Deserialize)]
pub struct PicartoResponse {
    pub channel: Option<Channel>,
    #[serde(rename = "getLoadBalancerUrl")]
    pub load_balancer: Option<LoadBalancer>,
    #[serde(rename = "getMultiStreams")]
    pub get_multi_streams: Option<GetMultiStreams>,
}

#[derive(Debug, Deserialize)]
pub struct Channel {
    pub id: u64,
    #[expect(dead_code, reason = "who may watch the channel")]
    #[serde(default, deserialize_with = "lenient")]
    pub adult: Option<bool>,
    pub avatar: String,
    pub name: String,
    #[expect(dead_code, reason = "who may watch the channel")]
    #[serde(default, deserialize_with = "lenient")]
    pub private: Option<bool>,
    pub title: String,
    pub streaming: bool,
    pub categories: Option<Vec<Category>>,
}

#[derive(Debug, Deserialize)]
pub struct Category {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct LoadBalancer {
    pub url: String,
}

#[derive(Debug, Deserialize)]
pub struct GetMultiStreams {
    pub streams: Vec<Stream>,
}

#[derive(Debug, Deserialize)]
pub struct Stream {
    pub id: u64,
    #[serde(default, deserialize_with = "lenient")]
    pub viewers: Option<u64>,
    pub stream_name: String,
    #[serde(default, deserialize_with = "lenient")]
    pub thumbnail_image: Option<String>,
}
