use serde::Deserialize;

use crate::extractor::utils::lenient;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwitchResponse {
    pub data: Option<Data>,
    pub errors: Option<Vec<TwitchError>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwitchError {
    pub message: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Data {
    pub user_or_error: Option<UserOrError>,
    pub user: Option<User>,
}

/// A `User`, or a `UserDoesNotExist` that carries only `reason` (`UNKNOWN`
/// for no such login, `TOS_*` or `DMCA` for a suspension), so the user
/// fields default when absent.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserOrError {
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default, rename = "profileImageURL")]
    pub profile_image_url: String,
    pub stream: Option<Stream>,
    #[serde(rename = "__typename")]
    pub typename: String,
}

// Structs for User (from the second object)
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    #[serde(default)]
    pub last_broadcast: Option<LastBroadcast>,
    #[serde(default)]
    pub stream: Option<Stream>,
}

// Common structs used by both User and UserOrError
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stream {
    /// Only the `ChannelShell` answer has it.
    #[serde(default, deserialize_with = "lenient")]
    pub viewers_count: Option<u64>,
    #[serde(rename = "type")]
    pub stream_type: Option<String>,
    pub created_at: Option<String>,
    pub game: Option<Game>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastBroadcast {
    pub title: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PlaybackAccessTokenResponse {
    pub data: Option<PlaybackAccessTokenData>,
    #[serde(default)]
    pub errors: Vec<TwitchError>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackAccessTokenData {
    /// Null when the channel is offline or does not exist.
    pub stream_playback_access_token: Option<PlaybackAccessToken>,
}

#[derive(Debug, Deserialize)]
pub struct ViewerAccessResponse {
    pub data: Option<ViewerAccessData>,
}

#[derive(Debug, Deserialize)]
pub struct ViewerAccessData {
    pub user: Option<ViewerAccessUser>,
}

#[derive(Debug, Deserialize)]
pub struct ViewerAccessUser {
    pub stream: Option<ViewerAccessStream>,
}

#[derive(Debug, Deserialize)]
pub struct ViewerAccessStream {
    #[serde(rename = "self")]
    pub viewer: Option<StreamViewer>,
}

/// The stream as seen by the account, or by a guest.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamViewer {
    pub can_watch: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct PlaybackAccessToken {
    pub value: String,
    pub signature: String,
}
