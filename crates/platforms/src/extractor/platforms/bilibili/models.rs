use serde::Deserialize;

use crate::extractor::utils::lenient;

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_bool_or_int<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum BoolOrInt {
        Bool(bool),
        Int(i64),
    }

    Ok(match Option::<BoolOrInt>::deserialize(deserializer)? {
        Some(BoolOrInt::Bool(value)) => value,
        Some(BoolOrInt::Int(value)) => value != 0,
        None => false,
    })
}

#[derive(Debug, Deserialize)]
pub struct RoomInfo {
    pub code: i32,
    pub message: String,
    pub data: Option<RoomInfoData>,
}

#[derive(Debug, Deserialize)]
pub struct RoomInfoData {
    pub room_info: Option<RoomInfoDetails>,
    pub anchor_info: Option<RoomInfoAnchorInfo>,
}

#[derive(Debug, Deserialize)]
pub struct RoomInfoDetails {
    pub room_id: u64,
    pub title: String,
    pub cover: String,
    pub tags: String,
    #[serde(default)]
    pub area_name: String,
    #[serde(default)]
    pub parent_area_name: String,
    pub live_status: u8,
    pub live_start_time: i64,
    #[serde(default)]
    pub lock_status: u8,
    #[serde(default)]
    pub lock_time: i64,
    #[serde(default)]
    pub hidden_status: u8,
    #[serde(default)]
    pub hidden_time: i64,
}

#[derive(Debug, Deserialize)]
pub struct RoomInfoAnchorInfo {
    pub base_info: RoomInfoAnchorInfoBaseInfo,
}

#[derive(Debug, Deserialize)]
pub struct RoomInfoAnchorInfoBaseInfo {
    pub uname: String,
    pub face: String,
}

#[derive(Debug, Deserialize)]
pub struct RoomPlayInfo {
    pub code: i32,
    pub message: String,
    // Absent when `code != 0`; callers must check `code` before unwrapping `data`.
    pub data: Option<RoomPlayInfoData>,
}

#[derive(Debug, Deserialize)]
pub struct RoomPlayInfoData {
    #[serde(default)]
    pub is_hidden: bool,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub live_status: u8,
    #[serde(default)]
    pub hidden_till: i64,
    #[serde(default)]
    pub lock_till: i64,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub pwd_verified: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub all_special_types: Vec<i32>,
    // Null while the room is offline (`live_status == 0`) or restricted even though `code == 0`.
    pub playurl_info: Option<PlayUrlInfo>,
}

#[derive(Debug, Deserialize)]
pub struct PlayUrlInfo {
    pub playurl: PlayUrl,
}

#[derive(Debug, Deserialize)]
pub struct PlayUrl {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub g_qn_desc: Vec<GqnDesc>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub stream: Vec<Stream>,
}

#[derive(Debug, Deserialize)]
pub struct GqnDesc {
    pub qn: i32,
    pub desc: String,
    #[expect(dead_code, reason = "names the HDR variant of a quality")]
    #[serde(default, deserialize_with = "lenient")]
    pub hdr_desc: Option<String>,
    #[expect(dead_code, reason = "names the variant of a quality")]
    #[serde(default, deserialize_with = "lenient")]
    pub attr_desc: Option<String>,
    #[expect(dead_code, reason = "marks the HDR variant of a quality")]
    #[serde(default, deserialize_with = "lenient")]
    pub hdr_type: Option<i32>,
    #[expect(dead_code, reason = "the resolution that `desc` leaves out")]
    #[serde(default, deserialize_with = "lenient")]
    pub media_base_desc: Option<MediaBaseDesc>,
}

#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "the resolution that `GqnDesc::desc` leaves out")]
pub struct MediaBaseDesc {
    pub detail_desc: Option<DetailDesc>,
}

#[derive(Debug, Deserialize)]
#[expect(dead_code, reason = "the resolution that `GqnDesc::desc` leaves out")]
pub struct DetailDesc {
    /// Such as `1080P 原画`.
    pub desc: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Stream {
    pub protocol_name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub format: Vec<Format>,
}

#[derive(Debug, Deserialize)]
pub struct Format {
    pub format_name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub codec: Vec<Codec>,
}

#[derive(Debug, Deserialize)]
pub struct Codec {
    pub codec_name: String,
    pub current_qn: i32,
    pub accept_qn: Vec<i32>,
    pub base_url: String,
    pub url_info: Vec<UrlInfo>,
    #[expect(dead_code, reason = "marks an HDR stream")]
    #[serde(default, deserialize_with = "lenient")]
    pub hdr_qn: Option<i32>,
    #[expect(dead_code, reason = "marks a Dolby stream")]
    #[serde(default, deserialize_with = "lenient")]
    pub dolby_type: Option<i32>,
    #[expect(dead_code, reason = "names the variant of a stream")]
    #[serde(default, deserialize_with = "lenient")]
    pub attr_name: Option<String>,
    #[expect(dead_code, reason = "marks an HDR stream")]
    #[serde(default, deserialize_with = "lenient")]
    pub hdr_type: Option<i32>,
    #[serde(default)]
    pub drm: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub drm_key_systems: Vec<DrmKeySystem>,
}

#[derive(Debug, Deserialize)]
pub struct DrmKeySystem {
    #[expect(dead_code, reason = "tells which DRM system the entry is for")]
    #[serde(default, deserialize_with = "lenient")]
    pub name: Option<i32>,
    #[serde(default)]
    pub license_url: Option<String>,
    #[serde(default)]
    pub certificate_url: Option<String>,
    #[expect(dead_code, reason = "the DRM security level the stream asks for")]
    #[serde(default, deserialize_with = "lenient")]
    pub security: Option<String>,
    #[serde(default)]
    pub drm_uri: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UrlInfo {
    pub host: String,
    pub extra: String,
}

#[derive(Debug, Deserialize)]
pub struct InfoByUser {
    pub code: i32,
    #[serde(default)]
    pub message: String,
    pub data: Option<InfoByUserData>,
}

#[derive(Debug, Deserialize)]
pub struct InfoByUserData {
    #[serde(default)]
    pub forbid_live: Option<ForbidLive>,
}

#[derive(Debug, Deserialize)]
pub struct ForbidLive {
    #[serde(default, deserialize_with = "deserialize_bool_or_int")]
    pub is_forbid: bool,
}
