//! BIGO's native app protocol.
//!
//! - [`ticket`] asks the website for the identity a native login uses, as a
//!   guest or as a signed-in account.
//! - [`linkd`] signs in to Linkd, BIGO's app service, and looks up a room's
//!   media servers.
//! - [`listener`] keeps a signed-in Linkd connection open for live
//!   notifications.
//! - [`stream`] records a room from its media servers as FLV.

use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use parking_lot::Mutex;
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

    /// The signed-in BIGO uid of the shared session for `proxy`, if one is
    /// connected. Video recording skips shared sessions whose `uid % 10 < 5`
    /// because BIGO locks those uids to 720p.
    fn session_uid(&self, _proxy: Option<&DanmuProxy>) -> Option<u32> {
        None
    }
}

/// How long a route reuses a guest/visitor ticket in BIGO's 1080p bucket
/// (`uid % 10 >= 5`) before drawing a new one.
const VIDEO_GUEST_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_VIDEO_GUEST_ROUTES: usize = 64;

#[derive(Default)]
struct VideoGuestSlot {
    ticket: Option<(ticket::Ticket, Instant)>,
}

type VideoGuestRoutes = VecDeque<(Option<DanmuProxy>, Arc<tokio::sync::Mutex<VideoGuestSlot>>)>;
static VIDEO_GUEST_ROUTES: Mutex<VideoGuestRoutes> = Mutex::new(VecDeque::new());

/// Whether Linkd refused the ticket's identity, rather than failing because of
/// the node or a single room.
fn refuses_identity(error: &NativeError) -> bool {
    matches!(
        error,
        NativeError::AuthRejected { .. }
            | NativeError::IpRestricted
            | NativeError::LoginRestricted(_)
            | NativeError::Kicked(_)
            | NativeError::Rejected {
                request: "prepare-login",
                ..
            }
    )
}

fn video_guest_slot(route: &Route) -> Arc<tokio::sync::Mutex<VideoGuestSlot>> {
    let mut routes = VIDEO_GUEST_ROUTES.lock();
    if let Some(index) = routes.iter().position(|(proxy, _)| *proxy == route.proxy)
        && let Some(entry) = routes.remove(index)
    {
        let slot = entry.1.clone();
        routes.push_back(entry);
        return slot;
    }
    if routes.len() >= MAX_VIDEO_GUEST_ROUTES
        && let Some(index) = routes
            .iter()
            .position(|(_, slot)| Arc::strong_count(slot) == 1)
    {
        routes.remove(index);
    }
    let slot = Arc::new(tokio::sync::Mutex::new(VideoGuestSlot::default()));
    routes.push_back((route.proxy.clone(), slot.clone()));
    slot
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

    /// Looks up `room_id` with a guest Linkd connection, falling back to LBS
    /// visitor activation if `ta.bigo.tv` refuses Web guest ticket requests.
    pub(crate) async fn join_channel_guest(
        &self,
        room_id: u64,
    ) -> Result<linkd::Channel, NativeError> {
        linkd::Linkd::connect_guest(self)
            .await?
            .join_channel(room_id)
            .await
    }

    /// Looks up `room_id` with a cached guest or LBS visitor ticket whose
    /// `uid % 10 >= 5` so BIGO's video servers deliver `1080p` when available.
    /// Holds a per-tunnel lock across ticket draws, LBS discovery, and the
    /// Linkd room lookup so simultaneous recording starts do not displace each
    /// other's Linkd login.
    async fn join_channel_guest_1080p(&self, room_id: u64) -> Result<linkd::Channel, NativeError> {
        let slot = video_guest_slot(self);
        self.join_channel_guest_1080p_in_slot(
            &slot,
            room_id,
            |ticket| async move {
                match linkd::Linkd::connect(self, &ticket).await {
                    Ok(linkd) => linkd.join_channel(room_id).await,
                    Err(error) => Err(error),
                }
            },
            || async {
                match ticket::guest_1080p(self).await {
                    Ok(ticket) => Ok(ticket),
                    Err(NativeError::TicketRefused(status)) => {
                        debug!(
                            %status,
                            "BIGO web guest ticket refused; falling back to 1080p LBS visitor"
                        );
                        linkd::Linkd::visitor_ticket_1080p(self).await
                    }
                    Err(error) => Err(error),
                }
            },
            |uid| async move { linkd::Linkd::invalidate_visitor(self, uid).await },
        )
        .await
    }

    async fn join_channel_guest_1080p_in_slot<FL, FT, FI>(
        &self,
        slot: &tokio::sync::Mutex<VideoGuestSlot>,
        room_id: u64,
        mut connect_and_join: impl FnMut(ticket::Ticket) -> FL,
        mut draw_ticket: impl FnMut() -> FT,
        mut invalidate_visitor: impl FnMut(u32) -> FI,
    ) -> Result<linkd::Channel, NativeError>
    where
        FL: Future<Output = Result<linkd::Channel, NativeError>>,
        FT: Future<Output = Result<ticket::Ticket, NativeError>>,
        FI: Future<Output = ()>,
    {
        let mut guard = slot.lock().await;
        if let Some((cached, expires)) = guard.ticket.take()
            && expires > Instant::now()
        {
            match connect_and_join(cached.clone()).await {
                Ok(channel) => {
                    guard.ticket = Some((cached, expires));
                    return Ok(channel);
                }
                Err(NativeError::RoomEnded) => {
                    // RoomEnded confirms the ticket itself is still valid.
                    guard.ticket = Some((cached, expires));
                    return Err(NativeError::RoomEnded);
                }
                Err(error @ (NativeError::Io(_) | NativeError::Timeout(_))) => {
                    return Err(error);
                }
                Err(error) => {
                    debug!(
                        room_id,
                        %error,
                        "cached BIGO video ticket refused or interrupted; requesting another"
                    );
                    if cached.kind == ticket::TicketKind::LbsVisitor && refuses_identity(&error) {
                        invalidate_visitor(cached.uid()).await;
                    }
                }
            }
        }

        let ticket = draw_ticket().await?;
        let (ticket, channel) = match connect_and_join(ticket.clone()).await {
            Ok(channel) => (ticket, channel),
            Err(error)
                if ticket.kind == ticket::TicketKind::LbsVisitor && refuses_identity(&error) =>
            {
                invalidate_visitor(ticket.uid()).await;
                // A visitor activated moments ago is not replaced yet; preserve
                // the real refusal rather than turning it into a backoff timeout.
                let Ok(fresh) = draw_ticket().await else {
                    return Err(error);
                };
                let channel = connect_and_join(fresh.clone()).await?;
                (fresh, channel)
            }
            Err(error) => return Err(error),
        };
        if ticket.is_1080p_bucket() {
            guard.ticket = Some((ticket, Instant::now() + VIDEO_GUEST_TTL));
        }
        Ok(channel)
    }

    /// Looks up `room_id`'s media servers for video recording. Reuses the
    /// attached shared Linkd session only when its `uid` falls in BIGO's 1080p
    /// bucket (`uid % 10 >= 5`); otherwise uses a cached `uid % 10 >= 5` guest
    /// lookup so a listener account ending in `0..=4` never locks recordings
    /// to 720p, falling back to the shared session if the guest lookup fails.
    pub(crate) async fn join_channel_for_video(
        &self,
        room_id: u64,
    ) -> Result<linkd::Channel, NativeError> {
        self.join_channel_for_video_with(room_id, || self.join_channel_guest_1080p(room_id))
            .await
    }

    async fn join_channel_for_video_with<F>(
        &self,
        room_id: u64,
        guest_1080p: impl FnOnce() -> F,
    ) -> Result<linkd::Channel, NativeError>
    where
        F: Future<Output = Result<linkd::Channel, NativeError>>,
    {
        let shared_uid = self
            .lookup
            .as_ref()
            .and_then(|lookup| lookup.session_uid(self.proxy.as_ref()));
        if let Some(uid) = shared_uid
            && !ticket::is_1080p_bucket(uid)
        {
            debug!(
                room_id,
                uid,
                uid_mod10 = uid % 10,
                "shared Linkd account uid is in 720p bucket; using 1080p guest lookup for video"
            );
            return match guest_1080p().await {
                Err(error) if !matches!(error, NativeError::RoomEnded) => {
                    debug!(
                        room_id,
                        %error,
                        "1080p guest lookup failed; falling back to shared Linkd session"
                    );
                    self.join_channel_shared(room_id)
                        .await
                        .unwrap_or(Err(error))
                }
                result => result,
            };
        }

        let mut low_bucket_fallback: Option<linkd::Channel> = None;
        if let Some(result) = self.join_channel_shared(room_id).await {
            match result {
                Ok(channel) if ticket::is_1080p_bucket(channel.source) => return Ok(channel),
                Ok(channel) => {
                    debug!(
                        room_id,
                        uid = channel.source,
                        uid_mod10 = channel.source % 10,
                        "shared Linkd lookup returned 720p-bucket source; trying 1080p guest lookup"
                    );
                    low_bucket_fallback = Some(channel);
                }
                Err(
                    error @ (NativeError::RoomEnded
                    | NativeError::Rejected { .. }
                    | NativeError::Protocol(_)),
                ) => return Err(error),
                Err(error) => {
                    debug!(
                        room_id,
                        %error,
                        "shared Linkd room lookup failed; falling back to 1080p guest login"
                    );
                }
            }
        }
        match guest_1080p().await {
            Ok(channel) => Ok(channel),
            Err(error) => match low_bucket_fallback {
                Some(channel) => {
                    debug!(
                        room_id,
                        %error,
                        "1080p guest lookup failed; keeping shared Linkd channel"
                    );
                    Ok(channel)
                }
                None => Err(error),
            },
        }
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use bytes::Bytes;

    use super::*;

    struct StubLookup {
        uid: Option<u32>,
        source: u32,
        calls: AtomicUsize,
    }

    #[async_trait]
    impl RoomLookup for StubLookup {
        async fn join_channel(
            &self,
            room_id: u64,
            _proxy: Option<&DanmuProxy>,
        ) -> Option<Result<linkd::Channel, NativeError>> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Some(Ok(dummy_channel(self.source, room_id as u32)))
        }

        fn session_uid(&self, _proxy: Option<&DanmuProxy>) -> Option<u32> {
            self.uid
        }
    }

    fn dummy_channel(source: u32, sid: u32) -> linkd::Channel {
        linkd::Channel {
            source,
            sid,
            media_ticket: Bytes::from_static(b"ticket"),
            timestamp: 1,
            audio_servers: Vec::new(),
            video_servers: Vec::new(),
            flags: None,
            hls_url: None,
        }
    }

    #[tokio::test]
    async fn join_channel_for_video_skips_low_bucket_shared_session_and_reuses_high_bucket() {
        let low = Arc::new(StubLookup {
            uid: Some(100_003),
            source: 100_003,
            calls: AtomicUsize::new(0),
        });
        let route = Route::new(reqwest::Client::new(), None).with_lookup(low.clone());
        let channel = route
            .join_channel_for_video_with(99, || async { Ok(dummy_channel(200_007, 99)) })
            .await
            .unwrap();
        assert_eq!(channel.source, 200_007);
        assert_eq!(low.calls.load(Ordering::Relaxed), 0);

        // When the 1080p guest lookup fails for a 0..=4 shared account, fall back
        // to the connected shared session so the room can still record at 720p.
        let channel = route
            .join_channel_for_video_with(99, || async { Err(NativeError::IpRestricted) })
            .await
            .unwrap();
        assert_eq!(channel.source, 100_003);
        assert_eq!(low.calls.load(Ordering::Relaxed), 1);

        // Definitive RoomEnded does not retry on the shared session.
        let err = route
            .join_channel_for_video_with(99, || async { Err(NativeError::RoomEnded) })
            .await
            .unwrap_err();
        assert!(matches!(err, NativeError::RoomEnded));
        assert_eq!(low.calls.load(Ordering::Relaxed), 1);

        let high = Arc::new(StubLookup {
            uid: Some(100_008),
            source: 100_008,
            calls: AtomicUsize::new(0),
        });
        let route = Route::new(reqwest::Client::new(), None).with_lookup(high.clone());
        let channel = route
            .join_channel_for_video_with(99, || async {
                panic!("high-bucket shared session must be reused")
            })
            .await
            .unwrap();
        assert_eq!(channel.source, 100_008);
        assert_eq!(high.calls.load(Ordering::Relaxed), 1);

        // When RoomLookup does not report session_uid and returns a 0..=4 source,
        // fall back to the shared channel if the 1080p guest lookup fails.
        let unknown = Arc::new(StubLookup {
            uid: None,
            source: 100_002,
            calls: AtomicUsize::new(0),
        });
        let route = Route::new(reqwest::Client::new(), None).with_lookup(unknown.clone());
        let channel = route
            .join_channel_for_video_with(99, || async { Err(NativeError::Timeout("guest")) })
            .await
            .unwrap();
        assert_eq!(channel.source, 100_002);
        assert_eq!(unknown.calls.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn cached_video_ticket_evicts_on_rejection_and_never_caches_low_bucket() {
        let route = Route::new(reqwest::Client::new(), None);
        let slot = tokio::sync::Mutex::new(VideoGuestSlot::default());

        let low_ticket = ticket::Ticket::from_lbs_visitor(
            3_141_783_381,
            "dev".to_owned(),
            vec![1; 104],
            Vec::new(),
        );
        let high_ticket = ticket::Ticket::from_lbs_visitor(
            3_141_783_385,
            "dev".to_owned(),
            vec![2; 104],
            Vec::new(),
        );
        let replacement = ticket::Ticket::from_lbs_visitor(
            3_141_783_387,
            "dev".to_owned(),
            vec![3; 104],
            Vec::new(),
        );

        // A 0..=4 ticket works for one call but is never cached.
        let ch = route
            .join_channel_guest_1080p_in_slot(
                &slot,
                99,
                |t| async move { Ok(dummy_channel(t.uid(), 99)) },
                || {
                    let t = low_ticket.clone();
                    async move { Ok(t) }
                },
                |_| async {},
            )
            .await
            .unwrap();
        assert_eq!(ch.source, low_ticket.uid());
        assert!(slot.lock().await.ticket.is_none());

        // Seed a cached 1080p visitor ticket.
        let ch = route
            .join_channel_guest_1080p_in_slot(
                &slot,
                99,
                |t| async move { Ok(dummy_channel(t.uid(), 99)) },
                || {
                    let t = high_ticket.clone();
                    async move { Ok(t) }
                },
                |_| async {},
            )
            .await
            .unwrap();
        assert_eq!(ch.source, high_ticket.uid());
        assert!(slot.lock().await.ticket.is_some());

        // If the cached ticket later gets 421, it is evicted, invalidated, and replaced immediately.
        let invalidated = Arc::new(Mutex::new(Vec::new()));
        let high_uid = high_ticket.uid();
        let replacement_uid = replacement.uid();
        let ch = route
            .join_channel_guest_1080p_in_slot(
                &slot,
                99,
                |t| async move {
                    if t.uid() == high_uid {
                        Err(NativeError::Rejected {
                            request: "prepare-login",
                            result: 421,
                        })
                    } else {
                        Ok(dummy_channel(t.uid(), 99))
                    }
                },
                || {
                    let t = replacement.clone();
                    async move { Ok(t) }
                },
                |uid| {
                    let invalidated = invalidated.clone();
                    async move { invalidated.lock().push(uid) }
                },
            )
            .await
            .unwrap();
        assert_eq!(ch.source, replacement_uid);
        assert_eq!(*invalidated.lock(), vec![high_uid]);
        assert_eq!(
            slot.lock().await.ticket.as_ref().map(|(t, _)| t.uid()),
            Some(replacement_uid)
        );

        // A kick on the cached ticket during join_channel also clears and invalidates it.
        let ch = route
            .join_channel_guest_1080p_in_slot(
                &slot,
                99,
                |t| async move {
                    if t.uid() == replacement_uid {
                        Err(NativeError::Kicked(LinkdKick::Im { cause: 12 }))
                    } else {
                        Ok(dummy_channel(t.uid(), 99))
                    }
                },
                || {
                    let t = high_ticket.clone();
                    async move { Ok(t) }
                },
                |uid| {
                    let invalidated = invalidated.clone();
                    async move { invalidated.lock().push(uid) }
                },
            )
            .await
            .unwrap();
        assert_eq!(ch.source, high_uid);
        assert_eq!(*invalidated.lock(), vec![high_uid, replacement_uid]);

        // A single-room rejection clears the video slot without invalidating the LBS visitor.
        let ch = route
            .join_channel_guest_1080p_in_slot(
                &slot,
                99,
                |t| async move {
                    if t.uid() == high_uid {
                        Err(NativeError::Rejected {
                            request: "room lookup",
                            result: 500,
                        })
                    } else {
                        Ok(dummy_channel(t.uid(), 99))
                    }
                },
                || {
                    let t = replacement.clone();
                    async move { Ok(t) }
                },
                |uid| {
                    let invalidated = invalidated.clone();
                    async move { invalidated.lock().push(uid) }
                },
            )
            .await
            .unwrap();
        assert_eq!(ch.source, replacement_uid);
        assert_eq!(*invalidated.lock(), vec![high_uid, replacement_uid]);

        // When a newly drawn LBS visitor is refused and backoff blocks redraw, preserve the refusal.
        let empty_slot = tokio::sync::Mutex::new(VideoGuestSlot::default());
        let draws = AtomicUsize::new(0);
        let err = route
            .join_channel_guest_1080p_in_slot(
                &empty_slot,
                99,
                |_| async { Err(NativeError::IpRestricted) },
                || {
                    let attempt = draws.fetch_add(1, Ordering::Relaxed);
                    let t = high_ticket.clone();
                    async move {
                        if attempt == 0 {
                            Ok(t)
                        } else {
                            Err(NativeError::Timeout("a BIGO LBS server"))
                        }
                    }
                },
                |_| async {},
            )
            .await
            .unwrap_err();
        assert!(matches!(err, NativeError::IpRestricted));
    }
}
