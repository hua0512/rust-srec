/// Huya message URI constants for different message types.
pub mod huya_uri {
    /// Chat message (弹幕消息)
    pub const MESSAGE_NOTICE: i32 = 1400;
}

/// Huya WebSocket command types
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
#[expect(
    dead_code,
    reason = "retained for protocol variants and forward-compatible response handling"
)]
pub enum HuyaWsCmd {
    /// Heartbeat request (client to server)
    HeartbeatReq = 1,
    /// Heartbeat response (server to client)
    HeartbeatRsp = 2,
    /// Register request (client to server)
    RegisterReq = 3,
    /// Register response (server to client)
    RegisterRsp = 4,
    /// Message push request (server to client)
    MsgPushReq = 5,
    /// WUP response (server to client)
    WupRsp = 7,

    /// Register group request (client to server)
    RegisterGroupReq = 16,
    /// Register group response (server to client)
    RegisterGroupRsp = 17,

    /// Push message (danmu, gifts, etc.) (server to client)
    PushMessage = 22,
}

/// Huya source type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum HuyaSourceType {
    /// PC web
    PcWeb = 3,
}
