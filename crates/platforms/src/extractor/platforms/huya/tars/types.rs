//! Basic TARS request types for Huya API

use bytes::Bytes;
use rustc_hash::FxHashMap;
use tars_codec::{error::TarsError, types::TarsValue};

#[derive(Debug, PartialEq, Clone, Default)]
pub struct WebSocketCommand {
    cmd_type: i32,
    /// Binary data payload - serialized as TARS SimpleList (bytes), not as List of integers
    data: Bytes,
    request_id: i64,
    trace_id: String,
    encrypt_type: i32,
    time: i64,
    md5: String,
}

impl WebSocketCommand {
    pub fn new(
        cmd_type: i32,
        data: impl Into<Bytes>,
        request_id: i64,
        trace_id: String,
        encrypt_type: i32,
        time: i64,
        md5: String,
    ) -> Self {
        Self {
            cmd_type,
            data: data.into(),
            request_id,
            trace_id,
            encrypt_type,
            time,
            md5,
        }
    }

    /// Returns the command type
    pub fn cmd_type(&self) -> i32 {
        self.cmd_type
    }

    /// Returns a reference to the inner data payload
    pub fn data(&self) -> &Bytes {
        &self.data
    }
}

impl From<WebSocketCommand> for TarsValue {
    fn from(cmd: WebSocketCommand) -> Self {
        let mut map = FxHashMap::default();
        map.insert(0, TarsValue::Int(cmd.cmd_type));
        map.insert(1, TarsValue::SimpleList(cmd.data));
        map.insert(2, TarsValue::Long(cmd.request_id));
        map.insert(3, TarsValue::String(cmd.trace_id));
        map.insert(4, TarsValue::Int(cmd.encrypt_type));
        map.insert(5, TarsValue::Long(cmd.time));
        map.insert(6, TarsValue::String(cmd.md5));
        TarsValue::Struct(map)
    }
}

impl TryFrom<TarsValue> for WebSocketCommand {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(WebSocketCommand {
            cmd_type: take(0)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            data: take(1)
                .and_then(|v| v.try_into_simple_list().ok())
                .unwrap_or_default(),
            request_id: take(2)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            trace_id: take(3)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            encrypt_type: take(4)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            time: take(5)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            md5: take(6)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
        })
    }
}

/// Push message wrapper for Huya WebSocket push notifications (type 7)
/// Based on Huya's x.WSPushMessage definition
#[derive(Debug, PartialEq, Clone, Default)]
pub struct WsPushMessage {
    /// Push type
    pub e_push_type: i32,
    /// URI identifier for the message type
    pub i_uri: i64,
    /// Message payload data (serialized inner struct)
    pub s_msg: Bytes,
    /// Protocol type
    pub i_protocol_type: i32,
    /// Group identifier (e.g., "live:294636272")
    pub s_group_id: String,
    /// Message ID
    pub l_msg_id: i64,
    /// Message tag
    pub i_msg_tag: i32,
}

impl From<WsPushMessage> for TarsValue {
    fn from(msg: WsPushMessage) -> Self {
        let mut map = FxHashMap::default();
        map.insert(0, TarsValue::Int(msg.e_push_type));
        map.insert(1, TarsValue::Long(msg.i_uri));
        map.insert(2, TarsValue::SimpleList(msg.s_msg));
        map.insert(3, TarsValue::Int(msg.i_protocol_type));
        map.insert(4, TarsValue::String(msg.s_group_id));
        map.insert(5, TarsValue::Long(msg.l_msg_id));
        map.insert(6, TarsValue::Int(msg.i_msg_tag));
        TarsValue::Struct(map)
    }
}

impl TryFrom<TarsValue> for WsPushMessage {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(WsPushMessage {
            e_push_type: take(0)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            i_uri: take(1)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            s_msg: take(2)
                .and_then(|v| v.try_into_simple_list().ok())
                .unwrap_or_default(),
            i_protocol_type: take(3)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            s_group_id: take(4)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            l_msg_id: take(5)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            i_msg_tag: take(6)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
        })
    }
}

/// Several push messages in one frame. Based on Huya's `WSPushMessage_V2`.
#[derive(Debug, PartialEq, Clone, Default)]
pub struct WsPushMessageV2 {
    pub v_msg_item: Vec<WsMsgItem>,
}

impl TryFrom<TarsValue> for WsPushMessageV2 {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let items = match map.remove(&1) {
            Some(items) => items.try_into_list()?,
            None => return Ok(Self::default()),
        };
        Ok(Self {
            v_msg_item: items
                .into_iter()
                .map(|item| WsMsgItem::try_from(*item))
                .collect::<Result<_, _>>()?,
        })
    }
}

/// One message of a [`WsPushMessageV2`]. Based on Huya's `WSMsgItem`.
#[derive(Debug, PartialEq, Clone, Default)]
pub struct WsMsgItem {
    /// URI identifier for the message type
    pub i_uri: i64,
    /// Message payload data (serialized inner struct)
    pub s_msg: Bytes,
    /// Message ID
    pub l_msg_id: i64,
}

impl TryFrom<TarsValue> for WsMsgItem {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(WsMsgItem {
            i_uri: take(0)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            s_msg: take(1)
                .and_then(|v| v.try_into_simple_list().ok())
                .unwrap_or_default(),
            l_msg_id: take(2)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
        })
    }
}

/// A gift (URI 6501). The fields the danmu client reads from Huya's
/// `SendItemSubBroadcastPacket`.
#[derive(Debug, PartialEq, Clone, Default)]
pub struct SendItemSubBroadcastPacket {
    /// Gift ID
    pub i_item_type: i32,
    /// Gifts sent by this message, which is one step of a combo
    pub i_item_count: i32,
    pub l_sender_uid: i64,
    pub s_sender_nick: String,
    /// Step of the combo, from 1
    pub i_item_group: i32,
    pub s_props_name: String,
    /// Combo ID, zero for a gift that is not part of a combo
    pub l_combo_seq_id: i64,
    /// Price of the `i_item_count` gifts in hundredths of a 虎牙币, which Huya
    /// sells at 1 yuan. Zero for free ones; 虎粮 can change from free to paid
    /// within a combo.
    ///
    /// A gift drawn from another one, such as a 圣诞荧光棒 from a 圣诞铃铛, comes
    /// as a gift of its own with its list price here. Huya's extension API
    /// reports this field as the amount paid (`totalPay`) for every gift, so
    /// drawn ones are priced too.
    pub l_pay_total: i64,
}

impl TryFrom<TarsValue> for SendItemSubBroadcastPacket {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(SendItemSubBroadcastPacket {
            i_item_type: take(0)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            i_item_count: take(2)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            l_sender_uid: take(4)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            s_sender_nick: take(6)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            i_item_group: take(9)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            s_props_name: take(20)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            l_combo_seq_id: take(39)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            l_pay_total: take(41)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
        })
    }
}

/// Sender info nested inside danmu message (URI 1400)
/// Based on Huya's x.SenderInfo definition
#[derive(Debug, PartialEq, Clone, Default)]
pub struct SenderInfo {
    /// User UID
    pub l_uid: i64,
    /// User IM ID
    pub l_imid: i64,
    /// Nickname
    pub s_nick_name: String,
    /// Gender
    pub i_gender: i32,
    /// Avatar URL
    pub s_avatar_url: String,
    /// Noble level
    pub i_noble_level: i32,
    // Skipping tag 6 (NobleLevelInfo struct) for simplicity
    /// GUID
    pub s_guid: String,
    /// HuYa UA
    pub s_huya_ua: String,
    /// User type
    pub i_user_type: i32,
}

impl From<SenderInfo> for TarsValue {
    fn from(info: SenderInfo) -> Self {
        let mut map = FxHashMap::default();
        map.insert(0, TarsValue::Long(info.l_uid));
        map.insert(1, TarsValue::Long(info.l_imid));
        map.insert(2, TarsValue::String(info.s_nick_name));
        map.insert(3, TarsValue::Int(info.i_gender));
        map.insert(4, TarsValue::String(info.s_avatar_url));
        map.insert(5, TarsValue::Int(info.i_noble_level));
        map.insert(7, TarsValue::String(info.s_guid));
        map.insert(8, TarsValue::String(info.s_huya_ua));
        map.insert(9, TarsValue::Int(info.i_user_type));
        TarsValue::Struct(map)
    }
}

impl TryFrom<TarsValue> for SenderInfo {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(SenderInfo {
            l_uid: take(0)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            l_imid: take(1)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            s_nick_name: take(2)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            i_gender: take(3)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            s_avatar_url: take(4)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            i_noble_level: take(5)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            s_guid: take(7)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_huya_ua: take(8)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            i_user_type: take(9)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
        })
    }
}

/// Bullet format struct for danmu message
#[derive(Debug, PartialEq, Clone, Default)]
pub struct BulletFormat {
    /// Color value (RGB as i32)
    pub i_color: i32,
    /// Unknown field
    pub i_unknown1: i32,
    /// Unknown field
    pub i_unknown2: i32,
}

impl From<BulletFormat> for TarsValue {
    fn from(f: BulletFormat) -> Self {
        let mut map = FxHashMap::default();
        map.insert(0, TarsValue::Int(f.i_color));
        map.insert(1, TarsValue::Int(f.i_unknown1));
        map.insert(2, TarsValue::Int(f.i_unknown2));
        TarsValue::Struct(map)
    }
}

impl TryFrom<TarsValue> for BulletFormat {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(BulletFormat {
            i_color: take(0)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            i_unknown1: take(1)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            i_unknown2: take(2)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
        })
    }
}

/// Message notice (danmu message) (URI 1400)
/// Based on Huya's x.MessageNotice definition
#[derive(Debug, PartialEq, Clone, Default)]
pub struct MessageNotice {
    /// User info
    pub t_user_info: SenderInfo,
    /// Top SID
    pub l_tid: i64,
    /// Sub SID
    pub l_sid: i64,
    /// Message content
    pub s_content: String,
    /// Show mode
    pub i_show_mode: i32,
    // Tag 5 is ContentFormat
    /// Bullet format
    pub t_bullet_format: BulletFormat,
    /// Terminal type
    pub i_term_type: i32,
}

impl From<MessageNotice> for TarsValue {
    fn from(msg: MessageNotice) -> Self {
        let mut map = FxHashMap::default();
        map.insert(0, msg.t_user_info.into());
        map.insert(1, TarsValue::Long(msg.l_tid));
        map.insert(2, TarsValue::Long(msg.l_sid));
        map.insert(3, TarsValue::String(msg.s_content));
        map.insert(4, TarsValue::Int(msg.i_show_mode));
        map.insert(6, msg.t_bullet_format.into());
        map.insert(7, TarsValue::Int(msg.i_term_type));
        TarsValue::Struct(map)
    }
}

impl TryFrom<TarsValue> for MessageNotice {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(MessageNotice {
            t_user_info: take(0)
                .and_then(|v| SenderInfo::try_from(v).ok())
                .unwrap_or_default(),
            l_tid: take(1)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            l_sid: take(2)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            s_content: take(3)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            i_show_mode: take(4)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            t_bullet_format: take(6)
                .and_then(|v| BulletFormat::try_from(v).ok())
                .unwrap_or_default(),
            i_term_type: take(7)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
        })
    }
}

#[derive(Debug, PartialEq, Clone, Default)]
pub struct LiveLaunchReq {
    id: HuyaUserId,
    live_ub: LiveUserBase,
    support_domain: bool,
}

impl LiveLaunchReq {
    pub fn new(id: HuyaUserId, live_ub: LiveUserBase, support_domain: bool) -> Self {
        Self {
            id,
            live_ub,
            support_domain,
        }
    }
}

impl From<LiveLaunchReq> for TarsValue {
    fn from(req: LiveLaunchReq) -> Self {
        let mut map = FxHashMap::default();
        map.insert(0, req.id.into());
        map.insert(1, req.live_ub.into());
        map.insert(2, TarsValue::Bool(req.support_domain));
        TarsValue::Struct(map)
    }
}

impl TryFrom<TarsValue> for LiveLaunchReq {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(LiveLaunchReq {
            id: take(0)
                .and_then(|v| HuyaUserId::try_from(v).ok())
                .unwrap_or_default(),
            live_ub: take(1)
                .and_then(|v| LiveUserBase::try_from(v).ok())
                .unwrap_or_default(),
            support_domain: take(2)
                .and_then(|v| v.try_into_bool().ok())
                .unwrap_or_default(),
        })
    }
}

#[derive(Debug, Default, PartialEq, Clone)]
pub struct LiveUserBase {
    e_source: i32,
    e_type: i32,
    ua_ex: LiveAppUAEx,
}

impl LiveUserBase {
    pub fn new(e_source: i32, e_type: i32, ua_ex: LiveAppUAEx) -> Self {
        Self {
            e_source,
            e_type,
            ua_ex,
        }
    }
}

impl From<LiveUserBase> for TarsValue {
    fn from(ub: LiveUserBase) -> Self {
        let mut map = FxHashMap::default();
        map.insert(0, TarsValue::Int(ub.e_source));
        map.insert(1, TarsValue::Int(ub.e_type));
        map.insert(2, ub.ua_ex.into());
        TarsValue::Struct(map)
    }
}

impl TryFrom<TarsValue> for LiveUserBase {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(LiveUserBase {
            e_source: take(0)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            e_type: take(1)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            ua_ex: take(2)
                .and_then(|v| LiveAppUAEx::try_from(v).ok())
                .unwrap_or_default(),
        })
    }
}

#[derive(Debug, Default, PartialEq, Clone)]
pub struct LiveAppUAEx {
    s_imei: String,
    s_apn: String,
    s_net_type: String,
    s_device_id: String,
    s_mid: String,
}

impl From<LiveAppUAEx> for TarsValue {
    fn from(ua: LiveAppUAEx) -> Self {
        let mut map = FxHashMap::default();
        map.insert(1, TarsValue::String(ua.s_imei));
        map.insert(2, TarsValue::String(ua.s_apn));
        map.insert(3, TarsValue::String(ua.s_net_type));
        map.insert(4, TarsValue::String(ua.s_device_id));
        map.insert(5, TarsValue::String(ua.s_mid));
        TarsValue::Struct(map)
    }
}

impl TryFrom<TarsValue> for LiveAppUAEx {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(LiveAppUAEx {
            s_imei: take(1)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_apn: take(2)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_net_type: take(3)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_device_id: take(4)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_mid: take(5)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
        })
    }
}

#[derive(Debug, Default, PartialEq, Clone)]
pub struct WsRegisterGroupReq {
    group_id: Vec<String>,
    token: String,
}

impl WsRegisterGroupReq {
    pub fn new(group_id: Vec<String>, token: String) -> Self {
        Self { group_id, token }
    }
}

impl From<WsRegisterGroupReq> for TarsValue {
    fn from(req: WsRegisterGroupReq) -> Self {
        let mut map = FxHashMap::default();
        let group_id_vals = req
            .group_id
            .into_iter()
            .map(|s| Box::new(TarsValue::String(s)))
            .collect();
        map.insert(0, TarsValue::List(group_id_vals));
        map.insert(1, TarsValue::String(req.token));
        TarsValue::Struct(map)
    }
}

impl TryFrom<TarsValue> for WsRegisterGroupReq {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(WsRegisterGroupReq {
            group_id: take(0)
                .and_then(|v| v.try_into_list().ok())
                .map(|list| {
                    list.into_iter()
                        .filter_map(|v| v.try_into_string().ok())
                        .collect()
                })
                .unwrap_or_default(),
            token: take(1)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
        })
    }
}

#[derive(Debug, Default, PartialEq, Clone)]
pub struct GetCdnTokenExReq {
    flv_url: String,
    stream_name: String,
    loop_time: i32,
    id: HuyaUserId,
    app_id: i32,
}

impl GetCdnTokenExReq {
    pub fn new() -> Self {
        Self {
            flv_url: String::new(),
            stream_name: String::new(),
            loop_time: 0,
            id: HuyaUserId::default(),
            app_id: 66,
        }
    }

    pub fn with_id(mut self, id: HuyaUserId) -> Self {
        self.id = id;
        self
    }

    pub fn with_flv_url(mut self, flv_url: String) -> Self {
        self.flv_url = flv_url;
        self
    }

    pub fn with_stream_name(mut self, stream_name: String) -> Self {
        self.stream_name = stream_name;
        self
    }
}

impl TryFrom<TarsValue> for GetCdnTokenExReq {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(GetCdnTokenExReq {
            flv_url: take(0)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            stream_name: take(1)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            loop_time: take(2)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            id: take(3)
                .and_then(|v| HuyaUserId::try_from(v).ok())
                .unwrap_or_default(),
            app_id: take(4)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
        })
    }
}

impl From<GetCdnTokenExReq> for TarsValue {
    fn from(req: GetCdnTokenExReq) -> Self {
        let mut struct_map = FxHashMap::default();
        struct_map.insert(0, TarsValue::String(req.flv_url));
        struct_map.insert(1, TarsValue::String(req.stream_name));
        struct_map.insert(2, TarsValue::Int(req.loop_time));
        struct_map.insert(3, req.id.into());
        struct_map.insert(4, TarsValue::Int(req.app_id));
        TarsValue::Struct(struct_map)
    }
}

#[derive(Default, Debug, Clone, PartialEq)]
pub struct HuyaUserId {
    pub l_uid: i64,
    pub s_guid: String,
    pub s_token: String,
    pub s_huya_ua: String,
    pub s_cookie: String,
    pub i_token_type: i32,
    pub s_device_info: String,
    pub s_qimei: String,
}

impl HuyaUserId {
    pub fn new(l_uid: i64, s_guid: String, s_token: String, s_huya_ua: String) -> Self {
        Self {
            l_uid,
            s_guid,
            s_token,
            s_huya_ua,
            ..Default::default()
        }
    }

    pub fn with_device_info(mut self, s_device_info: String) -> Self {
        self.s_device_info = s_device_info;
        self
    }
}

impl From<HuyaUserId> for TarsValue {
    fn from(req: HuyaUserId) -> Self {
        let mut struct_map = FxHashMap::default();
        struct_map.insert(0, TarsValue::Long(req.l_uid));
        struct_map.insert(1, TarsValue::String(req.s_guid));
        struct_map.insert(2, TarsValue::String(req.s_token));
        struct_map.insert(3, TarsValue::String(req.s_huya_ua));
        struct_map.insert(4, TarsValue::String(req.s_cookie));
        struct_map.insert(5, TarsValue::Int(req.i_token_type));
        struct_map.insert(6, TarsValue::String(req.s_device_info));
        struct_map.insert(7, TarsValue::String(req.s_qimei));
        TarsValue::Struct(struct_map)
    }
}

impl TryFrom<TarsValue> for HuyaUserId {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(HuyaUserId {
            l_uid: take(0)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            s_guid: take(1)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_token: take(2)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_huya_ua: take(3)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_cookie: take(4)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            i_token_type: take(5)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            s_device_info: take(6)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_qimei: take(7)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
        })
    }
}

// x.GetLivingInfoReq from JavaScript
// tag 0: tId (UserId struct)
// tag 1: lTopSid (i64)
// tag 2: lSubSid (i64)
// tag 3: lPresenterUid (i64)
// tag 4: sTraceSource (string)
// tag 5: sPassword (string)
// tag 6: iRoomId (i64)
// tag 7: iFreeFlowFlag (i32)
// tag 8: iIpStack (i32)
#[derive(Default, Debug, Clone, PartialEq)]
pub struct GetLivingInfoReq {
    pub t_id: HuyaUserId,       // tag 0
    pub l_top_sid: i64,         // tag 1
    pub l_sub_sid: i64,         // tag 2
    pub l_presenter_uid: i64,   // tag 3
    pub s_trace_source: String, // tag 4
    pub s_password: String,     // tag 5
    pub i_room_id: i64,         // tag 6
    pub i_free_flow_flag: i32,  // tag 7
    pub i_ip_stack: i32,        // tag 8
}

impl GetLivingInfoReq {
    pub fn new(t_id: HuyaUserId, l_presenter_uid: i64) -> Self {
        Self {
            t_id,
            l_presenter_uid,
            ..Default::default()
        }
    }

    pub fn with_room_id(mut self, i_room_id: i64) -> Self {
        self.i_room_id = i_room_id;
        self
    }
}

impl From<GetLivingInfoReq> for TarsValue {
    fn from(req: GetLivingInfoReq) -> Self {
        let mut struct_map = FxHashMap::default();
        struct_map.insert(0, req.t_id.into());
        struct_map.insert(1, TarsValue::Long(req.l_top_sid));
        struct_map.insert(2, TarsValue::Long(req.l_sub_sid));
        struct_map.insert(3, TarsValue::Long(req.l_presenter_uid));
        struct_map.insert(4, TarsValue::String(req.s_trace_source));
        struct_map.insert(5, TarsValue::String(req.s_password));
        struct_map.insert(6, TarsValue::Long(req.i_room_id));
        struct_map.insert(7, TarsValue::Int(req.i_free_flow_flag));
        struct_map.insert(8, TarsValue::Int(req.i_ip_stack));
        TarsValue::Struct(struct_map)
    }
}

impl TryFrom<TarsValue> for GetLivingInfoReq {
    type Error = TarsError;

    fn try_from(value: TarsValue) -> Result<Self, Self::Error> {
        let mut map = value.try_into_struct()?;
        let mut take = |tag: u8| map.remove(&tag);

        Ok(GetLivingInfoReq {
            t_id: take(0)
                .and_then(|v| HuyaUserId::try_from(v).ok())
                .unwrap_or_default(),
            l_top_sid: take(1)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            l_sub_sid: take(2)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            l_presenter_uid: take(3)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            s_trace_source: take(4)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            s_password: take(5)
                .and_then(|v| v.try_into_string().ok())
                .unwrap_or_default(),
            i_room_id: take(6)
                .and_then(|v| v.try_into_i64().ok())
                .unwrap_or_default(),
            i_free_flow_flag: take(7)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
            i_ip_stack: take(8)
                .and_then(|v| v.try_into_i32().ok())
                .unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_huya_user_id_compatibility() {
        let user_id = HuyaUserId {
            l_uid: 123,
            s_guid: "guid".into(),
            s_token: "token".into(),
            s_huya_ua: "ua".into(),
            s_cookie: "cookie".into(),
            i_token_type: 1,
            s_device_info: "device".into(),
            s_qimei: "qimei".into(),
        };

        let tars_val = TarsValue::from(user_id.clone());
        let decoded = HuyaUserId::try_from(tars_val).unwrap();
        assert_eq!(user_id, decoded);
    }

    #[test]
    fn test_get_living_info_req_compatibility() {
        let req = GetLivingInfoReq {
            t_id: HuyaUserId::default(),
            l_top_sid: 100,
            l_sub_sid: 200,
            l_presenter_uid: 300,
            s_trace_source: "source".into(),
            s_password: "pass".into(),
            i_room_id: 400,
            i_free_flow_flag: 1,
            i_ip_stack: 2,
        };

        let tars_val = TarsValue::from(req.clone());
        let decoded = GetLivingInfoReq::try_from(tars_val).unwrap();
        assert_eq!(req, decoded);
    }

    #[test]
    fn test_websocket_command_compatibility() {
        let cmd = WebSocketCommand::new(
            1,
            vec![1, 2, 3],
            456,
            "trace".into(),
            0,
            123456789,
            "md5".into(),
        );

        let tars_val = TarsValue::from(cmd.clone());
        let decoded = WebSocketCommand::try_from(tars_val).unwrap();
        assert_eq!(cmd, decoded);
    }
}
