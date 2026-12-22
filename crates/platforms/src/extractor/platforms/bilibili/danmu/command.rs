//! Bilibili notification (`op = 5`) command parsing (chat, gifts, super chat, control events).

use std::borrow::Cow;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use prost::Message as ProstMessage;
use serde::Deserialize;
use serde_json::Value;
use tracing::debug;

use crate::danmaku::{ChatPosition, Coin, DanmuControlEvent, DanmuItem, DanmuMessage, GiftValue};

// Borrow the Base64 payload and skip unrelated JSON fields on the common gift
// path. Cow still accepts escaped strings, allocating only when unescaping.
#[derive(Deserialize)]
struct GiftNotification<'a> {
    #[serde(borrow)]
    cmd: Cow<'a, str>,
    #[serde(borrow)]
    data: GiftPayload<'a>,
}

#[derive(Deserialize)]
struct GiftPayload<'a> {
    #[serde(borrow)]
    pb: Cow<'a, str>,
}

// Subset of SEND_GIFT_V2 used for recording. Tags follow the schema shipped in
// blive-message-listener@0.5.6-beta.1 (src/protobuf/SEND_GIFT_V2.proto.ts).
// Prost skips other fields, including nested medal and animation information.
#[derive(Clone, PartialEq, prost::Message)]
pub(super) struct SendGiftV2 {
    #[prost(int64, tag = "1")]
    pub uid: i64,
    #[prost(string, tag = "2")]
    pub uname: String,
    #[prost(message, repeated, tag = "10")]
    pub gift_list: Vec<GiftV2>,
    #[prost(bool, tag = "11")]
    pub switch: bool,
}

#[derive(Clone, PartialEq, prost::Message)]
pub(super) struct GiftV2 {
    #[prost(string, tag = "2")]
    pub gift_name: String,
    #[prost(int64, tag = "3")]
    pub num: i64,
    #[prost(int64, tag = "5")]
    pub price: i64,
    #[prost(string, tag = "8")]
    pub coin_type: String,
}

/// Commands `parse_notification` turns into items; everything else is dropped.
fn handles_command(cmd_base: &str) -> bool {
    matches!(
        cmd_base,
        "DANMU_MSG"
            | "DANMU_MSG_MIRROR"
            | "SEND_GIFT"
            | "SEND_GIFT_V2"
            | "SUPER_CHAT_MESSAGE"
            | "USER_TOAST_MSG_V2"
            | "ROOM_CHANGE"
            | "ROOM_LOCK"
            | "CUT_OFF"
    )
}

/// Append items from a notification (op=5); one can contain a batch of gifts.
///
/// Messages keep the time they arrived. Some also have a time from Bilibili's
/// clock, but chat does not, and mixing the two moves gifts and super chats away
/// from the chat around them when the recording computer's clock is wrong.
pub(super) fn parse_notification(body: &[u8], items: &mut Vec<DanmuItem>) {
    // Bilibili serialises `cmd` as the first key. Most notifications
    // (INTERACT_WORD, ONLINE_RANK_*, WATCHED_CHANGE, STOP_LIVE_ROOM_LIST,
    // ...) are dropped anyway, so when that layout holds and the command
    // is not handled, skip the frame before it becomes a `Value` tree.
    // Any other layout, or a command with escapes, takes the full parse.
    if let Some(rest) = body.strip_prefix(b"{\"cmd\":\"")
        && let Some(end) = rest.iter().position(|&b| b == b'"')
        && let Ok(cmd) = std::str::from_utf8(&rest[..end])
        && !cmd.contains('\\')
    {
        let cmd_base = cmd.split(':').next().unwrap_or(cmd);
        if !handles_command(cmd_base) {
            return;
        }
        if matches!(cmd_base, "SEND_GIFT" | "SEND_GIFT_V2")
            && let Ok(notification) = serde_json::from_slice::<GiftNotification<'_>>(body)
            && notification.cmd.split(':').next() == Some(cmd_base)
        {
            parse_gifts(&notification.data.pb, items);
            return;
        }
        // Duplicate fields or an unexpected envelope use Value's existing
        // semantics below, including keeping the last duplicate field.
    }

    let Ok(json) = serde_json::from_slice::<Value>(body) else {
        return;
    };
    let Some(cmd) = json.get("cmd").and_then(Value::as_str) else {
        return;
    };

    // Handle DANMU_MSG variants (e.g., "DANMU_MSG:4:0:2:2:2:0")
    let cmd_base = cmd.split(':').next().unwrap_or(cmd);

    let item = match cmd_base {
        "DANMU_MSG" | "DANMU_MSG_MIRROR" => parse_danmu_msg(&json).map(DanmuItem::Message),
        // Either command can carry the gifts as protobuf or as JSON.
        "SEND_GIFT" | "SEND_GIFT_V2" => {
            if let Some(pb) = json.pointer("/data/pb").and_then(Value::as_str) {
                parse_gifts(pb, items);
                return;
            }
            parse_gift(&json).map(DanmuItem::Message)
        }
        "SUPER_CHAT_MESSAGE" => parse_super_chat(&json).map(DanmuItem::Message),
        "USER_TOAST_MSG_V2" => parse_guard(&json).map(DanmuItem::Message),
        "ROOM_CHANGE" => parse_room_change(&json),
        "ROOM_LOCK" | "CUT_OFF" => parse_stream_closed(cmd_base, &json),
        _ => None,
    };
    items.extend(item);
}

fn parse_gifts(pb: &str, items: &mut Vec<DanmuItem>) {
    let bytes = match STANDARD.decode(pb) {
        Ok(bytes) => bytes,
        Err(error) => {
            debug!(%error, "Invalid SEND_GIFT_V2 base64 payload");
            return;
        }
    };
    let batch = match SendGiftV2::decode(bytes.as_slice()) {
        Ok(batch) => batch,
        Err(error) => {
            debug!(%error, "Invalid SEND_GIFT_V2 protobuf payload");
            return;
        }
    };
    // Disabled batches must not produce gifts, matching the upstream gate.
    // Record sender identity as delivered: anonymous senders can have uid=0.
    if !batch.switch || batch.gift_list.is_empty() {
        return;
    }

    let gift_count = batch.gift_list.len();
    items.reserve(gift_count);
    let mut user_id = batch.uid.to_string();
    let mut username = batch.uname;
    for (index, gift) in batch.gift_list.into_iter().enumerate() {
        let Ok(count) = u32::try_from(gift.num) else {
            debug!("Ignoring SEND_GIFT_V2 gift with invalid count");
            continue;
        };
        let Ok(price) = u64::try_from(gift.price) else {
            debug!("Ignoring SEND_GIFT_V2 gift with invalid price");
            continue;
        };
        let coin = coin(&gift.coin_type);
        let Some(coin) = coin.filter(|_| count > 0 && !gift.gift_name.is_empty()) else {
            debug!("Ignoring SEND_GIFT_V2 gift with invalid name, count or coin type");
            continue;
        };
        let message = DanmuMessage::gift(
            uuid::Uuid::new_v4().to_string(),
            if index + 1 == gift_count {
                std::mem::take(&mut user_id)
            } else {
                user_id.clone()
            },
            if index + 1 == gift_count {
                std::mem::take(&mut username)
            } else {
                username.clone()
            },
            gift.gift_name,
            count,
        )
        .with_gift_value(GiftValue::new(price, coin));
        items.push(DanmuItem::Message(message));
    }
}

fn coin(coin_type: &str) -> Option<Coin> {
    match coin_type {
        "gold" => Some(Coin::BilibiliGold),
        "silver" => Some(Coin::BilibiliSilver),
        _ => None,
    }
}

/// A guard (上舰) purchase, recorded as a gift with a `guard_level`.
///
/// Bilibili announces a purchase in several commands. This is the one its own
/// page uses, and the only one of them to read: `GUARD_BUY` has the list price
/// instead of the price paid. It can arrive twice, the second time with `source`
/// 2 for the animation.
fn parse_guard(json: &Value) -> Option<DanmuMessage> {
    let data = json.get("data")?;
    if data.pointer("/option/source").and_then(Value::as_u64) == Some(2) {
        return None;
    }
    let level = data.pointer("/guard_info/guard_level")?.as_u64()?;
    let name = match level {
        1 => "总督",
        2 => "提督",
        3 => "舰长",
        _ => return None,
    };
    let sender = data.get("sender_uinfo")?;
    let count = data.pointer("/pay_info/num").and_then(Value::as_u64);
    let count = count.and_then(|count| u32::try_from(count).ok());
    let guard = DanmuMessage::gift(
        uuid::Uuid::new_v4().to_string(),
        sender.get("uid")?.as_u64()?.to_string(),
        sender.pointer("/base/name")?.as_str()?,
        name,
        count.unwrap_or(1).max(1),
    )
    .with_metadata("guard_level", serde_json::json!(level));
    let price = data.pointer("/pay_info/price").and_then(Value::as_u64);
    Some(match price {
        Some(price) => guard.with_gift_value(GiftValue::new(price, Coin::BilibiliGold)),
        None => guard,
    })
}

fn parse_stream_closed(cmd: &str, json: &Value) -> Option<DanmuItem> {
    let data = json.get("data");

    let message = data
        .and_then(|d| {
            d.get("message")
                .or_else(|| d.get("msg"))
                .or_else(|| d.get("reason"))
                .or_else(|| d.get("text"))
        })
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| Some(cmd.to_string()));

    Some(DanmuItem::Control(DanmuControlEvent::StreamClosed {
        message,
        action: None,
    }))
}

fn parse_room_change(json: &Value) -> Option<DanmuItem> {
    let data = json.get("data")?;

    let title = data
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let category = data
        .get("area_name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let parent_category = data
        .get("parent_area_name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());

    Some(DanmuItem::Control(DanmuControlEvent::RoomInfoChanged {
        title,
        category,
        parent_category,
    }))
}

pub(super) fn parse_danmu_msg(json: &Value) -> Option<DanmuMessage> {
    let info = json.get("info")?.as_array()?;

    // info[1] = content
    let content = info.get(1)?.as_str()?.to_string();

    // info[2][0] = uid, info[2][1] = name
    let user_info = info.get(2)?.as_array()?;
    let uid = user_info.first()?.as_u64().unwrap_or(0);
    let name = user_info.get(1)?.as_str().unwrap_or("").to_string();

    // info[0][1] = mode, info[0][3] = color, info[0][7] = hash of the uid
    let meta = info.first()?.as_array()?;
    let position = match meta.get(1).and_then(Value::as_u64) {
        Some(4) => ChatPosition::Bottom,
        Some(5) => ChatPosition::Top,
        _ => ChatPosition::Scroll,
    };
    let color = meta
        .get(3)
        .and_then(|v| v.as_u64())
        .map(|c| format!("#{:06X}", c as u32));

    // Check for emoticon in extra field
    let content = if let Some(extra_obj) = meta.get(15)
        && let Some(extra_str) = extra_obj.get("extra").and_then(|v| v.as_str())
        && let Ok(extra) = serde_json::from_str::<Value>(extra_str)
        && let Some(emoticon) = extra.get("emoticon_unique").and_then(|v| v.as_str())
        && !emoticon.is_empty()
    {
        format!("[表情:{}]", emoticon)
    } else {
        content
    };

    // Without an account, Bilibili sends some senders with uid 0 and a masked
    // name. Their hash still tells them apart.
    let hash = meta.get(7).and_then(Value::as_str);
    let hidden_sender = hash
        .map(|hash| hash.trim_start_matches('0'))
        .filter(|hash| uid == 0 && !hash.is_empty());

    let mut danmu = DanmuMessage::chat(
        uuid::Uuid::new_v4().to_string(),
        hidden_sender.map_or_else(|| uid.to_string(), ToString::to_string),
        name,
        content,
    )
    .with_position(position);
    if let Some(hash) = hidden_sender {
        danmu = danmu.with_metadata("user_hash", serde_json::json!(hash));
    }

    if let Some(c) = color {
        danmu = danmu.with_color(c);
    }

    Some(danmu)
}

fn parse_gift(json: &Value) -> Option<DanmuMessage> {
    let data = json.get("data")?;

    let name = data.get("uname")?.as_str()?.to_string();
    let uid = data.get("uid")?.as_u64()?;
    let gift_name = data.get("giftName")?.as_str()?.to_string();
    let num = data.get("num").and_then(|v| v.as_u64()).unwrap_or(1) as u32;

    let price = data
        .get("price")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)));
    let coin = data.get("coin_type").and_then(Value::as_str).and_then(coin);

    let mut msg = DanmuMessage::gift(
        uuid::Uuid::new_v4().to_string(),
        uid.to_string(),
        name,
        gift_name,
        num,
    );
    if let (Some(price), Some(coin)) = (price, coin) {
        msg = msg.with_gift_value(GiftValue::new(price, coin));
    }

    Some(msg)
}

fn parse_super_chat(json: &Value) -> Option<DanmuMessage> {
    let data = json.get("data")?;

    let user_info = data.get("user_info")?;
    let name = user_info.get("uname")?.as_str()?.to_string();
    let uid = data.get("uid")?.as_u64()?;
    let content = data.get("message")?.as_str()?.to_string();
    let price = data
        .get("price")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .unwrap_or(0);

    let keep_time = data
        .get("time")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)))
        .unwrap_or(0);

    Some(
        DanmuMessage::super_chat(
            uuid::Uuid::new_v4().to_string(),
            uid.to_string(),
            name,
            content,
            price,
        )
        .with_super_chat_keep_time(keep_time)
        // Bilibili sells 1000 gold for a yuan, the unit of `price`.
        .with_gift_value(GiftValue::new(
            price.saturating_mul(1000),
            Coin::BilibiliGold,
        )),
    )
}
