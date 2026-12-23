#![expect(
    unused,
    reason = "API response models include fields not consumed by the extractor"
)]
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwitchResponse {
    pub data: Option<Data>,
    pub errors: Option<Vec<TwitchError>>,
    // pub extensions: Extensions,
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extensions {
    pub duration_milliseconds: u64,
    pub operation_name: String,
    pub request_id: String,
}

/// A `User`, or a `UserDoesNotExist` that carries only `reason` (`UNKNOWN`
/// for no such login, `TOS_*` or `DMCA` for a suspension), so the user
/// fields default when absent.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserOrError {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub login: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub primary_color_hex: Option<String>,
    #[serde(default, rename = "profileImageURL")]
    pub profile_image_url: String,
    pub stream: Option<Stream>,
    #[serde(rename = "__typename")]
    pub typename: String,
    // pub channel: Channel,
}

// Structs for User (from the second object)
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    #[serde(default)]
    pub primary_color_hex: Option<String>,
    #[serde(default)]
    pub roles: Option<UserRoles>,
    #[serde(rename = "profileImageURL")]
    pub profile_image_url: String,
    #[serde(default)]
    pub primary_team: Option<PrimaryTeam>,
    // pub squad_stream: Option<serde_json::Value>,
    #[serde(default)]
    pub channel: Option<Channel>,
    #[serde(default)]
    pub last_broadcast: Option<LastBroadcast>,
    #[serde(default)]
    pub stream: Option<Stream>,
    #[serde(rename = "__typename")]
    pub typename: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserRoles {
    pub is_partner: bool,
    #[serde(default)]
    pub is_participating_dj: Option<bool>,
    #[serde(rename = "__typename")]
    pub typename: String,
}

// Common structs used by both User and UserOrError
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stream {
    pub id: String,
    #[serde(default)]
    pub viewers_count: Option<u64>,
    #[serde(rename = "__typename")]
    pub typename: String,
    #[serde(rename = "type")]
    pub stream_type: Option<String>,
    pub created_at: Option<String>,
    pub game: Option<Game>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub id: String,
    pub name: String,
    #[serde(rename = "__typename")]
    pub typename: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    #[serde(rename = "__typename")]
    pub typename: String,
    #[serde(default, rename = "self")]
    pub self_edge: Option<ChannelSelfEdge>,
    pub trailer: Option<Trailer>,
    // #[serde(default)]
    // pub home: Option<serde_json::Value>,
    // #[serde(default)]
    // pub chanlets: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelSelfEdge {
    pub is_authorized: bool,
    pub restriction_type: Option<String>,
    #[serde(rename = "__typename")]
    pub typename: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trailer {
    pub video: Option<serde_json::Value>,
    #[serde(rename = "__typename")]
    pub typename: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrimaryTeam {
    pub id: String,
    pub name: String,
    pub display_name: String,
    #[serde(rename = "__typename")]
    pub typename: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastBroadcast {
    pub id: Option<String>,
    pub title: Option<String>,
    #[serde(rename = "__typename")]
    pub typename: String,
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
