//! BIGO's native app protocol.
//!
//! - [`ticket`] asks the website for the identity a native login uses, as a
//!   guest or as a signed-in account.
//! - [`linkd`] signs in to Linkd, BIGO's app service, and looks up a room's
//!   media servers.
//! - [`listener`] keeps a signed-in Linkd connection open for live
//!   notifications.
//! - [`stream`] records a room from its media servers as FLV.

use std::fmt;
use std::io;
use std::sync::Arc;

use async_trait::async_trait;
use thiserror::Error;
use tracing::debug;

use crate::danmaku::proxy::{self, BoxedTransport};
use crate::danmaku::{DanmakuError, DanmuProxy};

mod depacketize;
mod flv;
pub mod linkd;
pub mod listener;
mod media;
pub mod stream;
pub mod ticket;

/// Looks up a BIGO room's media servers on an existing signed-in Linkd
/// session, such as the live-notification listener.
///
/// Returning `None` means no shared session is connected for `proxy`, so the
/// caller falls back to a fresh guest Linkd login.
#[async_trait]
pub trait RoomLookup: Send + Sync {
    async fn join_channel(
        &self,
        room_id: u64,
        proxy: Option<&DanmuProxy>,
    ) -> Option<Result<linkd::Channel, NativeError>>;
}

/// How native connections reach BIGO, both taken from the platform's proxy
/// route: the HTTP client for ticket requests, the tunnel Linkd's TCP
/// connections go through (`None` connects directly), and an optional shared
/// Linkd session reused for room lookups on the same tunnel.
#[derive(Clone)]
pub struct Route {
    pub client: reqwest::Client,
    pub proxy: Option<DanmuProxy>,
    pub lookup: Option<Arc<dyn RoomLookup>>,
}

impl Route {
    /// A native route without a shared Linkd lookup session.
    pub fn new(client: reqwest::Client, proxy: Option<DanmuProxy>) -> Self {
        Self {
            client,
            proxy,
            lookup: None,
        }
    }

    /// Attaches a shared Linkd lookup session tried before opening a guest
    /// Linkd login.
    pub fn with_lookup(mut self, lookup: Arc<dyn RoomLookup>) -> Self {
        self.lookup = Some(lookup);
        self
    }

    /// A TCP connection to `host:port` through the tunnel.
    async fn open(&self, host: &str, port: u16) -> Result<BoxedTransport, NativeError> {
        proxy::open_transport(host, port, self.proxy.as_ref())
            .await
            .map_err(|error| match error {
                DanmakuError::Io(error) => error.into(),
                error => io::Error::other(error).into(),
            })
    }

    /// Looks up `room_id` on the attached shared Linkd session, if one is
    /// connected for this route's tunnel.
    pub(crate) async fn join_channel_shared(
        &self,
        room_id: u64,
    ) -> Option<Result<linkd::Channel, NativeError>> {
        self.lookup
            .as_ref()?
            .join_channel(room_id, self.proxy.as_ref())
            .await
    }

    /// Looks up `room_id` with a fresh guest ticket and Linkd connection.
    pub(crate) async fn join_channel_guest(
        &self,
        room_id: u64,
    ) -> Result<linkd::Channel, NativeError> {
        let ticket = ticket::guest(self).await?;
        linkd::Linkd::connect(self, &ticket)
            .await?
            .join_channel(room_id)
            .await
    }

    /// Looks up `room_id`'s media servers, preferring a connected shared Linkd
    /// session before opening a fresh guest Linkd login.
    pub(crate) async fn join_channel(&self, room_id: u64) -> Result<linkd::Channel, NativeError> {
        if let Some(result) = self.join_channel_shared(room_id).await {
            match result {
                Ok(channel) => return Ok(channel),
                // Definitive room or protocol answers from a live Linkd
                // session do not improve by opening a second guest login.
                Err(
                    error @ (NativeError::RoomEnded
                    | NativeError::Rejected { .. }
                    | NativeError::Protocol(_)),
                ) => return Err(error),
                Err(error) => {
                    debug!(
                        room_id,
                        %error,
                        "shared Linkd room lookup failed; falling back to guest login"
                    );
                }
            }
        }
        self.join_channel_guest(room_id).await
    }
}

/// Account or app restriction reported by `PCS_PrepareLoginLinkdRes` (`512535`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginRestriction {
    /// Result `530` (`LINKD_ADDR_REQ_FAIL_APP_BLACKLIST`).
    AppBlacklist,
    /// Result `531` (`LINKD_ADDR_REQ_FAIL_USER_BLACKLIST`).
    UserBlacklist,
    /// Result `532` (`LINKD_LOGIN_FAIL_USER_WHITELIST`).
    UserWhitelist,
    /// Result `533` (`LINKD_LOGIN_FAIL_EXCEED_USER_LIMITS`).
    ExceedUserLimits,
}

impl LoginRestriction {
    /// Raw prepare-login result code returned by Linkd.
    pub const fn code(self) -> i32 {
        match self {
            Self::AppBlacklist => 530,
            Self::UserBlacklist => 531,
            Self::UserWhitelist => 532,
            Self::ExceedUserLimits => 533,
        }
    }
}

impl fmt::Display for LoginRestriction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AppBlacklist => write!(f, "app blacklisted (result 530)"),
            Self::UserBlacklist => write!(f, "account blacklisted (result 531)"),
            Self::UserWhitelist => write!(f, "account not on whitelist (result 532)"),
            Self::ExceedUserLimits => write!(f, "user limit exceeded (result 533)"),
        }
    }
}

/// Kick cause carried by `PCS_GlobalKick` (`34839`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalKickCause {
    /// Cause `1` (`KICK_CAUSE_OTHER_LOGIN`): signed in on another client.
    OtherLogin,
    /// Cause `2` (`KICK_CAUSE_BLACKLIST`): account blacklisted.
    Blacklist,
    /// Cause `3` (`KICK_CAUSE_COOKIE_EXPIRE`): Linkd session cookie expired.
    CookieExpired,
    /// Cause `4` (`KICK_CAUSE_FREEZE_USER_KICK`): user frozen.
    UserFrozen,
    /// Cause `5` (`KICK_CAUSE_FREEZE_ACCOUNT_KICK`): account frozen.
    AccountFrozen,
    /// Cause `6` (`KICK_CAUSE_LOW_LEVEL_LOGIN`): displaced by another login tier.
    LowLevelLogin,
    /// Cause `7` (`KICK_CAUSE_WEB_LOGIN`): displaced by a web login.
    WebLogin,
    /// Cause `11` (`KICK_CAUSE_DELETE_ACCOUNT` / `KICK_CAUSE_UUID_CONFLICT`).
    AccountDeletedOrConflict,
    /// Cause `13` (`KICK_CAUSE_ACCOUNT_HACKED`): security kick.
    AccountHacked,
    /// Any other undocumented kick cause code.
    Other(i16),
}

impl GlobalKickCause {
    pub const fn from_code(code: i16) -> Self {
        match code {
            1 => Self::OtherLogin,
            2 => Self::Blacklist,
            3 => Self::CookieExpired,
            4 => Self::UserFrozen,
            5 => Self::AccountFrozen,
            6 => Self::LowLevelLogin,
            7 => Self::WebLogin,
            11 => Self::AccountDeletedOrConflict,
            13 => Self::AccountHacked,
            other => Self::Other(other),
        }
    }

    pub const fn code(self) -> i16 {
        match self {
            Self::OtherLogin => 1,
            Self::Blacklist => 2,
            Self::CookieExpired => 3,
            Self::UserFrozen => 4,
            Self::AccountFrozen => 5,
            Self::LowLevelLogin => 6,
            Self::WebLogin => 7,
            Self::AccountDeletedOrConflict => 11,
            Self::AccountHacked => 13,
            Self::Other(code) => code,
        }
    }
}

impl fmt::Display for GlobalKickCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OtherLogin => write!(f, "signed in elsewhere (cause 1)"),
            Self::Blacklist => write!(f, "account blacklisted (cause 2)"),
            Self::CookieExpired => write!(f, "session cookie expired (cause 3)"),
            Self::UserFrozen => write!(f, "user frozen (cause 4)"),
            Self::AccountFrozen => write!(f, "account frozen (cause 5)"),
            Self::LowLevelLogin => write!(f, "low-level login conflict (cause 6)"),
            Self::WebLogin => write!(f, "signed in on web (cause 7)"),
            Self::AccountDeletedOrConflict => {
                write!(f, "account deleted or device conflict (cause 11)")
            }
            Self::AccountHacked => write!(f, "account flagged as compromised (cause 13)"),
            Self::Other(code) => write!(f, "kick cause {code}"),
        }
    }
}

/// Server-initiated disconnect pushed over Linkd.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkdKick {
    /// `PCS_ImKick` (`1047`): server requested closing and reconnecting Linkd.
    Im { cause: i16 },
    /// `PCS_GlobalKick` (`34839`): server kicked the account session.
    Global { cause: GlobalKickCause },
}

impl fmt::Display for LinkdKick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Im { cause } => write!(f, "IM kick (cause {cause})"),
            Self::Global { cause } => write!(f, "global kick: {cause}"),
        }
    }
}

/// Why a native request failed.
#[derive(Debug, Error)]
pub enum NativeError {
    #[error("ticket request failed: {0}")]
    Http(#[from] reqwest::Error),
    /// BIGO's website refused the ticket request, with 403, 412 or 429. It
    /// answers 412 for a while after about 30 requests within half a minute
    /// from one address.
    #[error("BIGO refused the ticket request ({0})")]
    TicketRefused(reqwest::StatusCode),
    #[error("the BIGO account is signed out")]
    SignedOut,
    /// Prepare-login result 10 (`LINKD_LOGIN_FAIL_SPECIAL_IP_BLACKLIST`). It
    /// frequently follows a change of network or proxy address, and for an
    /// account it may also occur alongside another active session.
    #[error(
        "BIGO refused the native login (result 10, IP blacklist), which usually follows a change of network or proxy address"
    )]
    IpRestricted,
    /// Prepare-login result `527` (`INVALID_COOKIE`) or `528`
    /// (`USER_AUTH_FAIL`), indicating Linkd rejected the session credentials.
    #[error("BIGO rejected native login credentials (prepare-login result {result})")]
    AuthRejected { result: i32 },
    /// Prepare-login account/app restriction (`530`, `531`, `532`, `533`).
    #[error("BIGO restricted the native login: {0}")]
    LoginRestricted(LoginRestriction),
    /// Linkd pushed `PCS_ImKick` (`1047`) or `PCS_GlobalKick` (`34839`).
    #[error("BIGO disconnected the Linkd session: {0}")]
    Kicked(LinkdKick),
    /// Linkd pushed `PCS_LinkdPressureNotice` (`36761`) with load-shedding
    /// `level` 2 or 3, asking the client to reconnect to another Linkd node.
    #[error("BIGO Linkd server requested load shedding (pressure level {level})")]
    LinkdOverloaded { level: u8 },
    #[error("BIGO rejected the {request} (result {result})")]
    Rejected { request: &'static str, result: i32 },
    #[error("the room has ended")]
    RoomEnded,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("timed out waiting for {0}")]
    Timeout(&'static str),
    #[error("unexpected answer from BIGO: {0}")]
    Protocol(String),
    #[error("unsupported stream: {0}")]
    Unsupported(&'static str),
}

impl From<bytes::TryGetError> for NativeError {
    fn from(error: bytes::TryGetError) -> Self {
        Self::Protocol(format!(
            "truncated message: needed {} more bytes, {} left",
            error.requested, error.available
        ))
    }
}
