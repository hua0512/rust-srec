use serde::{Deserialize, Deserializer};

#[derive(Debug, Deserialize)]
pub struct CurrentRoomResponse {
    #[serde(default)]
    pub success: bool,
    pub code: Option<i64>,
    pub data: Option<RoomData>,
}

#[derive(Debug, Deserialize)]
pub struct RoomData {
    pub room_info: Option<RoomInfo>,
    pub host_info: Option<HostInfo>,
}

#[derive(Debug, Default, Deserialize)]
pub struct HostInfo {
    #[serde(default, deserialize_with = "deserialize_opt_string_or_u64")]
    pub user_id: Option<String>,
    pub nick_name: Option<String>,
    pub avatar: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RoomInfo {
    #[serde(default, deserialize_with = "deserialize_opt_string_or_u64")]
    pub room_id: Option<String>,
    pub room_title: Option<String>,
    pub room_cover: Option<String>,
    pub status: Option<i64>,
    pub deeplink: Option<String>,
    pub monetize_type: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub join_limit_types: Vec<i64>,
    #[serde(default, deserialize_with = "deserialize_pull_config")]
    pub pull_config: Option<PullConfig>,
}

#[derive(Debug, Deserialize)]
pub struct PullConfig {
    pub h265: Option<Vec<serde_json::Value>>,
    pub h264: Option<Vec<serde_json::Value>>,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    pub media: Option<PullMediaInfo>,
    pub streams: Option<Vec<serde_json::Value>>,
    #[serde(rename = "EF4_streams")]
    pub ef4_streams: Option<Vec<serde_json::Value>>,
}

#[derive(Debug, Default, Deserialize)]
pub struct PullMediaInfo {
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    pub custom_info: Option<PullCustomInfo>,
}

#[derive(Debug, Default, Deserialize)]
pub struct PullCustomInfo {
    pub paid: Option<bool>,
}

fn deserialize_pull_config<'de, D>(deserializer: D) -> Result<Option<PullConfig>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) if s.trim().is_empty() => Ok(None),
        serde_json::Value::String(s) => serde_json::from_str(&s).map_err(serde::de::Error::custom),
        value => serde_json::from_value(value).map_err(serde::de::Error::custom),
    }
}

fn deserialize_opt_string_or_u64<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => Ok(Some(s)),
        Some(serde_json::Value::Number(n)) => Ok(Some(n.to_string())),
        Some(other) => Err(serde::de::Error::custom(format!(
            "expected string or number, got {other}"
        ))),
    }
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}
