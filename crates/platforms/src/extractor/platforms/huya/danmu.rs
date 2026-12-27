//! Huya (虎牙) danmu provider.
//!
//! Implements danmu collection for the Huya streaming platform using the generic
//! WebSocket provider with TARS protocol for message encoding/decoding.
//!
//! Chat and gifts reach guests in the groups `live:{uid}` and `chat:{uid}`.
//! Noble titles and guard memberships are not recorded.

use std::time::Duration;

use bytes::Bytes;
use reqwest::Client;
use rustc_hash::FxHashMap;
use tars_codec::{
    decode_response_zero_copy, decode_tars_struct, encode_tars_value, next_request_id,
    types::{TarsMessage, TarsRequestHeader, TarsValue},
};
use tokio_tungstenite::tungstenite::http::HeaderMap;
use tokio_tungstenite::tungstenite::protocol::Message;
use tracing::debug;

use crate::danmaku::websocket::{
    ConnectionInputs, DanmuProtocol, DanmuProtocolFactory, DanmuProtocolOutput, cookie_header,
};
use crate::danmaku::{
    Coin, DanmakuError, DanmuHistory, DanmuItem, DanmuMessage, GiftValue, Result,
};
use crate::extractor::default::DEFAULT_UA;
use crate::extractor::platforms::huya::web::PROFILE_INFO_REGEX;

use super::URL_REGEX;
use super::danmu_models::{HuyaSourceType, HuyaWsCmd, huya_uri};
use super::tars::{
    GetLivingInfoRsp, HuyaUserId, LiveAppUAEx, LiveLaunchReq, LiveUserBase, MessageNotice,
    SendItemSubBroadcastPacket, WebSocketCommand, WsPushMessage, WsPushMessageV2,
    WsRegisterGroupReq, build_get_living_info_by_room_id_request, build_get_living_info_request,
};
use crate::extractor::utils::capture_group_1_owned;

/// Huya WebSocket server URL
const HUYA_WS_URL: &str = "wss://cdnws.api.huya.com:443";
const HUYA_BASE_URL: &str = "https://www.huya.com";

/// Values of `MessageNotice::i_show_mode` that Huya's player shows as danmu: 0
/// for everywhere and 2 for danmu only. 1 is for the chat panel only, such as
/// who sent the most of a gift today.
const DANMU_SHOW_MODES: [i32; 2] = [0, 2];

/// Heartbeat interval in seconds
const HEARTBEAT_INTERVAL_SECS: u64 = 60;

// Heartbeat message
const HEARTBEAT: &[u8] = &[
    0x00, 0x03, 0x1d, 0x00, 0x00, 0x69, 0x00, 0x00, 0x00, 0x69, 0x10, 0x03, 0x2c, 0x3c, 0x4c, 0x56,
    0x08, 0x6f, 0x6e, 0x6c, 0x69, 0x6e, 0x65, 0x75, 0x69, 0x66, 0x0f, 0x4f, 0x6e, 0x55, 0x73, 0x65,
    0x72, 0x48, 0x65, 0x61, 0x72, 0x74, 0x42, 0x65, 0x61, 0x74, 0x7d, 0x00, 0x00, 0x3c, 0x08, 0x00,
    0x01, 0x06, 0x04, 0x74, 0x52, 0x65, 0x71, 0x1d, 0x00, 0x00, 0x2f, 0x0a, 0x0a, 0x0c, 0x16, 0x00,
    0x26, 0x00, 0x36, 0x07, 0x61, 0x64, 0x72, 0x5f, 0x77, 0x61, 0x70, 0x46, 0x00, 0x0b, 0x12, 0x03,
    0xae, 0xf0, 0x0f, 0x22, 0x03, 0xae, 0xf0, 0x0f, 0x3c, 0x42, 0x6d, 0x52, 0x02, 0x60, 0x5c, 0x60,
    0x01, 0x7c, 0x82, 0x00, 0x0b, 0xb0, 0x1f, 0x9c, 0xac, 0x0b, 0x8c, 0x98, 0x0c, 0xa8, 0x0c, 0x20,
];

/// Huya chat.
pub(crate) struct HuyaDanmu;

/// Huya Protocol Implementation
pub(crate) struct HuyaDanmuProtocol {
    client: Client,
    base_url: std::borrow::Cow<'static, str>,
    /// The account's cookies, if any.
    cookies: Option<String>,
    history: DanmuHistory,
    /// Presenter UID resolved from extras, room HTML page, or `getLivingInfo`
    presenter_uid: Option<i64>,
    /// Whether `RegisterGroupReq` has been sent for the current connection
    joined_group: bool,
}

impl HuyaDanmuProtocol {
    fn new(connection: ConnectionInputs) -> Self {
        Self {
            client: connection.client,
            base_url: std::borrow::Cow::Borrowed(HUYA_BASE_URL),
            cookies: connection.cookies,
            history: connection.history,
            presenter_uid: connection
                .extras
                .get("presenter_uid")
                .and_then(|uid| uid.trim().parse().ok())
                .filter(|&uid| uid > 0),
            joined_group: false,
        }
    }

    pub(crate) fn extract_presenter_uid_from_html(html: &str) -> Result<i64> {
        #[derive(serde::Deserialize)]
        struct ProfileUid {
            #[serde(default, deserialize_with = "super::models::deserialize_lp")]
            lp: i64,
        }

        let profile_info_str = PROFILE_INFO_REGEX
            .captures(html)
            .and_then(|caps| caps.get(1))
            .map(|m| m.as_str())
            .ok_or_else(|| {
                DanmakuError::protocol("Could not find TT_PROFILE_INFO on Huya room page")
            })?;
        let profile_info: ProfileUid = serde_json::from_str(profile_info_str)
            .map_err(|e| DanmakuError::protocol(format!("Invalid Huya TT_PROFILE_INFO: {e}")))?;
        if profile_info.lp <= 0 {
            return Err(DanmakuError::connection(
                "Huya room presenter_uid not found",
            ));
        }
        Ok(profile_info.lp)
    }

    async fn resolve_vanity_presenter_uid(&self, slug: &str) -> Result<i64> {
        let url = format!("{}/{slug}", self.base_url.trim_end_matches('/'));
        let request = self
            .client
            .get(&url)
            .header(reqwest::header::USER_AGENT, DEFAULT_UA)
            .header(reqwest::header::ORIGIN, HUYA_BASE_URL)
            .header(reqwest::header::REFERER, HUYA_BASE_URL)
            .headers(cookie_header(self.cookies.as_deref()));
        let response = request.send().await.map_err(|e| {
            DanmakuError::connection(format!("Failed to fetch Huya room page: {e}"))
        })?;
        if !response.status().is_success() {
            return Err(DanmakuError::connection(format!(
                "Huya room page returned HTTP {}",
                response.status()
            )));
        }
        let html = response
            .text()
            .await
            .map_err(|e| DanmakuError::connection(format!("Failed to read Huya room page: {e}")))?;
        Self::extract_presenter_uid_from_html(&html)
    }
}

impl DanmuProtocolFactory for HuyaDanmu {
    type Protocol = HuyaDanmuProtocol;

    fn platform(&self) -> &str {
        "huya"
    }

    fn supports_url(&self, url: &str) -> bool {
        URL_REGEX.is_match(url)
    }

    fn room_id_extras(&self) -> &'static [&'static str] {
        &["presenter_uid"]
    }

    fn extract_room_id(&self, url: &str) -> Option<String> {
        capture_group_1_owned(&URL_REGEX, url)
    }

    fn create_protocol(&self, connection: ConnectionInputs) -> Self::Protocol {
        HuyaDanmuProtocol::new(connection)
    }
}

impl DanmuProtocol for HuyaDanmuProtocol {
    async fn websocket_url(&mut self, room_id: &str) -> Result<String> {
        let trimmed = room_id.trim();
        let is_numeric = !trimmed.is_empty()
            && trimmed.bytes().all(|b| b.is_ascii_digit())
            && trimmed.parse::<i64>().is_ok_and(|id| id > 0);
        if self.presenter_uid.is_none() && !is_numeric {
            let uid = self.resolve_vanity_presenter_uid(trimmed).await?;
            self.presenter_uid = Some(uid);
        }
        Ok(HUYA_WS_URL.to_string())
    }

    fn headers(&self, _room_id: &str) -> HeaderMap {
        cookie_header(self.cookies.as_deref())
    }

    async fn handshake_messages(&mut self, room_id: &str) -> Result<Vec<Message>> {
        let ua = format!(
            "webh5&{}&websocket",
            jiff::Timestamp::now().strftime("%y%m%d%H%M")
        );
        let device = "chrome";

        // 1. Living info packet: use presenter_uid when known, else query by numeric room_id
        let living_info_packet = if let Some(presenter_uid) = self.presenter_uid {
            Self::create_living_info_packet(presenter_uid, &ua, device)?
        } else {
            let trimmed = room_id.trim();
            let room_id_num: i64 = (!trimmed.is_empty()
                && trimmed.bytes().all(|b| b.is_ascii_digit()))
            .then(|| trimmed.parse::<i64>().ok())
            .flatten()
            .filter(|&id| id > 0)
            .ok_or_else(|| DanmakuError::connection("Invalid room ID".to_string()))?;
            Self::create_living_info_by_room_id_packet(room_id_num, &ua, device)?
        };

        // 2. Register packet
        let reg_packet = Self::create_do_launch_packet(&ua, device)?;

        Ok(vec![
            Message::Binary(living_info_packet),
            Message::Binary(reg_packet),
        ])
    }

    fn heartbeat_message(&self) -> Option<Message> {
        Some(Message::Binary(Bytes::from_static(HEARTBEAT)))
    }

    fn heartbeat_interval(&self) -> Duration {
        Duration::from_secs(HEARTBEAT_INTERVAL_SECS)
    }

    async fn decode_message(
        &mut self,
        message: &Message,
        room_id: &str,
    ) -> Result<DanmuProtocolOutput> {
        match message {
            Message::Binary(data) => self.parse_socket_command(data, room_id),
            _ => Ok(DanmuProtocolOutput::default()),
        }
    }
}

// Static helper methods for TARS encoding/decoding
impl HuyaDanmuProtocol {
    pub fn create_living_info_packet(presenter_uid: i64, ua: &str, device: &str) -> Result<Bytes> {
        let packet = build_get_living_info_request(presenter_uid, ua, device)
            .map_err(|e| DanmakuError::connection(format!("Failed to build packet: {}", e)))?;
        Self::wrap_wup_req(packet)
    }

    pub fn create_living_info_by_room_id_packet(
        room_id: i64,
        ua: &str,
        device: &str,
    ) -> Result<Bytes> {
        let packet = build_get_living_info_by_room_id_request(room_id, ua, device)
            .map_err(|e| DanmakuError::connection(format!("Failed to build packet: {}", e)))?;
        Self::wrap_wup_req(packet)
    }

    fn wrap_wup_req(packet: Bytes) -> Result<Bytes> {
        let req = WebSocketCommand::new(
            HuyaWsCmd::WupReq as i32,
            packet,
            0,
            String::new(),
            0,
            0,
            String::new(),
        );
        encode_tars_value(&TarsValue::from(req))
            .map_err(|e| DanmakuError::connection(format!("Failed to encode packet: {}", e)))
            .map(bytes::BytesMut::freeze)
    }

    pub fn create_do_launch_packet(ua: &str, device: &str) -> Result<Bytes> {
        let user_id = HuyaUserId::new(0, String::new(), String::new(), ua.to_string())
            .with_device_info(device.to_string());
        let user_base = LiveUserBase::new(HuyaSourceType::PcWeb as i32, 0, LiveAppUAEx::default());
        let live_launch_req = LiveLaunchReq::new(user_id, user_base, true);

        let body_bytes = encode_tars_value(&TarsValue::from(live_launch_req))
            .map_err(|e| DanmakuError::connection(format!("Failed to encode body: {}", e)))?
            .freeze();

        let mut body_map = FxHashMap::default();
        body_map.insert("tReq".to_string(), body_bytes);

        let message = TarsMessage {
            header: TarsRequestHeader {
                version: 3,
                packet_type: 0,
                message_type: 0,
                request_id: next_request_id(),
                servant_name: "liveui".to_string(),
                func_name: "doLaunch".to_string(),
                timeout: 0,
                context: FxHashMap::default(),
                status: FxHashMap::default(),
            },
            body: body_map,
        };

        let encoded = tars_codec::encode_request(&message)
            .map_err(|e| {
                DanmakuError::connection(format!("Failed to encode room join packet: {}", e))
            })?
            .freeze();

        Self::wrap_wup_req(encoded)
    }

    pub fn create_create_join_group_packet(presenter_uid: i64) -> Result<Bytes> {
        let register_req = WsRegisterGroupReq::new(
            vec![
                format!("live:{}", presenter_uid),
                format!("chat:{}", presenter_uid),
            ],
            String::new(), // token is empty
        );
        let register_bytes = encode_tars_value(&TarsValue::from(register_req))
            .map_err(|e| DanmakuError::connection(format!("Failed to encode register: {}", e)))?
            .freeze();
        let socket_cmd = WebSocketCommand::new(
            HuyaWsCmd::RegisterGroupReq as i32,
            register_bytes,
            0,
            String::new(),
            0,
            0,
            String::new(),
        );
        Ok(encode_tars_value(&TarsValue::from(socket_cmd))
            .map_err(|e| DanmakuError::connection(format!("Failed to encode socket cmd: {}", e)))?
            .freeze())
    }

    fn maybe_join_group_outbound(&mut self) -> Vec<Message> {
        if self.joined_group {
            return Vec::new();
        }
        let Some(presenter_uid) = self.presenter_uid.filter(|&uid| uid > 0) else {
            return Vec::new();
        };
        match Self::create_create_join_group_packet(presenter_uid) {
            Ok(packet) => {
                debug!(
                    presenter_uid,
                    "Queued join group packet for live/chat groups"
                );
                self.joined_group = true;
                vec![Message::Binary(packet)]
            }
            Err(e) => {
                debug!("Failed to create join group packet: {}", e);
                Vec::new()
            }
        }
    }

    /// Parse incoming WebSocket command and handle protocol-level responses
    fn parse_socket_command(
        &mut self,
        data: &Bytes,
        _room_id: &str,
    ) -> Result<DanmuProtocolOutput> {
        if data.len() < 4 {
            return Ok(DanmuProtocolOutput::default());
        }

        // Decode the WebSocketCommand wrapper zero-copy via Bytes refcount clone
        let tars_val = match decode_tars_struct(data.clone()) {
            Ok(v) => v,
            Err(e) => {
                debug!("Failed to decode TARS value from socket command: {}", e);
                return Ok(DanmuProtocolOutput::default());
            }
        };

        let socket_cmd = match WebSocketCommand::try_from(tars_val) {
            Ok(cmd) => cmd,
            Err(e) => {
                debug!("Failed to convert TARS value to WebSocketCommand: {}", e);
                return Ok(DanmuProtocolOutput::default());
            }
        };

        let cmd_type = socket_cmd.cmd_type();
        match cmd_type {
            // WupRsp (4) - handle getLivingInfo (presenter_uid discovery) and doLaunch
            4 => {
                let inner_data = socket_cmd.data().clone();
                if inner_data.is_empty() {
                    debug!("Received empty WupRsp");
                    return Ok(DanmuProtocolOutput::default());
                }

                let message = match decode_response_zero_copy(inner_data) {
                    Ok(msg) => msg,
                    Err(e) => {
                        debug!("Failed to decode WupRsp inner message: {}", e);
                        return Ok(DanmuProtocolOutput::default());
                    }
                };

                match message.header.func_name.as_str() {
                    "getLivingInfo" => {
                        if let Some(resp_bytes) = message.body.get("tRsp")
                            && let Ok(val) = tars_codec::de::from_bytes(resp_bytes.clone())
                            && let Ok(rsp) = GetLivingInfoRsp::try_from(val)
                        {
                            let uid = if rsp.t_notice.l_presenter_uid > 0 {
                                rsp.t_notice.l_presenter_uid
                            } else {
                                rsp.t_stream_setting_notice.l_presenter_uid
                            };
                            if uid > 0 && self.presenter_uid.is_none() {
                                debug!(
                                    presenter_uid = uid,
                                    "Resolved presenter_uid from getLivingInfo"
                                );
                                self.presenter_uid = Some(uid);
                            }
                        }
                        let outbound = self.maybe_join_group_outbound();
                        Ok(DanmuProtocolOutput::outbound(outbound))
                    }
                    "doLaunch" => {
                        debug!("Received doLaunch response");
                        let outbound = self.maybe_join_group_outbound();
                        Ok(DanmuProtocolOutput::outbound(outbound))
                    }
                    other => {
                        debug!("Received WupRsp with func_name: {}", other);
                        Ok(DanmuProtocolOutput::default())
                    }
                }
            }
            // MsgPushReq (7) - one push message
            7 => {
                let push =
                    decode_tars_struct(socket_cmd.data().clone()).and_then(WsPushMessage::try_from);
                match push {
                    Ok(push) => {
                        let item = self.parse_push(push.i_uri, push.s_msg, push.l_msg_id);
                        Ok(Vec::from_iter(item).into())
                    }
                    Err(e) => {
                        debug!("Failed to decode WsPushMessage: {}", e);
                        Ok(DanmuProtocolOutput::default())
                    }
                }
            }
            // MsgPushReqV2 (22) - several push messages
            22 => {
                let push = decode_tars_struct(socket_cmd.data().clone())
                    .and_then(WsPushMessageV2::try_from);
                match push {
                    Ok(push) => {
                        let items: Vec<_> = push
                            .v_msg_item
                            .into_iter()
                            .filter_map(|item| {
                                self.parse_push(item.i_uri, item.s_msg, item.l_msg_id)
                            })
                            .collect();
                        Ok(items.into())
                    }
                    Err(e) => {
                        debug!("Failed to decode WsPushMessageV2: {}", e);
                        Ok(DanmuProtocolOutput::default())
                    }
                }
            }
            // RegisterGroupRsp (17) - acknowledgment of group registration
            17 => {
                debug!("Successfully registered to group");
                Ok(DanmuProtocolOutput::default())
            }
            // Other types
            _ => Ok(DanmuProtocolOutput::default()),
        }
    }

    /// Parse a push message, `None` for one that is neither chat nor a gift.
    fn parse_push(&self, uri: i64, payload: Bytes, msg_id: i64) -> Option<DanmuItem> {
        let message = match uri {
            huya_uri::MESSAGE_NOTICE => decode_tars_struct(payload)
                .and_then(MessageNotice::try_from)
                .map(|notice| chat_message(notice, msg_id)),
            huya_uri::SEND_ITEM => decode_tars_struct(payload)
                .and_then(SendItemSubBroadcastPacket::try_from)
                .map(|gift| self.gift_message(gift, msg_id)),
            _ => return None,
        };
        match message {
            Ok(message) => message.map(DanmuItem::Message),
            Err(e) => {
                debug!(uri, "Failed to decode push message: {}", e);
                None
            }
        }
    }

    /// Each message of a combo has its step number. Huya leaves some steps out
    /// and sends some in the wrong order, so record what the total grew by. Its
    /// website identifies a combo by the same three values.
    fn gift_message(&self, gift: SendItemSubBroadcastPacket, msg_id: i64) -> Option<DanmuMessage> {
        let sent = u32::try_from(gift.i_item_count).ok()?;
        let count = if gift.l_combo_seq_id == 0 {
            sent
        } else {
            let steps = u32::try_from(gift.i_item_group).ok()?;
            let combo = format!(
                "{}-{}-{}",
                gift.l_sender_uid, gift.i_item_type, gift.l_combo_seq_id
            );
            self.history
                .advance_named_combo(&combo, sent.saturating_mul(steps))
        };
        if count == 0 {
            return None;
        }

        let message = DanmuMessage::gift(
            msg_id.to_string(),
            gift.l_sender_uid.to_string(),
            gift.s_sender_nick,
            gift.s_props_name,
            count,
        );
        let price = u64::try_from(gift.l_pay_total)
            .ok()
            .and_then(|total| total.checked_div(sent.into()))
            .filter(|price| *price > 0);
        Some(match price {
            Some(price) => message.with_gift_value(GiftValue::new(price, Coin::HuyaCoinCent)),
            None => message,
        })
    }
}

/// Convert a chat message, `None` for one that Huya's player does not show as
/// danmu: a sender UID of -1, or a show mode outside [`DANMU_SHOW_MODES`].
fn chat_message(notice: MessageNotice, msg_id: i64) -> Option<DanmuMessage> {
    if notice.s_content.is_empty()
        || notice.t_user_info.l_uid == -1
        || !DANMU_SHOW_MODES.contains(&notice.i_show_mode)
    {
        return None;
    }
    let message = DanmuMessage::chat(
        msg_id.to_string(),
        notice.t_user_info.l_uid.to_string(),
        notice.t_user_info.s_nick_name,
        notice.s_content,
    );
    Some(match bullet_color(notice.t_bullet_format.i_color) {
        Some(color) => message.with_color(color),
        None => message,
    })
}

/// The `#RRGGBB` colour of a chat message, or `None` for an uncoloured one.
///
/// Huya marks ordinary chat with `255`, which read as RGB would turn every
/// plain message blue. `-1` and `0` also mean uncoloured, and anything outside
/// 24-bit RGB is not a colour.
fn bullet_color(i_color: i32) -> Option<String> {
    match i_color {
        255 => None,
        1..=0xFF_FFFF => Some(format!("#{i_color:06X}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::danmaku::{ConnectionConfig, DanmuProvider, websocket::WebSocketDanmuProvider};

    fn encode_wup_rsp(func_name: &str, body: FxHashMap<String, Bytes>) -> Bytes {
        let msg = TarsMessage {
            header: TarsRequestHeader {
                version: 3,
                packet_type: 0,
                message_type: 0,
                request_id: 1,
                servant_name: "liveui".to_string(),
                func_name: func_name.to_string(),
                timeout: 0,
                context: FxHashMap::default(),
                status: FxHashMap::default(),
            },
            body,
        };
        let inner = tars_codec::encode_request(&msg).unwrap().freeze();
        let cmd = WebSocketCommand::new(
            HuyaWsCmd::WupRsp as i32,
            inner,
            0,
            String::new(),
            0,
            0,
            String::new(),
        );
        encode_tars_value(&TarsValue::from(cmd)).unwrap().freeze()
    }

    fn decode_group_ids_from_outbound(msg: &Message) -> Vec<String> {
        let Message::Binary(bytes) = msg else {
            panic!("expected binary RegisterGroupReq");
        };
        let cmd_val = decode_tars_struct(bytes.clone()).unwrap();
        let cmd = WebSocketCommand::try_from(cmd_val).unwrap();
        assert_eq!(cmd.cmd_type(), HuyaWsCmd::RegisterGroupReq as i32);
        let reg_val = decode_tars_struct(cmd.data().clone()).unwrap();
        let reg = WsRegisterGroupReq::try_from(reg_val).unwrap();
        let TarsValue::Struct(mut fields) = TarsValue::from(reg) else {
            unreachable!();
        };
        fields
            .remove(&0)
            .unwrap()
            .try_into_list()
            .unwrap()
            .into_iter()
            .map(|v| v.try_into_string().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn configured_presenter_uid_and_get_living_info_discovery_join_correct_groups() {
        use crate::extractor::platforms::huya::tars::StreamSettingNotice;

        // 1. The extractor's presenter_uid joins live:{uid} and chat:{uid}.
        let mut proto = HuyaDanmuProtocol::new(ConnectionInputs {
            extras: [("presenter_uid".to_string(), "1199511627776".to_string())].into(),
            ..ConnectionInputs::default()
        });

        let launch_rsp = encode_wup_rsp("doLaunch", FxHashMap::default());
        let (_, outbound) = proto
            .decode_message(&Message::Binary(launch_rsp.clone()), "660000")
            .await
            .unwrap()
            .into_parts();
        assert_eq!(outbound.len(), 1);
        assert_eq!(
            decode_group_ids_from_outbound(&outbound[0]),
            vec!["live:1199511627776", "chat:1199511627776"]
        );
        // Subsequent WupRsp must not re-send RegisterGroupReq.
        let (_, dup_outbound) = proto
            .decode_message(&Message::Binary(launch_rsp), "660000")
            .await
            .unwrap()
            .into_parts();
        assert!(dup_outbound.is_empty());

        // 2. Numeric room_id without presenter_uid queries getLivingInfo by room_id and extracts l_presenter_uid.
        let mut proto_num = HuyaDanmuProtocol::new(ConnectionInputs::default());
        let hs = proto_num.handshake_messages("660000").await.unwrap();
        assert_eq!(hs.len(), 2);

        let rsp_struct = GetLivingInfoRsp {
            b_is_living: 1,
            t_stream_setting_notice: StreamSettingNotice {
                l_presenter_uid: 99887766,
                ..Default::default()
            },
            ..Default::default()
        };
        let trsp_bytes = tars_codec::encode_tars_value_wrapped(&TarsValue::from(rsp_struct))
            .unwrap()
            .freeze();
        let mut body = FxHashMap::default();
        body.insert("tRsp".to_string(), trsp_bytes);
        let living_rsp = encode_wup_rsp("getLivingInfo", body);

        let (_, outbound_num) = proto_num
            .decode_message(&Message::Binary(living_rsp), "660000")
            .await
            .unwrap()
            .into_parts();
        assert_eq!(outbound_num.len(), 1);
        assert_eq!(
            decode_group_ids_from_outbound(&outbound_num[0]),
            vec!["live:99887766", "chat:99887766"]
        );
    }

    #[tokio::test]
    async fn vanity_slug_resolves_presenter_uid_from_room_page() {
        use crate::extractor::test_support::serve_once;

        let page_url = serve_once(
            "200 OK",
            r#"<html><script>var TT_PROFILE_INFO = {"lp":"44556677","aid":1};</script></html>"#,
        )
        .await;
        let base_origin = page_url.trim_end_matches('/').to_string();

        let mut proto = HuyaDanmuProtocol {
            base_url: std::borrow::Cow::Owned(base_origin),
            ..HuyaDanmuProtocol::new(ConnectionInputs::default())
        };
        proto.websocket_url("baozou").await.unwrap();
        assert_eq!(proto.presenter_uid, Some(44556677));
    }

    fn frame(command: HuyaWsCmd, payload: TarsValue) -> Message {
        let payload = encode_tars_value(&payload).unwrap().freeze();
        let command = WebSocketCommand::new(
            command as i32,
            payload,
            0,
            String::new(),
            0,
            0,
            String::new(),
        );
        Message::Binary(
            encode_tars_value(&TarsValue::from(command))
                .unwrap()
                .freeze(),
        )
    }

    /// A frame with several push messages, each a URI and its payload.
    fn push_v2(messages: Vec<(i64, TarsValue)>) -> Message {
        let items = messages.into_iter().map(|(uri, payload)| {
            let payload = encode_tars_value(&payload).unwrap().freeze();
            Box::new(TarsValue::Struct(FxHashMap::from_iter([
                (0, TarsValue::Long(uri)),
                (1, TarsValue::SimpleList(payload)),
                (2, TarsValue::Long(1)),
            ])))
        });
        frame(
            HuyaWsCmd::MsgPushReqV2,
            TarsValue::Struct(FxHashMap::from_iter([
                (0, TarsValue::String("chat:1".into())),
                (1, TarsValue::List(items.collect())),
            ])),
        )
    }

    fn gift(name: &str, count: i32, step: i32, combo: i64, total: i64) -> TarsValue {
        TarsValue::Struct(FxHashMap::from_iter([
            (0, TarsValue::Int(20206)),
            (2, TarsValue::Int(count)),
            (4, TarsValue::Long(7)),
            (6, TarsValue::String("Ann".into())),
            (9, TarsValue::Int(step)),
            (20, TarsValue::String(name.into())),
            (39, TarsValue::Long(combo)),
            (41, TarsValue::Long(total)),
        ]))
    }

    fn chat(content: &str, show_mode: i32) -> TarsValue {
        TarsValue::from(MessageNotice {
            s_content: content.into(),
            i_show_mode: show_mode,
            ..Default::default()
        })
    }

    async fn decode(
        protocol: &mut HuyaDanmuProtocol,
        message: Message,
    ) -> Vec<(String, u64, Option<GiftValue>)> {
        let output = protocol.decode_message(&message, "1").await.unwrap();
        let (items, _) = output.into_parts();
        items
            .into_iter()
            .map(|item| {
                let DanmuItem::Message(message) = item else {
                    panic!("expected a message");
                };
                let metadata = message.metadata.unwrap_or_default();
                match metadata.get("gift_name") {
                    Some(name) => (
                        name.as_str().unwrap().to_owned(),
                        metadata["gift_count"].as_u64().unwrap(),
                        message.gift_value,
                    ),
                    None => (message.content, 0, None),
                }
            })
            .collect()
    }

    #[tokio::test]
    async fn gift_combos_are_counted_once_across_lost_steps_and_connections() {
        let history = DanmuHistory::default();
        let connect = || {
            HuyaDanmuProtocol::new(ConnectionInputs {
                history: history.clone(),
                ..ConnectionInputs::default()
            })
        };
        let bells = |step| push_v2(vec![(6501, gift("Bell", 10, step, 99, 1000))]);
        let price = Some(GiftValue::new(100, Coin::HuyaCoinCent));
        let recorded = |count| vec![("Bell".to_owned(), count, price)];

        let mut protocol = connect();
        assert_eq!(decode(&mut protocol, bells(1)).await, recorded(10));
        // Steps 2 and 3 are missing, and step 3 arrives late.
        assert_eq!(decode(&mut protocol, bells(4)).await, recorded(30));
        assert_eq!(decode(&mut protocol, bells(3)).await, vec![]);
        assert_eq!(decode(&mut connect(), bells(5)).await, recorded(10));
    }

    #[tokio::test]
    async fn push_frames_yield_the_chat_huya_shows_as_danmu_and_the_gifts() {
        let mut protocol = HuyaDanmuProtocol::new(ConnectionInputs::default());
        let messages = push_v2(vec![
            (1400, chat("hello", 0)),
            (1400, chat("Ann sent the most today", 1)),
            (1400, chat("on the video only", 2)),
            (6111, chat("not a chat message", 0)),
            (6501, gift("Free", 1, 1, 5, 0)),
            (6501, gift("Flower", 3, 1, 0, 5700)),
            (6501, gift("Flower", 3, 1, 0, 5700)),
        ]);
        assert_eq!(
            decode(&mut protocol, messages).await,
            vec![
                ("hello".to_owned(), 0, None),
                ("on the video only".to_owned(), 0, None),
                ("Free".to_owned(), 1, None),
                (
                    "Flower".to_owned(),
                    3,
                    Some(GiftValue::new(1900, Coin::HuyaCoinCent))
                ),
                (
                    "Flower".to_owned(),
                    3,
                    Some(GiftValue::new(1900, Coin::HuyaCoinCent))
                ),
            ]
        );

        let single = WsPushMessage {
            i_uri: 6501,
            s_msg: encode_tars_value(&gift("Book", 2, 1, 6, 19_800))
                .unwrap()
                .freeze(),
            ..Default::default()
        };
        assert_eq!(
            decode(&mut protocol, frame(HuyaWsCmd::MsgPushReq, single.into())).await,
            vec![(
                "Book".to_owned(),
                2,
                Some(GiftValue::new(9900, Coin::HuyaCoinCent))
            )]
        );
    }

    /// Integration test: Connect to a real Huya room and verify handshake
    /// This test requires network access and a live Huya room
    #[tokio::test]
    #[ignore] // Run with: cargo test --package platforms -- --ignored test_real_connection
    async fn test_real_connection() {
        use crate::extractor::default::default_client;
        use std::time::Duration;
        use tokio::time::timeout;

        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .init();

        // Use a popular room that's likely to be live
        let room_id = "660000";

        let provider = WebSocketDanmuProvider::new(HuyaDanmu, default_client());

        // Test connection with timeout
        let connect_result = timeout(
            Duration::from_secs(10),
            provider.connect(room_id, ConnectionConfig::default()),
        )
        .await;

        assert!(connect_result.is_ok(), "Connection timed out");
        let mut items = connect_result.unwrap().expect("Failed to connect");

        // Try to receive messages for a few seconds
        let mut message_count = 0;
        let start = std::time::Instant::now();

        while start.elapsed() < Duration::from_secs(600) {
            match timeout(Duration::from_millis(500), items.recv()).await {
                Ok(Some(item)) => match item {
                    crate::danmaku::DanmuItem::Message(msg) => {
                        println!("{}: {}", msg.username, msg.content);
                        message_count += 1;
                    }
                    crate::danmaku::DanmuItem::Control(control) => {
                        println!("[control] {:?}", control);
                    }
                    crate::danmaku::DanmuItem::Established => println!("[established]"),
                },
                Ok(None) => {
                    println!("Stream closed by provider");
                    break;
                }
                Err(_) => {
                    // Timeout, continue
                }
            }
        }

        println!("Received {} danmu messages", message_count);
    }

    /// Integration test: Verify WebSocket command decoding
    #[tokio::test]
    #[ignore]
    async fn test_websocket_command_flow() {
        use futures::{SinkExt, StreamExt};
        use std::time::Duration;
        use tokio::time::timeout;
        use tokio_tungstenite::connect_async;

        let room_id = "660000";
        let mut protocol = HuyaDanmuProtocol::new(ConnectionInputs::default());

        // Connect directly to verify the flow
        let ws_url = protocol.websocket_url(room_id).await.unwrap();
        println!("Connecting to: {}", ws_url);

        let (mut ws_stream, _) = timeout(Duration::from_secs(5), connect_async(&ws_url))
            .await
            .expect("Connection timed out")
            .expect("Failed to connect");

        // Send handshake messages
        let handshake_msgs = protocol.handshake_messages(room_id).await.unwrap();
        for msg in handshake_msgs {
            ws_stream.send(msg).await.expect("Failed to send handshake");
        }
        println!("Sent handshake messages");

        // Receive a few messages and verify WebSocketCommand decoding
        let mut response_count = 0;
        let start = std::time::Instant::now();

        while start.elapsed() < Duration::from_secs(10) && response_count < 20 {
            tokio::select! {
                msg_result = ws_stream.next() => {
                    match msg_result {
                        Some(Ok(Message::Binary(data))) => {
                            // Try to decode as WebSocketCommand using manual pattern
                            if let Ok(tars_val) = tars_codec::decode_tars_value(data.clone()) && let Ok(cmd) = WebSocketCommand::try_from(tars_val) {
                                    let _cmd_type = cmd.cmd_type();
                                    response_count += 1;

                                    // Parse through our protocol
                                    match protocol.parse_socket_command(&data, room_id) {
                                        Ok(output) => {
                                            let (items, outbound) = output.into_parts();
                                            for response in outbound {
                                                ws_stream.send(response).await.expect("Failed to send response");
                                            }
                                            for item in items {
                                                match item {
                                                    crate::danmaku::DanmuItem::Message(danmu) => {
                                                        println!(
                                                            "  -> Danmu: {} - {}",
                                                            danmu.username, danmu.content
                                                        );
                                                    }
                                                    crate::danmaku::DanmuItem::Control(control) => {
                                                        println!("  -> Control: {:?}", control);
                                                    }
                                                    crate::danmaku::DanmuItem::Established => {}
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            println!("  -> Parse error: {}", e);
                                        }
                                    }
                                }
                        }
                        Some(Ok(other)) => {
                            println!("Received other message: {:?}", other);
                        }
                        Some(Err(e)) => {
                            println!("WebSocket error: {}", e);
                            break;
                        }
                        None => {
                            println!("WebSocket closed");
                            break;
                        }
                    }
                }
            }
        }

        println!("Received {} WebSocket commands", response_count);
        assert!(
            response_count > 0,
            "Should have received at least one WebSocket command"
        );

        let _ = ws_stream.close(None).await;
    }
}
