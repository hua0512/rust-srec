#![expect(
    dead_code,
    reason = "API response models include fields not consumed by the extractor"
)]

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DouyuRoomInfoResponse {
    pub error: u64,
    pub data: DouyuRoomInfoData,
}

#[derive(Debug, Deserialize)]
pub struct DouyuRoomInfoData {
    pub room_id: String,
    pub room_thumb: String,
    // pub cate_id: u64,
    pub cate_name: String,
    pub room_name: String,
    pub room_status: String,
    pub start_time: String,
    pub owner_name: String,
    pub avatar: String,
    // pub online: u64,
}

/// Response from the betard API (www.douyu.com/betard/{rid})
/// This API provides more detailed room information including VIP status
#[derive(Debug, Deserialize)]
pub struct DouyuBetardResponse {
    pub room: DouyuBetardRoom,
}

/// Avatar URLs in different sizes from betard API
#[derive(Debug, Deserialize, Default)]
pub struct DouyuAvatar {
    #[serde(default)]
    pub big: String,
    #[serde(default)]
    pub middle: String,
    #[serde(default)]
    pub small: String,
}

impl DouyuAvatar {
    /// Returns the best available avatar URL (prefers big, then middle, then small)
    pub fn get_best(&self) -> Option<String> {
        if !self.big.is_empty() {
            Some(self.big.clone())
        } else if !self.middle.is_empty() {
            Some(self.middle.clone())
        } else if !self.small.is_empty() {
            Some(self.small.clone())
        } else {
            None
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct DouyuBetardRoom {
    pub room_id: u64,
    #[serde(default, deserialize_with = "deserialize_string_or_any")]
    pub room_name: String,
    #[serde(default, deserialize_with = "deserialize_string_or_any")]
    pub owner_name: String,
    pub show_status: u64,
    #[serde(rename = "videoLoop")]
    pub video_loop: u64,
    #[serde(rename = "isVip")]
    pub is_vip: u64,
    #[serde(default, deserialize_with = "deserialize_string_or_any")]
    pub room_thumb: String,
    #[serde(default)]
    pub avatar: DouyuAvatar,
}

/// Custom deserializer that handles both string and non-string values
/// Returns empty string for non-string values
pub(super) fn deserialize_string_or_any<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Visitor;

    struct StringOrAnyVisitor;

    impl<'de> Visitor<'de> for StringOrAnyVisitor {
        type Value = String;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a string or any value")
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v.to_string())
        }

        fn visit_string<E>(self, v: String) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v)
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(String::new())
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(String::new())
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            // Skip all map entries and return empty string
            while (map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?).is_some() {}
            Ok(String::new())
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            // Skip all sequence entries and return empty string
            while (seq.next_element::<serde::de::IgnoredAny>()?).is_some() {}
            Ok(String::new())
        }

        fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v.to_string())
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v.to_string())
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v.to_string())
        }

        fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v.to_string())
        }
    }

    deserializer.deserialize_any(StringOrAnyVisitor)
}

/// Custom deserializer that handles both boolean and integer (0/1) values
/// Returns false for 0, true for any non-zero integer
pub(super) fn deserialize_bool_or_int<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Visitor;

    struct BoolOrIntVisitor;

    impl<'de> Visitor<'de> for BoolOrIntVisitor {
        type Value = bool;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a boolean or integer (0/1)")
        }

        fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v)
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v != 0)
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v != 0)
        }
    }

    deserializer.deserialize_any(BoolOrIntVisitor)
}

/// Response from the interactive game API (www.douyu.com/api/interactive/web/v2/list)
/// Used to detect if a room is running an interactive game
#[derive(Debug, Deserialize)]
pub struct DouyuInteractiveGameResponse {
    pub error: i32,
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

impl DouyuInteractiveGameResponse {
    /// Returns true if the room has active interactive games
    pub fn has_interactive_game(&self) -> bool {
        match &self.data {
            Some(data) => {
                // If data is an object with content, there's an interactive game
                // Empty object {} or null means no game
                if let Some(obj) = data.as_object() {
                    !obj.is_empty()
                } else if let Some(arr) = data.as_array() {
                    !arr.is_empty()
                } else {
                    false
                }
            }
            None => false,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct DouyuH5PlayResponse {
    pub error: i32,
    pub msg: String,
    #[serde(default, deserialize_with = "deserialize_data_or_empty_string")]
    pub data: Option<DouyuH5PlayData>,
}

/// Custom deserializer that handles the case where `data` is an empty string ""
/// instead of null or a valid object (Douyu API returns "" on error responses)
fn deserialize_data_or_empty_string<'de, D>(
    deserializer: D,
) -> Result<Option<DouyuH5PlayData>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::{self, Visitor};

    struct DataOrEmptyStringVisitor;

    impl<'de> Visitor<'de> for DataOrEmptyStringVisitor {
        type Value = Option<DouyuH5PlayData>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("DouyuH5PlayData object, null, or empty string")
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            if v.is_empty() {
                Ok(None)
            } else {
                Err(de::Error::custom(format!(
                    "expected empty string or object for data, got non-empty string: {}",
                    v
                )))
            }
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }

        fn visit_map<A>(self, map: A) -> Result<Self::Value, A::Error>
        where
            A: de::MapAccess<'de>,
        {
            // Delegate to the normal DouyuH5PlayData deserialization
            DouyuH5PlayData::deserialize(de::value::MapAccessDeserializer::new(map)).map(Some)
        }
    }

    deserializer.deserialize_any(DataOrEmptyStringVisitor)
}

/// Tolerant deserializer for optional string URL fields such as `player_1`,
/// which Douyu may omit, set to `null`, or set to `false`.
pub(super) fn deserialize_optional_string<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|v| v.as_str().map(str::to_owned)))
}

#[derive(Debug, Deserialize)]
pub struct DouyuH5PlayData {
    pub room_id: u64,
    pub rtmp_cdn: String,
    pub rtmp_url: String,
    pub rtmp_live: String,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub player_1: Option<String>,
    #[serde(rename = "cdnsWithName")]
    pub cdns: Vec<CdnsWithName>,
    pub multirates: Vec<Multirates>,
    /// The rate served, which may be lower than the one requested.
    #[serde(default)]
    pub rate: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_bool_or_int")]
    pub is_mixed: bool,
    #[serde(default, deserialize_with = "deserialize_string_or_any")]
    pub mixed_url: String,
    #[serde(default, deserialize_with = "deserialize_string_or_any")]
    pub mixed_live: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct CdnsWithName {
    pub name: String,
    pub cdn: String,
    #[serde(rename = "isH265")]
    pub is_h265: bool,
    pub re_weight: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct Multirates {
    pub name: String,
    pub rate: u64,
    #[serde(rename = "highBit")]
    pub high_bit: u64,
    pub bit: u64,
    #[serde(rename = "diamondFan")]
    pub diamond_fan: u64,
}

/// Response from the mobile API (m.douyu.com/api/room/ratestream)
/// Mobile tokens have looser validation and are useful for CDN switching
#[derive(Debug, Deserialize)]
pub struct DouyuMobilePlayResponse {
    pub code: i32,
    #[serde(default)]
    pub msg: String,
    #[serde(default)]
    pub data: Option<DouyuMobilePlayData>,
}

#[derive(Debug, Deserialize)]
pub struct DouyuMobilePlayData {
    /// The stream URL with query parameters
    pub url: String,
    #[serde(default)]
    pub rate: u64,
}

/// Parsed stream information from a Douyu stream URL
#[derive(Debug, Clone)]
pub struct ParsedStreamInfo {
    /// The Tencent app name (e.g., "dyliveflv1", "dyliveflv3")
    pub tx_app_name: String,
    /// The stream ID (room ID with suffix)
    pub stream_id: String,
    /// Query parameters from the URL
    pub query_params: std::collections::HashMap<String, String>,
    /// The original host
    pub host: String,
}

/// CDN origin types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdnOrigin {
    /// Douyu self-built CDN
    Douyu,
    /// Tencent Cloud CDN
    Tencent,
    /// Huawei Cloud CDN
    Huawei,
    /// Unknown origin
    Unknown,
}

impl CdnOrigin {
    pub fn from_str(s: &str) -> Self {
        match s {
            "dy" => CdnOrigin::Douyu,
            "tct" => CdnOrigin::Tencent,
            "hw" => CdnOrigin::Huawei,
            _ => CdnOrigin::Unknown,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            CdnOrigin::Douyu => "dy",
            CdnOrigin::Tencent => "tct",
            CdnOrigin::Huawei => "hw",
            CdnOrigin::Unknown => "unknown",
        }
    }
}

// ==================== Fallback Authentication ====================

/// Response from the encryption key API (www.douyu.com/wgapi/livenc/liveweb/websec/getEncryption)
/// Used for JS-free fallback authentication
#[derive(Debug, Clone, Deserialize)]
pub struct DouyuEncryptionResponse {
    pub error: i32,
    #[serde(default)]
    pub msg: String,
    #[serde(default)]
    pub data: Option<DouyuEncryptionData>,
}

/// Encryption data containing the key material for signing
#[derive(Debug, Clone, Deserialize)]
pub struct DouyuEncryptionData {
    /// Random string used in signing
    pub rand_str: String,
    /// Number of MD5 iterations
    pub enc_time: u32,
    /// Server-provided expiration timestamp (unix seconds). Some responses include this.
    #[serde(default)]
    pub expire_at: u64,
    /// Encryption key
    pub key: String,
    /// Whether this is a special key (affects salt generation)
    #[serde(deserialize_with = "deserialize_bool_or_int")]
    pub is_special: bool,
    /// Additional encrypted data to include in requests
    pub enc_data: String,
    /// CPP data (contains additional info)
    #[serde(default)]
    pub cpp: Option<serde_json::Value>,
}

fn unix_secs_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn clamped_clock_offset(server_time: u64, local_time: u64) -> i64 {
    (i128::from(server_time) - i128::from(local_time))
        .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

/// Cached encryption key with expiration and server clock offset.
#[derive(Debug, Clone)]
pub struct CachedEncryptionKey {
    pub data: DouyuEncryptionData,
    /// Local unix timestamp (seconds) after which this key should be refreshed.
    pub expire_at: u64,
    pub user_agent: String,
    /// Estimated `server_time - local_time` offset (seconds) from HTTP `Date` headers.
    pub clock_offset_secs: i64,
}

impl CachedEncryptionKey {
    /// Creates a new cached key with custom TTL (seconds).
    pub fn new_with_ttl(data: DouyuEncryptionData, user_agent: String, ttl_secs: u64) -> Self {
        let expire_at = unix_secs_now().saturating_add(ttl_secs);

        Self {
            data,
            expire_at,
            user_agent,
            clock_offset_secs: 0,
        }
    }

    /// Creates a new cached key using local system time as the clock reference.
    pub fn new(data: DouyuEncryptionData, user_agent: String) -> Self {
        Self::new_with_server_time(data, user_agent, None)
    }

    /// Creates a new cached key calibrated against an optional HTTP `Date` server timestamp.
    pub fn new_with_server_time(
        data: DouyuEncryptionData,
        user_agent: String,
        server_time: Option<u64>,
    ) -> Self {
        Self::new_with_server_time_at(data, user_agent, server_time, unix_secs_now())
    }

    pub(crate) fn new_with_server_time_at(
        data: DouyuEncryptionData,
        user_agent: String,
        server_time: Option<u64>,
        local_now: u64,
    ) -> Self {
        let (reference_now, clock_offset_secs) = match server_time {
            Some(server_now) => (server_now, clamped_clock_offset(server_now, local_now)),
            None => (local_now, 0),
        };

        // Server `expire_at` is in Douyu's clock domain; compute TTL against the
        // server timestamp so skewed host clocks do not distort cache lifetime.
        let ttl = if data.expire_at > reference_now {
            data.expire_at - reference_now
        } else {
            86400
        };

        Self {
            data,
            expire_at: local_now.saturating_add(ttl),
            user_agent,
            clock_offset_secs,
        }
    }

    /// Estimates the current Douyu server unix timestamp (seconds) using the cached clock offset.
    pub fn server_timestamp(&self) -> u64 {
        unix_secs_now().saturating_add_signed(self.clock_offset_secs)
    }

    /// Updates the cached clock offset from a fresh HTTP `Date` server timestamp.
    pub fn update_clock_offset(&mut self, server_time: u64) {
        self.update_clock_offset_at(server_time, unix_secs_now());
    }

    pub(crate) fn update_clock_offset_at(&mut self, server_time: u64, local_now: u64) {
        self.clock_offset_secs = clamped_clock_offset(server_time, local_now);
        if self.data.expire_at > server_time {
            self.expire_at = local_now.saturating_add(self.data.expire_at - server_time);
        }
    }

    /// Checks if the key is still valid.
    pub fn is_valid(&self) -> bool {
        unix_secs_now() < self.expire_at
    }
}

/// Result of fallback signing operation
#[derive(Debug, Clone)]
pub struct FallbackSignResult {
    /// The authentication signature
    pub auth: String,
    /// Timestamp used in signing
    pub ts: u64,
    /// Encrypted data to include in request
    pub enc_data: String,
}
