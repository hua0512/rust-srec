#![expect(
    dead_code,
    reason = "API response models include fields and variant payloads not consumed by the extractor"
)]

use rustc_hash::FxHashMap;
use serde::Deserialize;
use serde::de::Deserializer;
use std::borrow::Cow;

#[derive(Deserialize, Debug)]

pub(crate) struct DouyinAppResponse<'a> {
    #[serde(borrow)]
    pub data: DouyinAppResponseData<'a>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct DouyinAppResponseData<'a> {
    #[serde(rename = "status_code")]
    pub code: Option<i32>,
    #[serde(borrow)]
    pub prompts: Option<Cow<'a, str>>,
    #[serde(borrow)]
    pub message: Option<Cow<'a, str>>,
    #[serde(borrow)]
    pub room: Option<DouyinPcData<'a>>,
    #[serde(borrow)]
    pub user: Option<DouyinUserInfo<'a>>,
    #[serde(borrow)]
    pub enter_room_id: Option<&'a str>,
}

#[derive(Deserialize, Debug)]

pub(crate) struct DouyinPcResponse<'a> {
    pub status_code: Option<i64>,
    #[serde(borrow)]
    pub data: DouyinPcResponseData<'a>,
}

impl DouyinPcResponse<'_> {
    /// Whether the platform reported success. Error replies carry a non-zero code.
    pub fn is_success(&self) -> bool {
        self.status_code.is_none_or(|code| code == 0)
    }
}

#[derive(Deserialize, Debug)]
pub(crate) struct DouyinPcData<'a> {
    #[serde(borrow)]
    pub id_str: &'a str,
    pub status: i32,
    pub finish_time: Option<i64>,
    pub last_ping_time: Option<i64>,
    pub finish_reason: Option<i64>,
    /// Marks a room that serves a replay instead of a live broadcast. Only the reflow
    /// API reports it; the web enter API omits it.
    pub is_replay: Option<bool>,
    pub title: String,
    #[serde(borrow)]
    pub cover: Option<DouyinCover<'a>>,
    #[serde(borrow)]
    pub owner: Option<DouyinRoomOwner<'a>>,
    #[serde(borrow)]
    pub stream_url: Option<DouyinStreamUrl<'a>>,
    /// Scene type information, contains is_union_live_room flag
    pub scene_type_info: Option<SceneTypeInfo>,
    /// Toolbar data, contains entrance list with interactive game info
    #[serde(borrow)]
    pub toolbar_data: Option<ToolbarData<'a>>,
}

impl DouyinPcData<'_> {
    /// Whether the room records that its broadcast has ended, regardless of `status`.
    ///
    /// While a room is live, the mobile reflow API fills `finish_time` with the anchor's
    /// latest heartbeat, so it equals `last_ping_time` and is never zero. A non-zero
    /// `finish_time` therefore only means the broadcast ended when it is later than the
    /// last heartbeat (ended rooms reset `last_ping_time` to zero) or when no heartbeat
    /// is reported at all. Ended rooms also carry a non-zero `finish_reason`.
    pub fn has_ended(&self) -> bool {
        if self.finish_reason.is_some_and(|reason| reason != 0) {
            return true;
        }
        self.finish_time.is_some_and(|finish| {
            finish > 0 && self.last_ping_time.is_none_or(|ping| finish > ping)
        })
    }

    /// Detects if this is an interactive game stream (互动玩法).
    ///
    /// Interactive game streams are identified by:
    /// 1. `scene_type_info.is_union_live_room` = false
    /// 2. `toolbar_data.entrance_list` contains an entry with text "互动玩法"
    pub fn is_interactive_game_stream(&self) -> bool {
        let is_not_union_room = self
            .scene_type_info
            .as_ref()
            .map(|scene| !scene.is_union_live_room)
            .unwrap_or(false);

        if !is_not_union_room {
            return false;
        }

        // Check if toolbar has "互动玩法" entry
        self.toolbar_data
            .as_ref()
            .map(|toolbar| {
                toolbar
                    .entrance_list
                    .iter()
                    .any(|entry| entry.text == "互动玩法")
            })
            .unwrap_or(false)
    }
}

/// Scene type information for the live room
#[derive(Deserialize, Debug)]
pub(crate) struct SceneTypeInfo {
    /// Whether this is a union live room (true for normal streams, false for interactive games)
    #[serde(default)]
    pub is_union_live_room: bool,
}

/// Toolbar data containing entrance list
#[derive(Deserialize, Debug)]
pub(crate) struct ToolbarData<'a> {
    #[serde(borrow, default)]
    pub entrance_list: Vec<ToolbarEntrance<'a>>,
}

/// Individual toolbar entrance item
#[derive(Deserialize, Debug)]
pub(crate) struct ToolbarEntrance<'a> {
    #[serde(borrow, default)]
    pub text: &'a str,
}

const ENTER_MODE_APP_ONLY: i32 = 1;
const WEB_ROOM_STATUS_APP_ONLY: i32 = 1;
const WEB_ROOM_STATUS_OFFLINE: i32 = 2;

#[derive(Deserialize, Debug)]
pub(crate) struct DouyinPcResponseData<'a> {
    #[serde(borrow)]
    pub prompts: Option<&'a str>,
    #[serde(borrow)]
    pub data: Option<Vec<DouyinPcData<'a>>>,
    #[serde(borrow)]
    pub user: Option<DouyinUserInfo<'a>>,
    #[serde(borrow)]
    pub enter_room_id: Option<&'a str>,
    /// `0` = web playback, `1` = app-only playback (e.g. radio/audio rooms).
    pub enter_mode: Option<i32>,
    /// Outer web status: `0` = web-playable live, `1` = app-only live, `2` = offline.
    pub room_status: Option<i32>,

    #[serde(borrow)]
    pub message: Option<&'a str>,
}

impl DouyinPcResponseData<'_> {
    /// Whether the web enter API omitted room playback data because the room is app-only.
    pub fn is_app_only(&self) -> bool {
        self.enter_mode == Some(ENTER_MODE_APP_ONLY)
            || self.room_status == Some(WEB_ROOM_STATUS_APP_ONLY)
    }

    /// Whether the web enter API explicitly reported the streamer as offline.
    pub fn is_web_offline(&self) -> bool {
        self.room_status == Some(WEB_ROOM_STATUS_OFFLINE)
    }
}

/// First-pass envelope for `/webcast/room/info_by_user/`.
///
/// Offline users receive `{"status_code": 0, "data": {}}`, while errors return a
/// non-zero `status_code` and/or `prompts`/`message` inside `data`. Probing the
/// object before full deserialization separates genuinely empty `{}` payloads from
/// populated room objects that fail schema decoding.
#[derive(Deserialize, Debug)]
pub(crate) struct DouyinUserRoomEnvelope {
    pub status_code: Option<i64>,
    pub data: Option<DouyinUserRoomProbe>,
}

impl DouyinUserRoomEnvelope {
    /// Whether the platform explicitly reported success (`status_code == 0`).
    /// Requiring an explicit zero code prevents unrecognized JSON objects from
    /// being misclassified as offline.
    pub fn is_success(&self) -> bool {
        self.status_code == Some(0)
    }
}

/// Lightweight metadata probed from `info_by_user`'s `data` object without
/// allocating a `serde_json::Value` tree.
#[derive(Debug, Default)]
pub(crate) struct DouyinUserRoomProbe {
    pub is_empty: bool,
    pub prompts: Option<String>,
    pub message: Option<String>,
}

impl<'de> Deserialize<'de> for DouyinUserRoomProbe {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ProbeVisitor;

        impl<'de> serde::de::Visitor<'de> for ProbeVisitor {
            type Value = DouyinUserRoomProbe;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut probe = DouyinUserRoomProbe {
                    is_empty: true,
                    prompts: None,
                    message: None,
                };
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    probe.is_empty = false;
                    match key.as_ref() {
                        "prompts" => {
                            probe.prompts = map
                                .next_value::<Option<String>>()?
                                .filter(|value| !value.is_empty());
                        }
                        "message" => {
                            probe.message = map
                                .next_value::<Option<String>>()?
                                .filter(|value| !value.is_empty());
                        }
                        _ => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(probe)
            }
        }

        deserializer.deserialize_map(ProbeVisitor)
    }
}

/// Full populated response for `/webcast/room/info_by_user/`.
#[derive(Deserialize, Debug)]
pub(crate) struct DouyinUserRoomResponse<'a> {
    #[serde(borrow)]
    pub data: DouyinPcData<'a>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct DouyinUserInfo<'a> {
    #[serde(borrow)]
    pub id_str: &'a str,
    #[serde(borrow)]
    pub sec_uid: &'a str,
    pub nickname: String,
    #[serde(borrow)]
    pub avatar_thumb: Option<DouyinAvatarThumb<'a>>,
}

impl DouyinUserInfo<'_> {
    /// Checks if this account has been cancelled/deactivated.
    ///
    /// Cancelled accounts are identified by:
    /// 1. Nickname being "账号已注销" (Account Cancelled)
    /// 2. Avatar containing the default avatar image
    pub fn is_cancelled(&self) -> bool {
        self.nickname == "账号已注销"
            && self
                .avatar_thumb
                .as_ref()
                .and_then(|avatar| avatar.url_list.first())
                .map(|url| url.contains("aweme_default_avatar.png"))
                .unwrap_or(false)
    }
}

/// The streamer who owns a room.
#[derive(Deserialize, Debug)]
pub(crate) struct DouyinRoomOwner<'a> {
    pub nickname: Option<String>,
    #[serde(borrow)]
    pub avatar_thumb: Option<DouyinAvatarThumb<'a>>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct DouyinAvatarThumb<'a> {
    #[serde(borrow)]
    pub url_list: Vec<Cow<'a, str>>,
}

#[derive(Deserialize, Debug)]
pub(crate) struct DouyinCover<'a> {
    #[serde(borrow)]
    pub url_list: Vec<Cow<'a, str>>,
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_cow_or_default<'de: 'a, 'a, D>(deserializer: D) -> Result<Cow<'a, str>, D::Error>
where
    D: Deserializer<'de>,
{
    struct CowVisitor;

    impl<'de> serde::de::Visitor<'de> for CowVisitor {
        type Value = Cow<'de, str>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a string or null")
        }

        fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
            Ok(Cow::Borrowed(v))
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(Cow::Owned(v.to_owned()))
        }

        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            Ok(Cow::Owned(v))
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(Cow::Borrowed(""))
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(Cow::Borrowed(""))
        }
    }

    deserializer.deserialize_any(CowVisitor)
}

fn deserialize_non_negative_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    struct NonNegativeU64Visitor;

    impl serde::de::Visitor<'_> for NonNegativeU64Visitor {
        type Value = u64;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a number, numeric string, or null")
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
            Ok(v)
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
            Ok(u64::try_from(v).unwrap_or(0))
        }

        fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
            Ok(if v.is_finite() && v > 0.0 {
                v as u64
            } else {
                0
            })
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            let trimmed = v.trim();
            Ok(trimmed
                .parse::<u64>()
                .or_else(|_| {
                    trimmed
                        .parse::<i64>()
                        .map(|n| u64::try_from(n).unwrap_or(0))
                })
                .unwrap_or(0))
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(0)
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(0)
        }
    }

    deserializer.deserialize_any(NonNegativeU64Visitor)
}

fn deserialize_non_negative_f64<'de, D>(deserializer: D) -> Result<f64, D::Error>
where
    D: Deserializer<'de>,
{
    struct NonNegativeF64Visitor;

    impl serde::de::Visitor<'_> for NonNegativeF64Visitor {
        type Value = f64;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a number, numeric string, or null")
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
            Ok(v as f64)
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
            Ok(if v > 0 { v as f64 } else { 0.0 })
        }

        fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
            Ok(if v.is_finite() && v > 0.0 { v } else { 0.0 })
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(v.trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n > 0.0)
                .unwrap_or(0.0))
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(0.0)
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(0.0)
        }
    }

    deserializer.deserialize_any(NonNegativeF64Visitor)
}

#[derive(Deserialize, Debug)]
pub struct DouyinStreamUrl<'a> {
    #[serde(borrow, default, deserialize_with = "deserialize_null_default")]
    pub flv_pull_url: FxHashMap<Cow<'a, str>, Cow<'a, str>>,
    #[serde(borrow, default, deserialize_with = "deserialize_cow_or_default")]
    pub default_resolution: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "deserialize_null_default")]
    pub hls_pull_url_map: FxHashMap<Cow<'a, str>, Cow<'a, str>>,
    #[serde(borrow, default, deserialize_with = "deserialize_cow_or_default")]
    pub hls_pull_url: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "deserialize_cow_or_default")]
    pub rtmp_pull_url: Cow<'a, str>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub stream_orientation: i32,
    #[serde(borrow, default)]
    pub live_core_sdk_data: Option<DouyinLiveCoreSdkData<'a>>,
    #[serde(default)]
    pub extra: Option<DouyinStreamExtra>,
    #[serde(default, deserialize_with = "deserialize_pull_datas")]
    pub pull_datas: DouyinPullDatas,
}

#[derive(Debug, Default)]
pub(crate) struct DouyinPullDatas {
    pub data: FxHashMap<String, DouyinSdkPullData<'static>>,
}

fn deserialize_pull_datas<'de, D>(deserializer: D) -> Result<DouyinPullDatas, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(map) = Option::<FxHashMap<String, serde_json::Value>>::deserialize(deserializer)?
    else {
        return Ok(DouyinPullDatas::default());
    };
    let mut data = FxHashMap::with_capacity_and_hasher(map.len(), Default::default());

    // Skip malformed perspective entries rather than failing the whole room payload.
    for (key, value) in map {
        if let Ok(entry) = DouyinSdkPullData::deserialize(value) {
            data.insert(key, entry);
        }
    }

    Ok(DouyinPullDatas { data })
}

#[derive(Deserialize, Debug)]
pub(crate) struct DouyinLiveCoreSdkData<'a> {
    #[serde(borrow, default)]
    pub pull_data: Option<DouyinSdkPullData<'a>>,
}

#[derive(Deserialize, Default, Debug, Clone)]
pub(crate) struct DouyinSdkPullData<'a> {
    #[serde(borrow, default)]
    pub options: DouyinStreamOptions<'a>,
    #[serde(default, deserialize_with = "deserialize_json_string_or_default")]
    pub stream_data: DouyinStreamDataParsed,
}

#[derive(Deserialize, Default, Debug, Clone)]
pub(crate) struct DouyinStreamDataParsed {
    #[serde(default)]
    pub common: Option<DouyinStreamDataCommon>,
    #[serde(default, deserialize_with = "deserialize_quality_map")]
    pub data: FxHashMap<String, DouyinStreamDataQuality>,
}

#[derive(Deserialize, Default, Debug, Clone)]
pub(crate) struct DouyinStreamDataCommon {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub ts: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub session_id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub stream: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub mode: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub stream_name: String,
}

#[derive(Deserialize, Default, Debug, Clone)]
pub(crate) struct DouyinStreamDataQuality {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub main: DouyinStreamDataMain,
    #[serde(default)]
    pub backup: Option<DouyinStreamDataMain>,
}

/// Parsed from a stream line's nested `sdk_params` JSON string.
#[derive(Deserialize, Default, Debug, Clone, PartialEq)]
pub(crate) struct DouyinSdkParams {
    #[serde(
        default,
        rename = "VCodec",
        deserialize_with = "deserialize_null_default"
    )]
    pub v_codec: String,
    /// Video bitrate in bits per second.
    #[serde(
        default,
        rename = "vbitrate",
        deserialize_with = "deserialize_non_negative_u64"
    )]
    pub v_bitrate: u64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub resolution: String,
    #[serde(default, deserialize_with = "deserialize_non_negative_f64")]
    pub fps: f64,
    #[serde(
        default,
        rename = "drType",
        deserialize_with = "deserialize_null_default"
    )]
    pub dr_type: String,
}

#[derive(Deserialize, Default, Debug, Clone)]
pub(crate) struct DouyinStreamDataMain {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub flv: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub hls: String,
    #[serde(default, deserialize_with = "deserialize_json_string_or_default")]
    pub sdk_params: DouyinSdkParams,
    #[serde(
        default,
        rename = "enableEncryption",
        deserialize_with = "deserialize_null_default"
    )]
    pub enable_encryption: bool,
}

fn deserialize_json_string_or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + serde::de::DeserializeOwned,
{
    let Some(raw) = Option::<Cow<'de, str>>::deserialize(deserializer)? else {
        return Ok(T::default());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return Ok(T::default());
    }
    Ok(serde_json::from_str(trimmed).unwrap_or_default())
}

fn deserialize_quality_map<'de, D>(
    deserializer: D,
) -> Result<FxHashMap<String, DouyinStreamDataQuality>, D::Error>
where
    D: Deserializer<'de>,
{
    struct QualityMapVisitor;

    impl<'de> serde::de::Visitor<'de> for QualityMapVisitor {
        type Value = FxHashMap<String, DouyinStreamDataQuality>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a map of quality keys to stream entries, or null")
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            let mut out = FxHashMap::with_capacity_and_hasher(
                map.size_hint().unwrap_or(0),
                Default::default(),
            );
            while let Some((key, value)) =
                map.next_entry::<String, Option<DouyinStreamDataQuality>>()?
            {
                if let Some(quality) = value {
                    out.insert(key, quality);
                }
            }
            Ok(out)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(FxHashMap::default())
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(FxHashMap::default())
        }
    }

    deserializer.deserialize_any(QualityMapVisitor)
}

#[derive(Deserialize, Default, Debug, Clone)]
pub(crate) struct DouyinStreamOptions<'a> {
    #[serde(borrow, default)]
    pub default_quality: DouyinQuality<'a>,
    #[serde(borrow, default, deserialize_with = "deserialize_null_default")]
    pub qualities: Vec<DouyinQuality<'a>>,
}

#[derive(Deserialize, Default, Debug, Clone)]
pub(crate) struct DouyinQuality<'a> {
    #[serde(borrow, default, deserialize_with = "deserialize_cow_or_default")]
    pub name: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "deserialize_cow_or_default")]
    pub sdk_key: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "deserialize_cow_or_default")]
    pub v_codec: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "deserialize_cow_or_default")]
    pub resolution: Cow<'a, str>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub level: i32,
    #[serde(default, deserialize_with = "deserialize_non_negative_u64")]
    pub v_bit_rate: u64,
    #[serde(borrow, default, deserialize_with = "deserialize_cow_or_default")]
    pub additional_content: Cow<'a, str>,
    #[serde(default, deserialize_with = "deserialize_non_negative_f64")]
    pub fps: f64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub disable: i32,
}

#[derive(Deserialize, Debug)]
pub(crate) struct DouyinStreamExtra {
    pub height: i32,
    pub width: i32,
    pub fps: i32,
    pub max_bitrate: i64,
    pub min_bitrate: i64,
    pub default_bitrate: i64,
    pub bitrate_adapt_strategy: i32,
    pub anchor_interact_profile: i32,
    pub audience_interact_profile: i32,
    pub hardware_encode: bool,
    pub video_profile: i32,
    pub h265_enable: bool,
    pub gop_sec: i32,
    pub bframe_enable: bool,
    pub roi: bool,
    pub sw_roi: bool,
    pub bytevc1_enable: bool,
}

/// Normalizes Douyin codec identifiers (case-insensitively) to canonical names:
/// - `"264"` / `"h264"` / `"avc"` / `"avc1"` → `"avc"`
/// - `"265"` / `"h265"` / `"hevc"` / `"hvc1"` / `"bytevc1"` → `"hevc"`
pub(crate) fn normalize_codec(codec: &str) -> Cow<'_, str> {
    let trimmed = codec.trim();
    if trimmed.is_empty() {
        return Cow::Borrowed("");
    }
    if trimmed.eq_ignore_ascii_case("264")
        || trimmed.eq_ignore_ascii_case("h264")
        || trimmed.eq_ignore_ascii_case("avc")
        || trimmed.eq_ignore_ascii_case("avc1")
    {
        return Cow::Borrowed("avc");
    }
    if trimmed.eq_ignore_ascii_case("265")
        || trimmed.eq_ignore_ascii_case("h265")
        || trimmed.eq_ignore_ascii_case("hevc")
        || trimmed.eq_ignore_ascii_case("hvc1")
        || trimmed.eq_ignore_ascii_case("bytevc1")
    {
        return Cow::Borrowed("hevc");
    }
    if trimmed.bytes().all(|b| !b.is_ascii_uppercase()) {
        Cow::Borrowed(trimmed)
    } else {
        Cow::Owned(trimmed.to_ascii_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pull_datas_deserialize_empty() {
        let json_str = r#"{
            "flv_pull_url": {
                "HD1": "http://example.com/hd.flv"
            },
            "default_resolution": "HD1",
            "hls_pull_url_map": {
                "HD1": "http://example.com/hd.m3u8"
            },
            "hls_pull_url": "http://example.com/hd.m3u8",
            "stream_orientation": 1,
            "live_core_sdk_data": {
                "pull_data": {
                    "options": {
                        "default_quality": {
                            "name": "HD",
                            "sdk_key": "hd",
                            "v_codec": "h264",
                            "resolution": "1280x720",
                            "level": 2,
                            "v_bit_rate": 2000000,
                            "additional_content": "",
                            "fps": 30,
                            "disable": 0
                        },
                        "qualities": []
                    },
                    "stream_data": "{}"
                }
            },
            "extra": {
                "height": 720,
                "width": 1280,
                "fps": 30,
                "max_bitrate": 0,
                "min_bitrate": 0,
                "default_bitrate": 0,
                "bitrate_adapt_strategy": 0,
                "anchor_interact_profile": 0,
                "audience_interact_profile": 0,
                "hardware_encode": false,
                "video_profile": 0,
                "h265_enable": false,
                "gop_sec": 2,
                "bframe_enable": false,
                "roi": false,
                "sw_roi": false,
                "bytevc1_enable": false
            },
            "pull_datas": {}
        }"#;

        let result: Result<DouyinStreamUrl, _> = serde_json::from_str(json_str);
        assert!(result.is_ok());
        let stream_url = result.expect("Should deserialize DouyinStreamUrl");
        assert!(stream_url.pull_datas.data.is_empty());
    }

    #[test]
    fn test_pull_datas_deserialize_with_data() {
        let json_str = r#"{
            "flv_pull_url": {
                "HD1": "http://example.com/hd.flv"
            },
            "default_resolution": "HD1",
            "hls_pull_url_map": {
                "HD1": "http://example.com/hd.m3u8"
            },
            "hls_pull_url": "http://example.com/hd.m3u8",
            "stream_orientation": 1,
            "live_core_sdk_data": {
                "pull_data": {
                    "options": {
                        "default_quality": {
                            "name": "HD",
                            "sdk_key": "hd",
                            "v_codec": "h264",
                            "resolution": "1280x720",
                            "level": 2,
                            "v_bit_rate": 2000000,
                            "additional_content": "",
                            "fps": 30,
                            "disable": 0
                        },
                        "qualities": []
                    },
                    "stream_data": "{}"
                }
            },
            "extra": {
                "height": 720,
                "width": 1280,
                "fps": 30,
                "max_bitrate": 0,
                "min_bitrate": 0,
                "default_bitrate": 0,
                "bitrate_adapt_strategy": 0,
                "anchor_interact_profile": 0,
                "audience_interact_profile": 0,
                "hardware_encode": false,
                "video_profile": 0,
                "h265_enable": false,
                "gop_sec": 2,
                "bframe_enable": false,
                "roi": false,
                "sw_roi": false,
                "bytevc1_enable": false
            },
            "pull_datas": {
                "stream1": {
                    "options": {
                        "default_quality": {
                            "name": "HD",
                            "sdk_key": "hd",
                            "v_codec": "h264",
                            "resolution": "1280x720",
                            "level": 2,
                            "v_bit_rate": 2000000,
                            "additional_content": "",
                            "fps": 30,
                            "disable": 0
                        },
                        "qualities": [{
                            "name": "原画",
                            "sdk_key": "origin",
                            "v_codec": "h264",
                            "resolution": "1920x1080",
                            "level": 4,
                            "v_bit_rate": 4000000,
                            "additional_content": "",
                            "fps": 30,
                            "disable": 0
                        }]
                    },
                    "stream_data": "{\"data\":{\"origin\":{\"main\":{\"flv\":\"http://example.com/stream1.flv\",\"hls\":\"http://example.com/stream1.m3u8\",\"cmaf\":\"\",\"dash\":\"\",\"lls\":\"\",\"tsl\":\"\",\"tile\":\"\",\"http_ts\":\"\",\"ll_hls\":\"\",\"sdk_params\":\"\",\"enableEncryption\":false}}}}"
                },
                "stream2": {
                    "options": {
                        "default_quality": {
                            "name": "HD",
                            "sdk_key": "hd",
                            "v_codec": "h264",
                            "resolution": "1280x720",
                            "level": 2,
                            "v_bit_rate": 2000000,
                            "additional_content": "",
                            "fps": 30,
                            "disable": 0
                        },
                        "qualities": []
                    },
                    "stream_data": "{}"
                }
            }
        }"#;

        let result: Result<DouyinStreamUrl, _> = serde_json::from_str(json_str);
        assert!(result.is_ok());
        let stream_url = result.expect("Should deserialize DouyinStreamUrl");
        assert_eq!(stream_url.pull_datas.data.len(), 2);
        assert!(stream_url.pull_datas.data.contains_key("stream1"));
        assert!(stream_url.pull_datas.data.contains_key("stream2"));

        // Verify that stream1 has the expected structure
        let stream1 = &stream_url.pull_datas.data["stream1"];
        assert!(!stream1.stream_data.data.is_empty());
        assert!(stream1.stream_data.data.contains_key("origin"));
        assert_eq!(stream1.options.qualities.len(), 1);
        assert_eq!(stream1.options.qualities[0].sdk_key, "origin");
    }

    #[test]
    fn test_stream_data_deserialize_empty() {
        let empty_data = r#"{
            "options": {
                "default_quality": {
                    "name": "HD",
                    "sdk_key": "hd",
                    "v_codec": "h264",
                    "resolution": "1280x720",
                    "level": 2,
                    "v_bit_rate": 2000000,
                    "additional_content": "",
                    "fps": 30,
                    "disable": 0
                },
                "qualities": []
            },
            "stream_data": "{}"
        }"#;

        let result: Result<DouyinSdkPullData, _> = serde_json::from_str(empty_data);
        assert!(result.is_ok(), "Should deserialize empty stream_data");

        let pull_data = result.expect("Should deserialize DouyinSdkPullData");
        assert!(pull_data.stream_data.common.is_none());
        assert!(pull_data.stream_data.data.is_empty());
    }

    #[test]
    fn test_stream_data_deserialize_with_data() {
        let data_with_content = r#"{
            "options": {
                "default_quality": {
                    "name": "HD",
                    "sdk_key": "hd", 
                    "v_codec": "h264",
                    "resolution": "1280x720",
                    "level": 2,
                    "v_bit_rate": 2000000,
                    "additional_content": "",
                    "fps": 30,
                    "disable": 0
                },
                "qualities": []
            },
            "stream_data": "{\"common\":{\"ts\":\"1751545222\",\"session_id\":\"test-session\",\"stream\":\"405774431831196265\",\"version\":0,\"rule_ids\":\"{}\",\"common_trace\":\"{}\",\"app_id\":\"100100\",\"major_anchor_level\":\"common\",\"mode\":\"Normal\",\"lines\":{},\"p2p_params\":{},\"stream_data_content_encoding\":\"default\",\"common_sdk_params\":{},\"stream_name\":\"stream-405774431831196265\",\"main_push_id\":617,\"backup_push_id\":0},\"data\":{\"hd\":{\"main\":{\"flv\":\"http://example.com/hd.flv\",\"hls\":\"http://example.com/hd.m3u8\",\"cmaf\":\"\",\"dash\":\"\",\"lls\":\"\",\"tsl\":\"\",\"tile\":\"\",\"http_ts\":\"\",\"ll_hls\":\"\",\"sdk_params\":\"{}\",\"enableEncryption\":false}}}}"
        }"#;

        let result: Result<DouyinSdkPullData, _> = serde_json::from_str(data_with_content);
        assert!(
            result.is_ok(),
            "Should deserialize stream_data with content"
        );

        let pull_data = result.expect("Should deserialize DouyinSdkPullData");
        assert!(pull_data.stream_data.common.is_some());
        assert!(!pull_data.stream_data.data.is_empty());

        let common = pull_data
            .stream_data
            .common
            .as_ref()
            .expect("Expected common stream data");
        assert_eq!(common.ts, "1751545222");
        assert_eq!(common.session_id, "test-session");

        assert!(pull_data.stream_data.data.contains_key("hd"));
        let hd_quality = &pull_data.stream_data.data["hd"];
        assert_eq!(hd_quality.main.flv, "http://example.com/hd.flv");
        assert_eq!(hd_quality.main.hls, "http://example.com/hd.m3u8");
        assert!(!hd_quality.main.enable_encryption);
    }
}
