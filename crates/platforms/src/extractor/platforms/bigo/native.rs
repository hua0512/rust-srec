//! BIGO's native app protocol.
//!
//! - [`ticket`] asks the website for the identity a native login uses, as a
//!   guest or as a signed-in account.
//! - [`linkd`] signs in to Linkd, BIGO's app service, and looks up a room's
//!   media servers.
//! - [`listener`] keeps a signed-in Linkd connection open for live
//!   notifications.
//! - [`stream`] records a room from its media servers as FLV.

use std::io;
use std::sync::Arc;

use async_trait::async_trait;
use thiserror::Error;
use tracing::debug;

use crate::danmaku::DanmuProxy;
use crate::danmaku::error::DanmakuError;
use crate::danmaku::proxy::{self, BoxedTransport};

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
    /// Prepare-login result 10. BIGO does not document it; it has followed a
    /// change of the client's network or proxy address, and for an account
    /// it may also mean the account is signed in elsewhere.
    #[error(
        "BIGO refused the native login (result 10), which usually follows a change of network or proxy address"
    )]
    IpRestricted,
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
