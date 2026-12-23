use serde::Deserialize;

use crate::extractor::utils::lenient;

#[derive(Debug, Deserialize)]
pub struct TwitcastingData {
    /// Missing when the account has never broadcast or does not exist.
    pub movie: Option<Movie>,
    #[serde(rename = "tc-hls")]
    pub tc_hls: Option<StreamContainer>,
    #[expect(
        dead_code,
        reason = "low-latency streams over WebSocket, which cannot be recorded yet"
    )]
    #[serde(default, deserialize_with = "lenient")]
    pub llfmp4: Option<StreamContainer>,
    #[expect(
        dead_code,
        reason = "low-latency streams over WebSocket, which cannot be recorded yet"
    )]
    #[serde(default, rename = "llfmp4.h265", deserialize_with = "lenient")]
    pub llfmp4_h265: Option<StreamContainer>,
}

#[derive(Debug, Deserialize)]
pub struct Movie {
    pub live: bool,
}

#[derive(Debug, Deserialize)]
pub struct StreamContainer {
    pub streams: Streams,
}

#[derive(Debug, Deserialize)]
pub struct Streams {
    // Set for `tc-hls`.
    #[serde(default)]
    pub medium: Option<String>,
    #[serde(default)]
    pub low: Option<String>,
    #[serde(default)]
    pub high: Option<String>,

    // Set for `llfmp4`.
    #[expect(dead_code, reason = "WebSocket streams cannot be recorded yet")]
    #[serde(default, deserialize_with = "lenient")]
    pub mobilesource: Option<String>,
    #[expect(dead_code, reason = "WebSocket streams cannot be recorded yet")]
    #[serde(default, deserialize_with = "lenient")]
    pub main: Option<String>,
    #[expect(dead_code, reason = "WebSocket streams cannot be recorded yet")]
    #[serde(default, deserialize_with = "lenient")]
    pub base: Option<String>,
}
