/// Huya message URI constants for different message types.
pub mod huya_uri {
    /// Chat message (弹幕消息)
    pub const MESSAGE_NOTICE: i64 = 1400;
    /// Gift (礼物)
    pub const SEND_ITEM: i64 = 6501;
}

/// Huya WebSocket command types, numbered as in its `EWebSocketCommandType`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
#[expect(
    dead_code,
    reason = "retained for protocol variants and forward-compatible response handling"
)]
pub enum HuyaWsCmd {
    /// WUP request (client to server)
    WupReq = 3,
    /// WUP response (server to client)
    WupRsp = 4,
    /// One push message (server to client)
    MsgPushReq = 7,

    /// Register group request (client to server)
    RegisterGroupReq = 16,
    /// Register group response (server to client)
    RegisterGroupRsp = 17,

    /// Several push messages (server to client)
    MsgPushReqV2 = 22,
}

/// Huya source type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum HuyaSourceType {
    /// PC web
    PcWeb = 3,
}
