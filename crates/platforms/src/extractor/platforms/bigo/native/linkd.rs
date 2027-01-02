//! Linkd, BIGO's app service: an encrypted TCP connection the app signs in
//! on. A guest login looks up a room's media servers
//! ([`Linkd::join_channel`]); the listener keeps a signed-in one open.
//!
//! Every frame is `[len u32][uri u32][status u16][body]`, little-endian, with
//! `len` counting the whole frame. A connection starts with a key exchange:
//! the client sends an ephemeral RSA-512 public key, and the server answers
//! with an RC4 session key encrypted to it. Each direction then runs its own
//! RC4 keystream from that key.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use bytes::{Buf, BufMut, Bytes, BytesMut, TryGetError};
use num_bigint::BigUint;
use parking_lot::Mutex;
use rand::RngExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;
use tracing::{debug, warn};
use url::Url;

use super::ticket::{self, Ticket};
use super::{GlobalKickCause, LinkdKick, LoginRestriction, NativeError, Route};
use crate::danmaku::proxy::BoxedTransport;

mod lbs;

type Endpoint = (String, u16);

/// Maximum number of advertised `wssLinkd` endpoints accepted before LBS
/// cached/discovered endpoints.
const MAX_ADVERTISED_ADDRESSES: usize = 4;
/// Bound the whole round, including discovery, regardless of the address count.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Reserve time for discovery and a fresh node if known addresses stall.
const INITIAL_BUDGET: Duration = Duration::from_secs(18);
/// Bound on reaching one address, exchanging keys and signing in.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);
/// Bound on the answer to a room lookup.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

/// A frame's length, uri and status.
const HEADER_LEN: usize = 10;
/// Largest frame accepted; Linkd's frames are a few hundred bytes.
const MAX_FRAME_LEN: usize = 1 << 20;
/// Cap on collection counts parsed from untrusted Linkd suffix fields.
const MAX_COLLECTION_ITEMS: usize = 4096;
/// The status requests carry and successful answers report.
pub(super) const STATUS_OK: u16 = 200;

/// The app id carried by svcapi requests.
pub(super) const APP_ID: i32 = 60;
/// Observed server batch limit for `PCS_QueryUserLiveStatusReq` (`resCode = 101` above this).
pub const MAX_BATCH_STATUS_UIDS: usize = 500;
/// Conservative per-request chunk size for `PCS_PullLiveRoomsViaUsersReq` to
/// stay well within the Linkd frame-length ceiling (100 rooms is around 180 KB).
pub const MAX_ROOM_INFO_UIDS: usize = 100;

const KEY_REQUEST: u32 = 5636;
const KEY_ANSWER: u32 = 5892;
const PREPARE_LOGIN: u32 = 512_279;
const PREPARE_LOGIN_ANSWER: u32 = 512_535;
const LOGIN: u32 = 512_791;
const LOGIN_ANSWER: u32 = 513_047;
/// Server-pushed `PCS_ImKick` requesting the client close and reconnect.
pub(super) const IM_KICK: u32 = 1_047;
/// Server-pushed `PCS_GlobalKick` disconnecting an account session.
pub(super) const GLOBAL_KICK: u32 = 34_839;
/// Server-pushed `PCS_LinkdPressureNotice` asking clients to shed load when
/// `level` is 2 or 3.
pub(super) const PRESSURE_NOTICE: u32 = 36_761;
pub(super) const JOIN_CHANNEL: u32 = 5064;
pub(super) const JOIN_CHANNEL_ANSWER: u32 = 1224;
const QUERY_USER_LIVE_STATUS: u32 = 2_517_641;
const QUERY_USER_LIVE_STATUS_ANSWER: u32 = 2_517_897;
const PULL_LIVE_ROOMS: u32 = 7_305;
const PULL_LIVE_ROOMS_ANSWER: u32 = 7_561;
pub(super) const GET_SHOW_NOTICE_LIST: u32 = 1_008_413;
pub(super) const GET_SHOW_NOTICE_LIST_ANSWER: u32 = 1_008_669;

/// `PCS_PrepareLoginLinkdRes` result codes defined in `LinkdEventListener`.
const IP_RESTRICTED: i32 = 10;
const INVALID_COOKIE: i32 = 527;
const USER_AUTH_FAIL: i32 = 528;
const APP_BLACKLIST: i32 = 530;
const USER_BLACKLIST: i32 = 531;
const USER_WHITELIST: i32 = 532;
const EXCEED_USER_LIMITS: i32 = 533;
/// A node can refuse a valid ticket with 421 while its peers accept it.
const NODE_REFUSED: i32 = 421;
/// Try nodes that refused service or reported pressure after healthy peers.
const PRESSURE_COOLDOWN: Duration = Duration::from_secs(5 * 60);
/// Maximum number of pressured Linkd addresses remembered at once.
const MAX_PRESSURED_ADDRS: usize = 64;

static PRESSURED_ADDRS: LazyLock<Mutex<HashMap<(String, u16), Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// The app state prepare-login reports.
const FOREGROUND: i16 = 0;
/// The `PJoinChannel2` room flag of a room with several hosts.
const MULTI_GUEST: u32 = 4;

const RSA_EXPONENT: u32 = 65_537;
/// Bytes in an RSA-512 modulus, and so in a decrypted block.
const MODULUS_LEN: usize = 64;
const PRIME_LEN: usize = MODULUS_LEN / 2;
const MILLER_RABIN_ROUNDS: usize = 32;
const SMALL_PRIMES: [u32; 15] = [3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53];

/// A signed-in Linkd connection.
pub struct Linkd {
    io: BoxedTransport,
    send: Rc4,
    recv: Rc4,
    /// Decrypted bytes not yet returned as frames.
    input: BytesMut,
    /// Encrypted bytes not yet written.
    output: BytesMut,
    /// The signed-in uid.
    pub(super) uid: u32,
    /// Connected Linkd server address, used to deprioritize nodes that send
    /// `PCS_LinkdPressureNotice` load-shedding notices.
    peer: (String, u16),
}

/// A frame as received.
pub(in super::super) struct Frame {
    pub(in super::super) uri: u32,
    /// [`STATUS_OK`] unless the request it answers failed.
    pub(in super::super) status: u16,
    pub(in super::super) body: Bytes,
}

impl Linkd {
    /// Tries the ticket and cached LBS addresses in health order. Discovers
    /// fresh nodes via LBS once on exhaustion while keeping the same ticket.
    pub async fn connect(route: &Route, ticket: &Ticket) -> Result<Self, NativeError> {
        let cache = lbs::for_route(route);
        let cached = cache.as_ref().map(|slot| slot.cached()).unwrap_or_default();
        let candidates = linkd_candidates(&ticket.addresses, cached);
        Self::connect_candidates(route, ticket, candidates, async {
            match cache {
                Some(slot) => slot.refresh(route).await,
                None => Vec::new(),
            }
        })
        .await
    }

    /// Signs in as a guest, trying the website's `getWebSocketLink` ticket
    /// first and falling back to an LBS visitor identity (`1100801`/`1101057`)
    /// when `ta.bigo.tv` refuses ticket requests (HTTP 403/412/429).
    pub(in super::super) async fn connect_guest(route: &Route) -> Result<Self, NativeError> {
        Self::connect_guest_with(
            ticket::guest(route).await,
            |ticket| async move { Self::connect(route, &ticket).await },
            || Self::connect_visitor(route),
        )
        .await
    }

    async fn connect_guest_with<FC, FV>(
        web_ticket: Result<Ticket, NativeError>,
        connect: impl FnOnce(Ticket) -> FC,
        connect_visitor: impl FnOnce() -> FV,
    ) -> Result<Self, NativeError>
    where
        FC: Future<Output = Result<Self, NativeError>>,
        FV: Future<Output = Result<Self, NativeError>>,
    {
        match web_ticket {
            Ok(ticket) => connect(ticket).await,
            Err(NativeError::TicketRefused(status)) => {
                debug!(
                    %status,
                    "BIGO web guest ticket refused; falling back to LBS visitor"
                );
                match connect_visitor().await {
                    Ok(linkd) => Ok(linkd),
                    Err(error @ (NativeError::IpRestricted | NativeError::LoginRestricted(_))) => {
                        Err(error)
                    }
                    Err(error) => {
                        debug!(%error, "LBS visitor fallback failed");
                        Err(NativeError::TicketRefused(status))
                    }
                }
            }
            Err(error) => Err(error),
        }
    }

    async fn connect_visitor(route: &Route) -> Result<Self, NativeError> {
        let visitor = lbs::visitor_ticket(route).await?;
        match Self::connect(route, &visitor).await {
            Ok(linkd) => Ok(linkd),
            Err(
                error @ (NativeError::AuthRejected { .. }
                | NativeError::IpRestricted
                | NativeError::LoginRestricted(_)),
            ) => {
                lbs::invalidate_visitor(route, visitor.uid()).await;
                // A visitor activated moments ago is not replaced yet; preserve
                // the real refusal rather than turning it into a backoff timeout.
                let Ok(fresh) = lbs::visitor_ticket(route).await else {
                    return Err(error);
                };
                Self::connect(route, &fresh).await
            }
            Err(error) => Err(error),
        }
    }

    pub(super) async fn visitor_ticket_1080p(route: &Route) -> Result<Ticket, NativeError> {
        lbs::visitor_ticket_1080p(route).await
    }

    pub(super) async fn invalidate_visitor(route: &Route, uid: u32) {
        lbs::invalidate_visitor(route, uid).await;
    }

    async fn connect_candidates(
        route: &Route,
        ticket: &Ticket,
        mut candidates: Vec<Endpoint>,
        refresh: impl Future<Output = Vec<Endpoint>>,
    ) -> Result<Self, NativeError> {
        let mut tried = HashSet::new();
        let mut restricted = false;
        let result = timeout(CONNECT_TIMEOUT, async {
            let initial_deadline = tokio::time::Instant::now() + INITIAL_BUDGET;
            let mut refresh = Some(refresh);
            let mut last = NativeError::Protocol("no Linkd address available".into());
            loop {
                let mut peers = health_order(candidates).into_iter();
                for peer in peers.by_ref() {
                    if !tried.insert(peer.clone()) {
                        continue;
                    }
                    // A long list of alternatives says nothing about the latency of this tunnel.
                    let budget = if refresh.is_some() {
                        initial_deadline
                            .saturating_duration_since(tokio::time::Instant::now())
                            .min(LOGIN_TIMEOUT)
                    } else {
                        LOGIN_TIMEOUT
                    };
                    let error =
                        match Self::connect_to((&peer.0, peer.1), route, ticket, budget).await {
                            Ok(linkd) => return Ok(linkd),
                            Err(error) => error,
                        };
                    match error {
                        NativeError::IpRestricted => restricted = true,
                        NativeError::Rejected {
                            result: NODE_REFUSED,
                            ..
                        } => {
                            record_pressured_addr(&peer, Instant::now());
                        }
                        NativeError::Io(_)
                        | NativeError::Timeout(_)
                        | NativeError::Protocol(_)
                        | NativeError::LinkdOverloaded { .. } => {}
                        _ => return Err(error),
                    }
                    last = error;
                    if refresh.is_some() && tokio::time::Instant::now() >= initial_deadline {
                        break;
                    }
                }
                if restricted {
                    return Err(NativeError::IpRestricted);
                }
                let Some(discover) = refresh.take() else {
                    return Err(last);
                };
                candidates = discover.await;
                // Keep untried fallbacks if the first round ran out of time.
                candidates.extend(peers);
            }
        })
        .await
        .unwrap_or(Err(NativeError::Timeout("the Linkd connection round")));
        if let Err(ref error) = result {
            warn!(tried = tried.len(), %error, "BIGO Linkd login failed");
        }
        result
    }

    async fn connect_to(
        (host, port): (&str, u16),
        route: &Route,
        ticket: &Ticket,
        budget: Duration,
    ) -> Result<Self, NativeError> {
        let result = timeout(budget, Self::log_in(host, port, route, ticket))
            .await
            .unwrap_or(Err(NativeError::Timeout("the Linkd login")));
        match &result {
            Ok(_) => debug!(host, port, uid = ticket.uid, "signed in to Linkd"),
            Err(error) => debug!(host, port, %error, "Linkd login failed"),
        }
        result
    }

    async fn open(host: &str, port: u16, route: &Route, uid: u32) -> Result<Self, NativeError> {
        let mut io = route.open(host, port).await?;
        let key = exchange_keys(&mut io).await?;
        Ok(Self {
            io,
            send: Rc4::new(&key),
            recv: Rc4::new(&key),
            input: BytesMut::new(),
            output: BytesMut::new(),
            uid,
            peer: (host.to_owned(), port),
        })
    }

    async fn log_in(
        host: &str,
        port: u16,
        route: &Route,
        ticket: &Ticket,
    ) -> Result<Self, NativeError> {
        let mut linkd = Self::open(host, port, route, ticket.uid).await?;
        linkd.queue(PREPARE_LOGIN, &prepare_login_body(ticket));
        let frame = linkd.answer_frame(PREPARE_LOGIN_ANSWER, |_| true).await?;
        if frame.status != STATUS_OK {
            return Err(NativeError::Rejected {
                request: "prepare-login",
                result: i32::from(frame.status),
            });
        }
        let mut answer = &frame.body[..];
        // The uid, then the result.
        answer.try_get_u32_le()?;
        match answer.try_get_i32_le()? {
            200 => {}
            IP_RESTRICTED => return Err(NativeError::IpRestricted),
            result @ (INVALID_COOKIE | USER_AUTH_FAIL) => {
                return Err(NativeError::AuthRejected { result });
            }
            APP_BLACKLIST => {
                return Err(NativeError::LoginRestricted(LoginRestriction::AppBlacklist));
            }
            USER_BLACKLIST => {
                return Err(NativeError::LoginRestricted(
                    LoginRestriction::UserBlacklist,
                ));
            }
            USER_WHITELIST => {
                return Err(NativeError::LoginRestricted(
                    LoginRestriction::UserWhitelist,
                ));
            }
            EXCEED_USER_LIMITS => {
                return Err(NativeError::LoginRestricted(
                    LoginRestriction::ExceedUserLimits,
                ));
            }
            result => {
                return Err(NativeError::Rejected {
                    request: "prepare-login",
                    result,
                });
            }
        }

        let mut body = Vec::new();
        put_blob(&mut body, b"CN");
        linkd.queue(LOGIN, &body);
        let frame = linkd.answer_frame(LOGIN_ANSWER, |_| true).await?;
        if frame.status != STATUS_OK {
            return Err(NativeError::Rejected {
                request: "login",
                result: i32::from(frame.status),
            });
        }
        let mut answer = &frame.body[..];
        match answer.try_get_i32_le()? {
            0 | 200 => Ok(linkd),
            result => Err(NativeError::Rejected {
                request: "login",
                result,
            }),
        }
    }

    /// Looks up a room's media servers, then closes the connection. The
    /// answer's media ticket must be used within a few seconds.
    pub async fn join_channel(mut self, room_id: u64) -> Result<Channel, NativeError> {
        let seq = next_random_seq();
        // The room's session id is the low 32 bits of its id.
        let sid = room_id as u32;
        self.queue(JOIN_CHANNEL, &join_channel_body(seq, self.uid, sid));
        // The answer's seq follows its u16 code.
        let lookup = self.answer_frame(JOIN_CHANNEL_ANSWER, |body| {
            body.get(2..6) == Some(&seq.to_le_bytes()[..])
        });
        let answer = timeout(ANSWER_TIMEOUT, lookup)
            .await
            .map_err(|_| NativeError::Timeout("the room lookup"))??;
        let channel = decode_channel_frame(&answer, sid);
        match &channel {
            Ok(channel) => debug!(room_id, ?channel, "Linkd room lookup answered"),
            Err(error) => debug!(room_id, %error, "Linkd room lookup failed"),
        }
        channel
    }

    /// Queries live status for up to [`MAX_BATCH_STATUS_UIDS`] BIGO numeric
    /// uids via `PCS_QueryUserLiveStatusReq` (`2517641`). Works on both guest
    /// and signed-in Linkd connections.
    pub async fn query_user_live_status(
        &mut self,
        uids: &[u32],
    ) -> Result<BatchLiveStatus, NativeError> {
        if uids.is_empty() {
            return Ok(BatchLiveStatus {
                res_code: 0,
                statuses: HashMap::new(),
            });
        }
        if uids.len() > MAX_BATCH_STATUS_UIDS {
            return Err(NativeError::Protocol(format!(
                "batch live status request of {} uids exceeds limit {MAX_BATCH_STATUS_UIDS}",
                uids.len()
            )));
        }
        let seq = next_random_seq();
        self.queue(
            QUERY_USER_LIVE_STATUS,
            &query_user_live_status_body(seq, uids),
        );
        let lookup = self.answer_frame(QUERY_USER_LIVE_STATUS_ANSWER, |body| {
            body.get(0..4) == Some(&seq.to_le_bytes()[..])
        });
        let answer = timeout(ANSWER_TIMEOUT, lookup)
            .await
            .map_err(|_| NativeError::Timeout("the batch live status query"))??;
        decode_user_live_status_frame(&answer)
    }

    /// Fetches `RoomInfo` metadata for up to [`MAX_ROOM_INFO_UIDS`] live BIGO
    /// numeric uids via `PCS_PullLiveRoomsViaUsersReq` (`7305`). Offline or
    /// filtered uids are omitted from the returned map.
    pub async fn pull_live_rooms(
        &mut self,
        uids: &[u32],
    ) -> Result<HashMap<u32, LiveRoomInfo>, NativeError> {
        if uids.is_empty() {
            return Ok(HashMap::new());
        }
        if uids.len() > MAX_ROOM_INFO_UIDS {
            return Err(NativeError::Protocol(format!(
                "batch room info request of {} uids exceeds limit {MAX_ROOM_INFO_UIDS}",
                uids.len()
            )));
        }
        let seq = next_random_seq();
        self.queue(PULL_LIVE_ROOMS, &pull_live_rooms_body(seq, self.uid, uids));
        let lookup = self.answer_frame(PULL_LIVE_ROOMS_ANSWER, |body| {
            body.get(4..8) == Some(&seq.to_le_bytes()[..])
        });
        let answer = timeout(ANSWER_TIMEOUT, lookup)
            .await
            .map_err(|_| NativeError::Timeout("the batch room info query"))??;
        decode_pull_live_rooms_frame(&answer)
    }

    /// Writes the queued requests, then reads frames until one with `uri`
    /// whose body `matches` arrives, failing immediately on server kick or
    /// load-shedding control frames.
    async fn answer_frame(
        &mut self,
        uri: u32,
        matches: impl Fn(&[u8]) -> bool,
    ) -> Result<Frame, NativeError> {
        self.flush().await?;
        loop {
            let frame = self.read_frame().await?;
            if frame.uri == uri && matches(&frame.body) {
                return Ok(frame);
            }
            if let Some(error) = self.check_control_frame(&frame) {
                return Err(error);
            }
        }
    }

    /// Inspects server-pushed Linkd control frames (`PCS_ImKick`,
    /// `PCS_GlobalKick`, `PCS_LinkdPressureNotice`). Returns `Some(error)`
    /// when the server asks the client to disconnect.
    pub(super) fn check_control_frame(&self, frame: &Frame) -> Option<NativeError> {
        match frame.uri {
            IM_KICK => {
                let cause = decode_im_kick(&frame.body);
                debug!(
                    host = %self.peer.0,
                    port = self.peer.1,
                    cause,
                    "received BIGO PCS_ImKick"
                );
                Some(NativeError::Kicked(LinkdKick::Im { cause }))
            }
            GLOBAL_KICK => {
                let cause = decode_global_kick(&frame.body);
                debug!(
                    host = %self.peer.0,
                    port = self.peer.1,
                    cause = cause.code(),
                    %cause,
                    "received BIGO PCS_GlobalKick"
                );
                Some(NativeError::Kicked(LinkdKick::Global { cause }))
            }
            PRESSURE_NOTICE => {
                let Some((seqid, level)) = decode_pressure_notice(&frame.body) else {
                    debug!(
                        len = frame.body.len(),
                        "ignoring truncated BIGO PCS_LinkdPressureNotice"
                    );
                    return None;
                };
                if matches!(level, 2 | 3) {
                    record_pressured_addr(&self.peer, Instant::now());
                    debug!(
                        host = %self.peer.0,
                        port = self.peer.1,
                        seqid,
                        level,
                        "received BIGO PCS_LinkdPressureNotice requesting disconnect"
                    );
                    Some(NativeError::LinkdOverloaded { level })
                } else {
                    debug!(
                        host = %self.peer.0,
                        port = self.peer.1,
                        seqid,
                        level,
                        "ignoring non-shedding BIGO PCS_LinkdPressureNotice"
                    );
                    None
                }
            }
            _ => None,
        }
    }

    /// Encrypts a frame onto the output; [`flush`](Self::flush) writes it.
    pub(super) fn queue(&mut self, uri: u32, body: &[u8]) {
        let start = self.output.len();
        put_frame(&mut self.output, uri, body);
        self.send.apply(&mut self.output[start..]);
    }

    /// Writes the queued frames. Cancel-safe: what is not yet written stays
    /// queued.
    pub(super) async fn flush(&mut self) -> Result<(), NativeError> {
        while !self.output.is_empty() {
            if self.io.write_buf(&mut self.output).await? == 0 {
                return Err(io::Error::from(io::ErrorKind::WriteZero).into());
            }
        }
        self.io.flush().await?;
        Ok(())
    }

    /// The next frame. Cancel-safe: bytes are decrypted once, as they
    /// arrive, and kept until their frame is complete.
    pub(super) async fn read_frame(&mut self) -> Result<Frame, NativeError> {
        loop {
            if let Some(frame) = self.take_frame()? {
                return Ok(frame);
            }
            let start = self.input.len();
            self.input.reserve(4096);
            if self.io.read_buf(&mut self.input).await? == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Linkd closed the connection",
                )
                .into());
            }
            self.recv.apply(&mut self.input[start..]);
        }
    }

    fn take_frame(&mut self) -> Result<Option<Frame>, NativeError> {
        let Ok(len) = (&self.input[..]).try_get_u32_le() else {
            return Ok(None);
        };
        let len = frame_len(len)?;
        if self.input.len() < len {
            return Ok(None);
        }
        let mut frame = self.input.split_to(len).freeze();
        frame.advance(4);
        let uri = frame.try_get_u32_le()?;
        let status = frame.try_get_u16_le()?;
        Ok(Some(Frame {
            uri,
            status,
            body: frame,
        }))
    }
}

/// A room's media servers and the ticket that admits this login to them.
pub struct Channel {
    /// The viewer's id towards the media servers.
    pub source: u32,
    /// The room's session id: the low 32 bits of its id.
    pub sid: u32,
    /// Admits the viewer to the media servers; accepted only for a few seconds.
    pub media_ticket: Bytes,
    /// Goes to the media servers along with the ticket.
    pub timestamp: u32,
    /// Servers for the audio track (BIGO's "media" servers).
    pub audio_servers: Vec<MediaServer>,
    /// Servers for the video track.
    pub video_servers: Vec<MediaServer>,
    /// The room flags in the answer's optional suffix.
    pub(crate) flags: Option<u32>,
    /// Optional HLS playlist URL advertised in the answer's `extra["hls"]`
    /// map, validated as an HTTP(S) URL.
    pub hls_url: Option<String>,
}

impl Channel {
    /// Whether several hosts share the room.
    pub fn multi_guest(&self) -> bool {
        self.flags.is_some_and(|flags| flags & MULTI_GUEST != 0)
    }
}

impl fmt::Debug for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Channel")
            .field("source", &self.source)
            .field("sid", &self.sid)
            .field("timestamp", &self.timestamp)
            .field("audio_servers", &self.audio_servers)
            .field("video_servers", &self.video_servers)
            .field("flags", &self.flags)
            .field("has_hls", &self.hls_url.is_some())
            .finish_non_exhaustive()
    }
}

/// A media server and its TCP ports.
#[derive(Clone, Debug)]
pub struct MediaServer {
    pub ip: Ipv4Addr,
    pub tcp_ports: Vec<u16>,
}

/// One user's entry in `PCS_QueryUserLiveStatusRes` (`2517897`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserLiveStatus {
    /// Raw status reported by Linkd (`0` = offline, `1` = live).
    pub status: i32,
    /// Optional positive `room_id` attribute when live.
    pub room_id: Option<u64>,
    /// Optional positive `owner_uid` attribute when live.
    pub owner_uid: Option<u32>,
}

impl UserLiveStatus {
    pub fn is_live(&self) -> bool {
        self.status == 1
    }

    pub fn is_offline(&self) -> bool {
        self.status == 0
    }
}

/// Decoded `PCS_QueryUserLiveStatusRes` (`2517897`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchLiveStatus {
    /// `0` on success; `101` when the server rejected an oversized batch.
    pub res_code: i32,
    pub statuses: HashMap<u32, UserLiveStatus>,
}

/// Room metadata from `PCS_PullLiveRoomsViaUsersRes` (`7561`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRoomInfo {
    pub room_id: u64,
    /// Raw `sid` from `RoomInfo` (frequently `0` on `7305`).
    pub sid: u32,
    pub owner_uid: u32,
    pub room_name: String,
    pub user_count: i32,
    pub time_stamp: i32,
    pub is_locked: u8,
    pub public_id: i32,
    pub room_flag: i16,
    pub room_topic: String,
    /// Preferred validated `http(s)` cover URL from `reserve`
    /// (`cover_l`, `cover_m`, `cover_webp`).
    pub cover_url: Option<String>,
}

impl LiveRoomInfo {
    /// Effective 32-bit room session id: raw `sid` when non-zero, otherwise
    /// the low 32 bits of `room_id`.
    pub fn effective_sid(&self) -> u32 {
        if self.sid != 0 {
            self.sid
        } else {
            self.room_id as u32
        }
    }
}

/// One followed streamer's live-notice state from `PCS_GetShowNoticeListRes`
/// (`1008669`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShowNoticeEntry {
    pub uid: u32,
    /// True when `AppUserInfoMap.version == 1`.
    pub enabled: bool,
}

/// One page from `PCS_GetShowNoticeListRes` (`1008669`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShowNoticePage {
    pub next_offset: i64,
    pub limit: i32,
    /// True when the account's global live-notification switch is enabled
    /// (`allBlocked != 0`).
    pub all_enabled: bool,
    pub last_page: bool,
    pub entries: Vec<ShowNoticeEntry>,
}

/// Generates a positive 32-bit sequence id that stays non-negative as Java
/// signed `int`.
fn next_random_seq() -> u32 {
    rand::rng().random_range(1..=i32::MAX as u32)
}

/// Sends the client's key and returns the session key from the server's
/// answer.
async fn exchange_keys(io: &mut BoxedTransport) -> Result<Vec<u8>, NativeError> {
    let key = tokio::task::spawn_blocking(RsaKey::generate)
        .await
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let hello = {
        let mut rng = rand::rng();
        let mut seed = [0u8; 4];
        rng.fill(&mut seed);
        seed[3] = seed[3] & 0x0f | 0x40;
        let mut padding = vec![0u8; rng.random_range(0..4)];
        rng.fill(&mut padding[..]);

        let mut body = Vec::new();
        put_blob(&mut body, &java_bytes(&key.n));
        put_blob(&mut body, &java_bytes(&BigUint::from(RSA_EXPONENT)));
        put_blob(&mut body, &padding);
        let mut hello = seed.to_vec();
        put_frame(&mut hello, KEY_REQUEST, &body);
        Rc4::new(&seed).apply(&mut hello[seed.len()..]);
        hello
    };
    io.write_all(&hello).await?;
    io.flush().await?;

    // The answer is a seed and one frame encrypted with it. Exact reads keep
    // the bytes after it, which use the session key, unread.
    let mut seed = [0u8; 4];
    io.read_exact(&mut seed).await?;
    let mut cipher = Rc4::new(&seed);
    let mut len = [0u8; 4];
    io.read_exact(&mut len).await?;
    cipher.apply(&mut len);
    // The rest of the frame, after its length.
    let mut frame = vec![0u8; frame_len(u32::from_le_bytes(len))? - len.len()];
    io.read_exact(&mut frame).await?;
    cipher.apply(&mut frame);

    let mut frame = &frame[..];
    let uri = frame.try_get_u32_le()?;
    let status = frame.try_get_u16_le()?;
    if uri != KEY_ANSWER || status != STATUS_OK {
        return Err(NativeError::Protocol(format!(
            "key exchange answered uri {uri} status {status}"
        )));
    }
    key.decrypt(get_blob(&mut frame)?)
}

pub(super) fn frame_len(len: u32) -> Result<usize, NativeError> {
    let len = len as usize;
    if (HEADER_LEN..=MAX_FRAME_LEN).contains(&len) {
        Ok(len)
    } else {
        Err(NativeError::Protocol(format!("frame length {len}")))
    }
}

fn prepare_login_body(ticket: &Ticket) -> Vec<u8> {
    let mut body = Vec::with_capacity(160);
    body.put_u32_le(ticket.uid);
    put_blob(&mut body, &ticket.token);
    put_blob(&mut body, ticket.kind.secret());
    put_blob(&mut body, ticket.user_name.as_bytes());
    put_blob(&mut body, ticket.device_id.as_bytes());
    body.put_i32_le(0);
    body.put_i16_le(FOREGROUND);
    body.put_i16_le(0);
    body.put_i32_le(0);
    body.put_i8(0);
    body.put_i32_le(0);
    body.put_i16_le(0);
    body.put_i8(0);
    body.put_i16_le(0);
    body.put_i8(ticket.kind.client_type());
    body.put_i16_le(0);
    body.put_i32_le(0);
    body.put_i16_le(0);
    body.put_i32_le(0);
    for value in ["", "", "CN", ""] {
        put_blob(&mut body, value.as_bytes());
    }
    body.put_u32_le(0);
    // An empty map.
    body.put_u32_le(0);
    body
}

/// `PJoinChannel2`. Besides the seq, viewer and room, it carries fixed
/// values as the app sends them.
pub(super) fn join_channel_body(seq: u32, viewer: u32, sid: u32) -> Vec<u8> {
    let mut body = Vec::with_capacity(31);
    body.put_u32_le(seq);
    body.put_u32_le(viewer);
    body.put_u32_le(sid);
    body.put_u16_le(4283);
    body.put_bytes(0, 4);
    body.put_u8(1);
    body.put_u32_le(60);
    body.put_bytes(0, 4);
    body.put_u32_le(10);
    body
}

pub(super) fn decode_channel_frame(
    frame: &Frame,
    expected_sid: u32,
) -> Result<Channel, NativeError> {
    if frame.status != STATUS_OK {
        return Err(NativeError::Rejected {
            request: "room lookup",
            result: i32::from(frame.status),
        });
    }
    let channel = decode_channel(&frame.body)?;
    if channel.sid != expected_sid {
        return Err(NativeError::Protocol(format!(
            "room lookup answered sid {} instead of {expected_sid}",
            channel.sid
        )));
    }
    Ok(channel)
}

fn decode_channel(mut body: &[u8]) -> Result<Channel, NativeError> {
    match body.try_get_u16_le()? {
        200 => {}
        404 => return Err(NativeError::RoomEnded),
        code => {
            return Err(NativeError::Rejected {
                request: "room lookup",
                result: i32::from(code),
            });
        }
    }
    // The seq the caller matched.
    body.try_get_u32_le()?;
    let source = body.try_get_u32_le()?;
    let sid = body.try_get_u32_le()?;
    // The viewer's uid.
    body.try_get_u32_le()?;
    let media_ticket = Bytes::copy_from_slice(get_blob(&mut body)?);
    let timestamp = body.try_get_u32_le()?;
    body.try_get_u32_le()?;
    let audio_servers = get_servers(&mut body)?;
    let video_servers = get_servers(&mut body)?;
    let (flags, hls_url) = decode_suffix(body);
    Ok(Channel {
        source,
        sid,
        media_ticket,
        timestamp,
        audio_servers,
        video_servers,
        flags,
        hls_url,
    })
}

fn get_servers(body: &mut &[u8]) -> Result<Vec<MediaServer>, NativeError> {
    let count = body.try_get_u32_le()? as usize;
    // Each entry carries at least 4 (IP) + 4 (TCP port count) + 4 (UDP port count) = 12 bytes.
    if body.len() / 12 < count {
        return Err(TryGetError {
            requested: count.saturating_mul(12),
            available: body.len(),
        }
        .into());
    }
    let mut servers = Vec::with_capacity(count);
    for _ in 0..count {
        let ip = Ipv4Addr::from(body.try_get_u32_le()?.to_le_bytes());
        let port_count = body.try_get_u32_le()? as usize;
        let mut port_bytes = take(body, port_count.saturating_mul(2))?;
        let mut tcp_ports = Vec::with_capacity(port_count);
        for _ in 0..port_count {
            tcp_ports.push(port_bytes.try_get_u16_le()?);
        }
        // UDP ports; media runs over TCP.
        skip_list(body, 2)?;
        servers.push(MediaServer { ip, tcp_ports });
    }
    Ok(servers)
}

/// The optional suffix that may follow the server lists: room flags, then
/// additional metadata ending with the `extra` string map (which may hold a
/// fallback `hls` playlist URL). Stops gracefully if the suffix ends early or
/// carries an unrecognized trailing layout, keeping any flags already read.
fn decode_suffix(mut body: &[u8]) -> (Option<u32>, Option<String>) {
    let flags = (|| -> Option<u32> {
        take(&mut body, 8).ok()?;
        skip_list(&mut body, 8).ok()?;
        body.try_get_u32_le().ok()
    })();
    let Some(flags) = flags else {
        return (None, None);
    };
    let hls_url = decode_suffix_hls(&mut body);
    (Some(flags), hls_url)
}

fn decode_suffix_hls(body: &mut &[u8]) -> Option<String> {
    take(body, 2).ok()?;
    take(body, 1).ok()?;
    skip_list(body, 8).ok()?;
    take(body, 8).ok()?;
    take(body, 8).ok()?;
    skip_list(body, 12).ok()?;

    let blob_count = body.try_get_u32_le().ok()? as usize;
    if blob_count > MAX_COLLECTION_ITEMS {
        return None;
    }
    for _ in 0..blob_count {
        get_blob(body).ok()?;
    }

    let extra_count = body.try_get_u32_le().ok()? as usize;
    if extra_count > MAX_COLLECTION_ITEMS {
        return None;
    }
    let mut hls_url = None;
    for _ in 0..extra_count {
        let key = get_blob(body).ok()?;
        let value = get_blob(body).ok()?;
        if key == b"hls"
            && let Ok(text) = std::str::from_utf8(value)
            && let Some(valid) = valid_http_url(text)
        {
            hls_url = Some(valid);
        }
    }
    hls_url
}

fn valid_http_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).ok()?;
    if matches!(parsed.scheme(), "http" | "https")
        && parsed.has_host()
        && parsed.username().is_empty()
        && parsed.password().is_none()
    {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

fn get_count(body: &mut &[u8], context: &str) -> Result<usize, NativeError> {
    let count = body.try_get_i32_le()?;
    if !(0..=MAX_COLLECTION_ITEMS as i32).contains(&count) {
        return Err(NativeError::Protocol(format!(
            "{context} count {count} out of bounds"
        )));
    }
    Ok(count as usize)
}

fn query_user_live_status_body(seq: u32, uids: &[u32]) -> Vec<u8> {
    let mut body = Vec::with_capacity(8 + uids.len() * 4);
    body.put_u32_le(seq);
    body.put_i32_le(uids.len() as i32);
    for &uid in uids {
        body.put_u32_le(uid);
    }
    body
}

fn decode_user_live_status_frame(frame: &Frame) -> Result<BatchLiveStatus, NativeError> {
    if frame.status != STATUS_OK {
        return Err(NativeError::Rejected {
            request: "batch live status",
            result: i32::from(frame.status),
        });
    }
    let mut body = &frame.body[..];
    // Matched seq.
    body.try_get_u32_le()?;
    let res_code = body.try_get_i32_le()?;
    let count = get_count(&mut body, "batch live status")?;
    // Each entry carries at least 4 (uid) + 4 (status) + 4 (attr count) = 12 bytes.
    if body.len() / 12 < count {
        return Err(TryGetError {
            requested: count.saturating_mul(12),
            available: body.len(),
        }
        .into());
    }
    let mut statuses = HashMap::with_capacity(count);
    for _ in 0..count {
        let uid = body.try_get_u32_le()?;
        let status = body.try_get_i32_le()?;
        let attr_count = get_count(&mut body, "batch live status attrs")?;
        let mut room_id = None;
        let mut owner_uid = None;
        for _ in 0..attr_count {
            let key = get_blob(&mut body)?;
            let value = get_blob(&mut body)?;
            if key == b"room_id" {
                room_id = std::str::from_utf8(value)
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .filter(|&id| id > 0);
            } else if key == b"owner_uid" {
                owner_uid = std::str::from_utf8(value)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .filter(|&id| id > 0);
            }
        }
        statuses.insert(
            uid,
            UserLiveStatus {
                status,
                room_id,
                owner_uid,
            },
        );
    }
    if !body.is_empty() {
        return Err(NativeError::Protocol(format!(
            "batch live status answer has {} trailing bytes",
            body.len()
        )));
    }
    Ok(BatchLiveStatus { res_code, statuses })
}

fn pull_live_rooms_body(seq: u32, self_uid: u32, uids: &[u32]) -> Vec<u8> {
    let mut body = Vec::with_capacity(27 + uids.len() * 4);
    body.put_u32_le(self_uid);
    body.put_u32_le(seq);
    body.put_i32_le(uids.len() as i32);
    for &uid in uids {
        body.put_u32_le(uid);
    }
    body.put_i32_le(APP_ID);
    // Source = 3 (PullRoomInfoManager default), reserved = 0.
    body.put_i32_le(3);
    body.put_i32_le(0);
    // mapSelector = 1 (populate map1), needGroupLiveInfo = 0, needViewerStatus = 0.
    body.put_u8(1);
    body.put_u8(0);
    body.put_u8(0);
    body
}

fn decode_room_info(body: &mut &[u8]) -> Result<LiveRoomInfo, NativeError> {
    let raw_room_id = body.try_get_i64_le()?;
    let room_id = u64::try_from(raw_room_id)
        .map_err(|_| NativeError::Protocol(format!("negative roomId {raw_room_id} in RoomInfo")))?;
    let sid = body.try_get_u32_le()?;
    let owner_uid = body.try_get_u32_le()?;
    let room_name = String::from_utf8_lossy(get_blob(body)?).into_owned();
    let user_count = body.try_get_i32_le()?;
    let time_stamp = body.try_get_i32_le()?;
    let is_locked = body.try_get_u8()?;
    let public_id = body.try_get_i32_le()?;
    let room_flag = body.try_get_i16_le()?;
    let room_topic = String::from_utf8_lossy(get_blob(body)?).into_owned();
    let reserve_count = get_count(body, "room reserve")?;
    let mut cover_l = None;
    let mut cover_m = None;
    let mut cover_webp = None;
    for _ in 0..reserve_count {
        let key = get_blob(body)?;
        let value = get_blob(body)?;
        let slot = match key {
            b"cover_l" => &mut cover_l,
            b"cover_m" => &mut cover_m,
            b"cover_webp" => &mut cover_webp,
            _ => continue,
        };
        if slot.is_none()
            && let Ok(text) = std::str::from_utf8(value)
        {
            *slot = valid_http_url(text);
        }
    }
    Ok(LiveRoomInfo {
        room_id,
        sid,
        owner_uid,
        room_name,
        user_count,
        time_stamp,
        is_locked,
        public_id,
        room_flag,
        room_topic,
        cover_url: cover_l.or(cover_m).or(cover_webp),
    })
}

fn decode_room_map(body: &mut &[u8]) -> Result<HashMap<u32, LiveRoomInfo>, NativeError> {
    let count = get_count(body, "room info map")?;
    // Minimum encoded size per entry: 4 (uid) + 39 (fixed RoomInfo fields & lengths) = 43 bytes.
    if body.len() / 43 < count {
        return Err(TryGetError {
            requested: count.saturating_mul(43),
            available: body.len(),
        }
        .into());
    }
    let mut rooms = HashMap::with_capacity(count);
    for _ in 0..count {
        let uid = body.try_get_u32_le()?;
        let room = decode_room_info(body)?;
        rooms.insert(uid, room);
    }
    Ok(rooms)
}

fn decode_pull_live_rooms_frame(frame: &Frame) -> Result<HashMap<u32, LiveRoomInfo>, NativeError> {
    if frame.status != STATUS_OK {
        return Err(NativeError::Rejected {
            request: "batch room info",
            result: i32::from(frame.status),
        });
    }
    let mut body = &frame.body[..];
    // selfUid, seq.
    body.try_get_u32_le()?;
    body.try_get_u32_le()?;
    // Java declares resCode as signed byte.
    let res_code = body.try_get_i8()?;
    let rooms1 = decode_room_map(&mut body)?;
    // appId.
    body.try_get_i32_le()?;
    let _rooms2 = decode_room_map(&mut body)?;
    if !body.is_empty() {
        return Err(NativeError::Protocol(format!(
            "batch room info answer has {} trailing bytes",
            body.len()
        )));
    }
    if res_code != 0 {
        return Err(NativeError::Rejected {
            request: "batch room info",
            result: i32::from(res_code),
        });
    }
    Ok(rooms1)
}

pub(super) fn get_show_notice_list_body(
    seq: u32,
    self_uid: u32,
    offset: i64,
    limit: i32,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(28);
    body.put_i32_le(APP_ID);
    body.put_u32_le(seq);
    body.put_u32_le(self_uid);
    body.put_i64_le(offset);
    body.put_i32_le(limit);
    // reserved
    body.put_i32_le(0);
    body
}

pub(super) fn decode_show_notice_list_frame(frame: &Frame) -> Result<ShowNoticePage, NativeError> {
    if frame.status != STATUS_OK {
        return Err(NativeError::Rejected {
            request: "show notice list",
            result: i32::from(frame.status),
        });
    }
    let mut body = &frame.body[..];
    // Matched seq.
    body.try_get_u32_le()?;
    let err = body.try_get_i32_le()?;
    let next_offset = body.try_get_i64_le()?;
    let limit = body.try_get_i32_le()?;
    let all_enabled = body.try_get_u8()? != 0;
    let last_page = body.try_get_u8()? != 0;
    if err != 0 {
        return Err(NativeError::Rejected {
            request: "show notice list",
            result: err,
        });
    }

    let uid_count = get_count(&mut body, "show notice uids")?;
    if body.len() / 4 < uid_count {
        return Err(TryGetError {
            requested: uid_count.saturating_mul(4),
            available: body.len(),
        }
        .into());
    }
    let mut uids = Vec::with_capacity(uid_count);
    for _ in 0..uid_count {
        uids.push(body.try_get_u32_le()?);
    }

    let info_count = get_count(&mut body, "show notice infos")?;
    // Each AppUserInfoMap carries at least 4 (version) + 4 (map count) = 8 bytes.
    if body.len() / 8 < info_count {
        return Err(TryGetError {
            requested: info_count.saturating_mul(8),
            available: body.len(),
        }
        .into());
    }
    let mut versions = Vec::with_capacity(info_count);
    for _ in 0..info_count {
        let version = body.try_get_i32_le()?;
        let attr_count = get_count(&mut body, "show notice info attrs")?;
        for _ in 0..attr_count {
            get_blob(&mut body)?;
            get_blob(&mut body)?;
        }
        versions.push(version);
    }
    if !body.is_empty() {
        return Err(NativeError::Protocol(format!(
            "show notice list answer has {} trailing bytes",
            body.len()
        )));
    }
    let entries = uids
        .into_iter()
        .enumerate()
        .map(|(index, uid)| ShowNoticeEntry {
            uid,
            enabled: versions.get(index).is_some_and(|&v| v == 1),
        })
        .collect();
    Ok(ShowNoticePage {
        next_offset,
        limit,
        all_enabled,
        last_page,
        entries,
    })
}

/// Skips a list of `item_len`-byte items behind a u32 count.
fn skip_list(body: &mut &[u8], item_len: usize) -> Result<(), NativeError> {
    let count = body.try_get_u32_le()? as usize;
    if count > MAX_COLLECTION_ITEMS {
        return Err(NativeError::Protocol(format!(
            "list count {count} exceeds limit"
        )));
    }
    take(body, count.saturating_mul(item_len))?;
    Ok(())
}

pub(super) fn take<'a>(body: &mut &'a [u8], len: usize) -> Result<&'a [u8], NativeError> {
    if body.len() < len {
        return Err(TryGetError {
            requested: len,
            available: body.len(),
        }
        .into());
    }
    let (taken, rest) = body.split_at(len);
    *body = rest;
    Ok(taken)
}

/// A u16-length-prefixed byte string.
pub(super) fn get_blob<'a>(body: &mut &'a [u8]) -> Result<&'a [u8], NativeError> {
    let len = usize::from(body.try_get_u16_le()?);
    take(body, len)
}

pub(super) fn put_blob(out: &mut impl BufMut, data: &[u8]) {
    let data = &data[..data.len().min(usize::from(u16::MAX))];
    out.put_u16_le(data.len() as u16);
    out.put_slice(data);
}

pub(super) fn put_frame(out: &mut impl BufMut, uri: u32, body: &[u8]) {
    out.put_u32_le((HEADER_LEN + body.len()) as u32);
    out.put_u32_le(uri);
    out.put_u16_le(STATUS_OK);
    out.put_slice(body);
}

/// A positive integer as Java's `BigInteger.toByteArray` writes it:
/// big-endian, with a leading zero byte when the top bit is set.
fn java_bytes(value: &BigUint) -> Vec<u8> {
    let bytes = value.to_bytes_be();
    if bytes.first().is_some_and(|byte| byte & 0x80 != 0) {
        [&[0][..], &bytes].concat()
    } else {
        bytes
    }
}

/// An RC4 keystream.
struct Rc4 {
    state: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    /// `key` must not be empty.
    fn new(key: &[u8]) -> Self {
        let mut state = [0u8; 256];
        for (slot, value) in state.iter_mut().zip(0..=u8::MAX) {
            *slot = value;
        }
        let mut j = 0u8;
        for (i, &byte) in (0..state.len()).zip(key.iter().cycle()) {
            j = j.wrapping_add(state[i]).wrapping_add(byte);
            state.swap(i, usize::from(j));
        }
        Self { state, i: 0, j: 0 }
    }

    /// Encrypts or decrypts `data` in place, continuing the keystream.
    fn apply(&mut self, data: &mut [u8]) {
        for byte in data {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.state[usize::from(self.i)]);
            self.state.swap(usize::from(self.i), usize::from(self.j));
            let index =
                self.state[usize::from(self.i)].wrapping_add(self.state[usize::from(self.j)]);
            *byte ^= self.state[usize::from(index)];
        }
    }
}

/// An ephemeral RSA-512 private key; only `n` is ever sent.
struct RsaKey {
    n: BigUint,
    d: BigUint,
}

impl RsaKey {
    fn generate() -> Self {
        let e = BigUint::from(RSA_EXPONENT);
        loop {
            let p = random_prime();
            let q = random_prime();
            let phi = (&p - 1u32) * (&q - 1u32);
            if let Some(d) = e.modinv(&phi) {
                return Self { n: p * q, d };
            }
        }
    }

    /// Decrypts a PKCS#1 v1.5 (block type 2) message.
    fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>, NativeError> {
        let message = BigUint::from_bytes_be(ciphertext)
            .modpow(&self.d, &self.n)
            .to_bytes_be();
        // `to_bytes_be` drops leading zero bytes; the block is as long as
        // the modulus and starts with one.
        let mut block = vec![0u8; MODULUS_LEN.saturating_sub(message.len())];
        block.extend_from_slice(&message);
        unpad(&block)
    }
}

/// The message in a block `00 02 <at least 8 nonzero bytes> 00 <message>`.
fn unpad(block: &[u8]) -> Result<Vec<u8>, NativeError> {
    let invalid = || NativeError::Protocol("session key is not PKCS#1 v1.5 padded".to_owned());
    let padded = block.strip_prefix(&[0, 2]).ok_or_else(invalid)?;
    let separator = padded
        .iter()
        .position(|&byte| byte == 0)
        .ok_or_else(invalid)?;
    let message = &padded[separator + 1..];
    if separator < 8 || message.is_empty() {
        return Err(invalid());
    }
    Ok(message.to_vec())
}

/// A random 256-bit prime with its top two bits set, so that the product of
/// two is exactly 512 bits.
fn random_prime() -> BigUint {
    let mut rng = rand::rng();
    loop {
        let mut bytes = [0u8; PRIME_LEN];
        rng.fill(&mut bytes);
        bytes[0] |= 0xc0;
        bytes[PRIME_LEN - 1] |= 1;
        let candidate = BigUint::from_bytes_be(&bytes);
        if is_probable_prime(&candidate) {
            return candidate;
        }
    }
}

/// Miller–Rabin with random bases, for an odd `n` larger than every small
/// prime.
fn is_probable_prime(n: &BigUint) -> bool {
    if SMALL_PRIMES.iter().any(|&p| n % p == BigUint::ZERO) {
        return false;
    }
    let one = BigUint::from(1u32);
    let two = BigUint::from(2u32);
    let n_minus_one = n - 1u32;
    let s = n_minus_one.trailing_zeros().unwrap_or(0);
    let d = &n_minus_one >> s;
    let mut rng = rand::rng();
    'rounds: for _ in 0..MILLER_RABIN_ROUNDS {
        let mut bytes = [0u8; PRIME_LEN];
        rng.fill(&mut bytes);
        // A base in [2, n - 2].
        let base = BigUint::from_bytes_be(&bytes) % (n - 3u32) + 2u32;
        let mut x = base.modpow(&d, n);
        if x == one || x == n_minus_one {
            continue;
        }
        for _ in 1..s {
            x = x.modpow(&two, n);
            if x == n_minus_one {
                continue 'rounds;
            }
        }
        return false;
    }
    true
}

#[cfg(test)]
impl Linkd {
    /// A connection whose peer never answers, for driving the frame handling
    /// directly.
    pub(super) fn unconnected(uid: u32) -> Self {
        Self {
            io: Box::new(tokio::io::duplex(1).0),
            send: Rc4::new(b"key"),
            recv: Rc4::new(b"key"),
            input: BytesMut::new(),
            output: BytesMut::new(),
            uid,
            peer: ("unconnected".to_owned(), 0),
        }
    }

    /// Connects directly to a local test Linkd listener without candidate
    /// filtering.
    pub(crate) async fn connect_to_addr(
        addr: std::net::SocketAddr,
        route: &Route,
        ticket: &Ticket,
    ) -> Result<Self, NativeError> {
        let host = addr.ip().to_string();
        Self::connect_to((&host, addr.port()), route, ticket, LOGIN_TIMEOUT).await
    }
}

/// Test helper that runs a local fake Linkd server supporting RSA-512 key
/// exchange, RC4 session encryption, prepare-login/login, and custom frame
/// dispatch.
#[cfg(test)]
pub(in crate::extractor::platforms::bigo) mod test_server {
    use std::net::SocketAddr;
    use std::sync::Arc;

    use bytes::{Buf, BufMut};
    use num_bigint::BigUint;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::{
        Frame, HEADER_LEN, KEY_ANSWER, KEY_REQUEST, LOGIN, LOGIN_ANSWER, MODULUS_LEN,
        PREPARE_LOGIN, PREPARE_LOGIN_ANSWER, Rc4, STATUS_OK, get_blob, put_blob, put_frame,
    };

    /// Answer returned by a fake Linkd frame handler: `(uri, status, body)`.
    pub(in crate::extractor::platforms::bigo) type FrameReply = (u32, u16, Vec<u8>);

    /// Spawns a local Linkd server. `handler` receives every post-login frame
    /// and returns `Some(reply)` to write back or `None` to close the socket.
    pub(in crate::extractor::platforms::bigo) async fn spawn_fake_linkd<F>(handler: F) -> SocketAddr
    where
        F: Fn(Frame) -> Option<FrameReply> + Send + Sync + 'static,
    {
        spawn_fake_linkd_with_prepare_result(200, handler).await
    }

    /// Spawns a local Linkd server whose `PREPARE_LOGIN_ANSWER` reports
    /// `prepare_result` (e.g. `10` for `IpRestricted`).
    pub(in crate::extractor::platforms::bigo) async fn spawn_fake_linkd_with_prepare_result<F>(
        prepare_result: i32,
        handler: F,
    ) -> SocketAddr
    where
        F: Fn(Frame) -> Option<FrameReply> + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let _ = serve_one(&mut stream, prepare_result, handler).await;
                });
            }
        });
        addr
    }

    async fn serve_one<F>(
        stream: &mut tokio::net::TcpStream,
        prepare_result: i32,
        handler: Arc<F>,
    ) -> Result<(), ()>
    where
        F: Fn(Frame) -> Option<FrameReply>,
    {
        // Read client hello: 4-byte seed + encrypted KEY_REQUEST frame.
        let mut seed = [0u8; 4];
        stream.read_exact(&mut seed).await.map_err(|_| ())?;
        let mut recv_hello = Rc4::new(&seed);
        let mut len_buf = [0u8; 4];
        stream.read_exact(&mut len_buf).await.map_err(|_| ())?;
        recv_hello.apply(&mut len_buf);
        let len = u32::from_le_bytes(len_buf) as usize;
        let mut rest = vec![0u8; len.saturating_sub(4)];
        stream.read_exact(&mut rest).await.map_err(|_| ())?;
        recv_hello.apply(&mut rest);

        let mut slice = &rest[..];
        let uri = slice.try_get_u32_le().map_err(|_| ())?;
        let _status = slice.try_get_u16_le().map_err(|_| ())?;
        if uri != KEY_REQUEST {
            return Err(());
        }
        let n_bytes = get_blob(&mut slice).map_err(|_| ())?;
        let e_bytes = get_blob(&mut slice).map_err(|_| ())?;
        let n = BigUint::from_bytes_be(n_bytes);
        let e = BigUint::from_bytes_be(e_bytes);

        // Encrypt a fixed 16-byte RC4 session key using PKCS#1 v1.5 type 2.
        let session_key = b"test_session_key";
        let pad_len = MODULUS_LEN - 3 - session_key.len();
        let mut block = Vec::with_capacity(MODULUS_LEN);
        block.push(0x00);
        block.push(0x02);
        block.extend(std::iter::repeat_n(0x42u8, pad_len));
        block.push(0x00);
        block.extend_from_slice(session_key);
        let encrypted = BigUint::from_bytes_be(&block).modpow(&e, &n).to_bytes_be();

        let answer_seed = [0x11u8, 0x22, 0x33, 0x44];
        let mut key_body = Vec::new();
        put_blob(&mut key_body, &encrypted);
        let mut reply = answer_seed.to_vec();
        put_frame(&mut reply, KEY_ANSWER, &key_body);
        Rc4::new(&answer_seed).apply(&mut reply[4..]);
        stream.write_all(&reply).await.map_err(|_| ())?;

        let mut recv = Rc4::new(session_key);
        let mut send = Rc4::new(session_key);

        loop {
            let mut len_buf = [0u8; 4];
            if stream.read_exact(&mut len_buf).await.is_err() {
                return Ok(());
            }
            recv.apply(&mut len_buf);
            let len = u32::from_le_bytes(len_buf) as usize;
            if len < HEADER_LEN {
                return Err(());
            }
            let mut rest = vec![0u8; len - 4];
            stream.read_exact(&mut rest).await.map_err(|_| ())?;
            recv.apply(&mut rest);
            let mut slice = &rest[..];
            let uri = slice.try_get_u32_le().map_err(|_| ())?;
            let status = slice.try_get_u16_le().map_err(|_| ())?;
            let body = bytes::Bytes::copy_from_slice(slice);

            let response = match uri {
                PREPARE_LOGIN => {
                    let uid = body.get(0..4).unwrap_or(&[0; 4]);
                    let mut out = Vec::with_capacity(8);
                    out.put_slice(uid);
                    out.put_i32_le(prepare_result);
                    Some((PREPARE_LOGIN_ANSWER, STATUS_OK, out))
                }
                LOGIN => {
                    let mut out = Vec::with_capacity(4);
                    out.put_i32_le(200);
                    Some((LOGIN_ANSWER, STATUS_OK, out))
                }
                _ => handler(Frame { uri, status, body }),
            };
            let Some((resp_uri, resp_status, resp_body)) = response else {
                return Ok(());
            };
            let mut raw = Vec::with_capacity(HEADER_LEN + resp_body.len());
            raw.put_u32_le((HEADER_LEN + resp_body.len()) as u32);
            raw.put_u32_le(resp_uri);
            raw.put_u16_le(resp_status);
            raw.put_slice(&resp_body);
            send.apply(&mut raw);
            stream.write_all(&raw).await.map_err(|_| ())?;
            stream.flush().await.map_err(|_| ())?;
        }
    }
}

/// Decodes `PCS_ImKick` (`1047`): optional `i16` `kickCause` (defaults to `0`
/// when empty, matching `PCS_ImKick.unmarshall`).
fn decode_im_kick(mut body: &[u8]) -> i16 {
    body.try_get_i16_le().unwrap_or(0)
}

/// Decodes `PCS_GlobalKick` (`34839`): `[reserved u32][kickCause i16]`
/// followed by optional message strings. Truncated frames still report a kick
/// with `Other(0)` rather than being ignored.
fn decode_global_kick(mut body: &[u8]) -> GlobalKickCause {
    if body.try_get_u32_le().is_err() {
        return GlobalKickCause::Other(0);
    }
    let code = body.try_get_i16_le().unwrap_or(0);
    GlobalKickCause::from_code(code)
}

/// Decodes `PCS_LinkdPressureNotice` (`36761`): `[seqid i32][level u8]`.
fn decode_pressure_notice(mut body: &[u8]) -> Option<(i32, u8)> {
    let seqid = body.try_get_i32_le().ok()?;
    let level = body.try_get_u8().ok()?;
    Some((seqid, level))
}

fn record_pressured_addr(peer: &(String, u16), now: Instant) {
    if peer.1 == 0 {
        return;
    }
    let mut map = PRESSURED_ADDRS.lock();
    map.retain(|_, &mut until| until > now);
    if !map.contains_key(peer)
        && map.len() >= MAX_PRESSURED_ADDRS
        && let Some(oldest) = map
            .iter()
            .min_by_key(|(_, until)| **until)
            .map(|(addr, _)| addr.clone())
    {
        map.remove(&oldest);
    }
    map.insert(peer.clone(), now + PRESSURE_COOLDOWN);
}

/// Moves Linkd candidates that recently reported server pressure to the back
/// of the dial order while keeping them available if healthier nodes fail.
fn health_order(candidates: Vec<Endpoint>) -> Vec<Endpoint> {
    let mut pressured = PRESSURED_ADDRS.lock();
    let now = Instant::now();
    pressured.retain(|_, until| *until > now);
    order_candidates_by_pressure(candidates, &pressured, now)
}

fn order_candidates_by_pressure(
    candidates: Vec<(String, u16)>,
    pressured: &HashMap<(String, u16), Instant>,
    now: Instant,
) -> Vec<(String, u16)> {
    let (healthy, busy): (Vec<_>, Vec<_>) = candidates
        .into_iter()
        .partition(|addr| !pressured.get(addr).is_some_and(|&until| until > now));
    healthy.into_iter().chain(busy).collect()
}

/// Builds the ordered, deduplicated Linkd candidate list: valid advertised
/// `wssLinkd` endpoints first (up to [`MAX_ADVERTISED_ADDRESSES`]), followed
/// by validated cached LBS addresses.
fn linkd_candidates(advertised: &[String], cached: Vec<Endpoint>) -> Vec<Endpoint> {
    let mut seen = HashSet::new();
    let mut result =
        Vec::with_capacity(advertised.len().min(MAX_ADVERTISED_ADDRESSES) + cached.len());
    for raw in advertised {
        if result.len() >= MAX_ADVERTISED_ADDRESSES {
            break;
        }
        if let Some(addr) = parse_linkd_address(raw)
            && seen.insert(addr.clone())
        {
            result.push(addr);
        }
    }
    for addr in cached {
        if seen.insert(addr.clone()) {
            result.push(addr);
        }
    }
    result
}

/// Parses one advertised `[/]host:port` Linkd endpoint, allowing only globally
/// routable IP addresses or official BIGO hostnames so untrusted JSON cannot
/// redirect raw TCP connections to loopback or private networks.
fn parse_linkd_address(raw: &str) -> Option<(String, u16)> {
    let trimmed = raw.trim().strip_prefix('/').unwrap_or(raw.trim()).trim();
    if trimmed.is_empty()
        || trimmed.contains("://")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let (host, port_str) = if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, after) = rest.split_once("]:")?;
        (host, after)
    } else {
        let (host, port_str) = trimmed.rsplit_once(':')?;
        if host.contains(':') {
            return None;
        }
        (host, port_str)
    };
    let port: u16 = port_str.parse().ok().filter(|&port| port > 0)?;
    Some((linkd_host(host)?, port))
}

fn linkd_host(host: &str) -> Option<String> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_public_ip(ip).then(|| ip.to_string());
    }
    is_allowed_bigo_host(host).then(|| host.trim_end_matches('.').to_ascii_lowercase())
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_broadcast()
        && !ip.is_documentation()
        && !ip.is_unspecified()
        && !ip.is_multicast()
        // RFC 6598 Carrier-Grade NAT (100.64.0.0/10)
        && !(a == 100 && (64..=127).contains(&b))
        // Reserved / IETF blocks (0.0.0.0/8, 240.0.0.0/4) and benchmarking (198.18.0.0/15)
        && a != 0
        && a < 240
        && !(a == 198 && (18..=19).contains(&b))
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ipv4(v4);
            }
            let segments = v6.segments();
            let is_documentation = segments[0] == 0x2001 && segments[1] == 0x0db8;
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !v6.is_unique_local()
                && !v6.is_unicast_link_local()
                && !is_documentation
        }
    }
}

fn is_allowed_bigo_host(host: &str) -> bool {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    const SUFFIXES: [&str; 3] = [".bigo.tv", ".bigo.sg", ".bigolive.tv"];
    !lower.is_empty()
        && lower.len() <= 253
        && !lower
            .split('.')
            .any(|label| label.is_empty() || label.starts_with('-') || label.ends_with('-'))
        && lower
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && SUFFIXES.iter().any(|suffix| lower.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::extractor::default::{DEFAULT_UA, default_client};
    use crate::extractor::platforms::bigo::native::ticket;

    fn hex(text: &str) -> Vec<u8> {
        let text: String = text.split_whitespace().collect();
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn rc4_matches_known_answers_across_calls() {
        for (key, plaintext, ciphertext) in [
            ("Key", "Plaintext", "bbf316e8d940af0ad3"),
            ("Secret", "Attack at dawn", "45a01f645fc35b383552544b9bf5"),
        ] {
            let mut data = plaintext.as_bytes().to_vec();
            let mut cipher = Rc4::new(key.as_bytes());
            let (head, tail) = data.split_at_mut(4);
            cipher.apply(head);
            cipher.apply(tail);
            assert_eq!(data, hex(ciphertext), "key {key:?}");
        }
    }

    #[test]
    fn decrypts_a_pkcs1_v15_session_key() {
        // A 512-bit key, and a message OpenSSL encrypted to it with
        // `pkeyutl -encrypt -pkeyopt rsa_padding_mode:pkcs1`.
        let key = RsaKey {
            n: BigUint::from_bytes_be(&hex(
                "eac4169fbfe070b96ee670dfededa72a451981ba3201804d391c1d2efde93682
                 b25281cdc4e5963097af5aca21c31ed78a38f585add3b18b61b2f175fdbf2763",
            )),
            d: BigUint::from_bytes_be(&hex(
                "8af896d7ec12a547efd133e22b0b3298801d10413356d62760763704594413827
                 a204a22e7a6b8872358809e2f13e81b6f2921f27ddac64ad1a245ba31e08481",
            )),
        };
        let ciphertext = hex(
            "5f87a7f6b7b602275c1c5a0dd4c5a9d72a050af8035aae8e2faefa4172317199
             791604aa85c5d8796d2f9203c69b60097afcb63597581829f99ade6476d76d39",
        );
        assert_eq!(key.decrypt(&ciphertext).unwrap(), b"0123456789abcdef");
    }

    #[test]
    fn a_generated_key_decrypts_what_its_public_half_encrypts() {
        let key = RsaKey::generate();
        let message = BigUint::from_bytes_be(b"session key");
        let ciphertext = message.modpow(&BigUint::from(RSA_EXPONENT), &key.n);
        assert_eq!(ciphertext.modpow(&key.d, &key.n), message);
        // A 512-bit modulus, sent with its sign byte.
        assert_eq!(java_bytes(&key.n).len(), MODULUS_LEN + 1);
    }

    #[test]
    fn frame_lengths_out_of_bounds_are_protocol_errors() {
        for len in [0, MAX_FRAME_LEN as u32 + 1] {
            let mut linkd = Linkd::unconnected(1);
            linkd.input.put_u32_le(len);
            linkd.input.put_bytes(0, HEADER_LEN);
            assert!(
                matches!(linkd.take_frame(), Err(NativeError::Protocol(_))),
                "length {len}"
            );
        }
    }

    #[test]
    fn decodes_a_captured_room_lookup() {
        // A guest's PJoinChannel2 answer for a single-host room, with made-up
        // seq, uid and room, and the media ticket replaced by the bytes
        // 0..112.
        let frame = hex(
            "a1010000c8040000c800c8000700000001e1f5050394357701e1f5057000000102030405060708090a0b0c0d0e0f1011
             12131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f4041
             42434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f606162636465666768696a6b6c6d6e6fa8e3
             3ae66c73fb6a02000000a988a9090a000000c121510a69061204724b504f205746687868aa6809000000c121510a6906
             1204724b504f20574668bc4bca3f27290a0000005a21ea090206aa030b4be94eb956df6711684368090000005a21ea09
             0206aa030b4be94eb956df675b4b02000000a988a7260a0000004c24dc0cf4089d06fd4ddb51ab59d16a036b356b0900
             00004c24dc0cf4089d06fd4ddb51ab59d16a144ea988a7280a0000005923e90b0108c6050a4de850b858de69106a426a
             090000005923e90b0108aa050a4de850b858de694e4d000000000000000000000000020000800300000000000001e1f5
             050000000003943577000000000000000000000000000000000000000000000000",
        );
        let channel = decode_channel(&frame[HEADER_LEN..]).unwrap();

        assert_eq!(channel.source, 100_000_001);
        assert_eq!(channel.sid, 2_000_000_003);
        assert_eq!(channel.media_ticket, (0..112).collect::<Vec<u8>>());
        assert_eq!(channel.timestamp, 3_862_619_048);
        let ips =
            |servers: &[MediaServer]| servers.iter().map(|server| server.ip).collect::<Vec<_>>();
        assert_eq!(
            ips(&channel.audio_servers),
            [
                Ipv4Addr::new(169, 136, 169, 9),
                Ipv4Addr::new(202, 63, 39, 41)
            ]
        );
        assert_eq!(
            ips(&channel.video_servers),
            [
                Ipv4Addr::new(169, 136, 167, 38),
                Ipv4Addr::new(169, 136, 167, 40)
            ]
        );
        assert_eq!(
            channel.audio_servers[0].tcp_ports,
            [
                8641, 2641, 1641, 1042, 19314, 20304, 22304, 26694, 26744, 26794
            ]
        );
        assert_eq!(channel.flags, Some(0x8000_0002));
        assert!(!channel.multi_guest());
        assert_eq!(channel.hls_url, None);
    }

    #[test]
    fn decodes_suffix_extra_hls_url_and_rejects_invalid_schemes() {
        let build_with_hls = |hls: Option<&str>, truncate_after_flags: bool| {
            let mut body = Vec::new();
            body.put_u16_le(200);
            body.put_u32_le(7);
            body.put_u32_le(1);
            body.put_u32_le(2);
            body.put_u32_le(1);
            put_blob(&mut body, b"tick");
            body.put_u32_le(100);
            body.put_u32_le(0);
            body.put_u32_le(0); // audio servers
            body.put_u32_le(0); // video servers
            // Suffix: 8 bytes + 0-item list + flags
            body.put_bytes(0, 8);
            body.put_u32_le(0);
            body.put_u32_le(MULTI_GUEST);
            if !truncate_after_flags {
                body.put_bytes(0, 2); // step 4
                body.put_u8(0);
                body.put_u32_le(0); // step 5
                body.put_bytes(0, 8); // step 6
                body.put_bytes(0, 8); // step 7
                body.put_u32_le(0); // step 8
                body.put_u32_le(1); // step 9: one blob
                put_blob(&mut body, b"meta");
                if let Some(url) = hls {
                    body.put_u32_le(2); // step 10: extra map
                    put_blob(&mut body, b"other");
                    put_blob(&mut body, b"ignored");
                    put_blob(&mut body, b"hls");
                    put_blob(&mut body, url.as_bytes());
                } else {
                    body.put_u32_le(0);
                }
            }
            decode_channel(&body).unwrap()
        };

        let valid = build_with_hls(Some("https://cdn.bigo.tv/live/room.m3u8?token=1"), false);
        assert!(valid.multi_guest());
        assert_eq!(
            valid.hls_url.as_deref(),
            Some("https://cdn.bigo.tv/live/room.m3u8?token=1")
        );

        let bad_scheme = build_with_hls(Some("file:///etc/passwd"), false);
        assert!(bad_scheme.multi_guest());
        assert_eq!(bad_scheme.hls_url, None);

        let truncated = build_with_hls(None, true);
        assert!(truncated.multi_guest());
        assert_eq!(truncated.hls_url, None);
    }

    #[test]
    fn linkd_candidates_prefers_valid_public_advertised_addresses_then_cached_lbs() {
        let advertised: Vec<String> = [
            "/164.90.64.60:1299",       // valid public IP with leading slash
            "203.0.113.10:54953",       // RFC 5737 documentation IP -> rejected
            "127.0.0.1:54953",          // loopback -> rejected
            "10.0.0.1:54953",           // private -> rejected
            "169.254.169.254:80",       // link-local / IMDS -> rejected
            "100.64.0.1:54953",         // CGNAT -> rejected
            "[::ffff:127.0.0.1]:54953", // IPv4-mapped loopback -> rejected
            "internal.corp:54953",      // arbitrary hostname -> rejected
            "wss://164.90.67.6:54953",  // URL scheme -> rejected
            "1.1.1.1:0",                // port 0 -> rejected
            "45.249.47.10:54953",       // valid public IP
            "linkd.bigo.tv:54953",      // valid BIGO hostname
            "/45.249.47.10:54953",      // duplicate -> skipped
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();

        assert_eq!(
            linkd_candidates(
                &advertised,
                vec![
                    ("45.249.47.10".into(), 54953),
                    ("45.249.47.11".into(), 15493)
                ]
            ),
            vec![
                ("164.90.64.60".to_owned(), 1299),
                ("45.249.47.10".to_owned(), 54953),
                ("linkd.bigo.tv".to_owned(), 54953),
                ("45.249.47.11".to_owned(), 15493),
            ]
        );
        assert!(linkd_candidates(&[], Vec::new()).is_empty());
    }

    #[test]
    fn prepare_login_body_encodes_web_and_lbs_visitor_identities() {
        fn parse_secret_and_client_type(mut body: &[u8]) -> (u32, Vec<u8>, Vec<u8>, i8) {
            let uid = body.get_u32_le();
            let _token = get_blob(&mut body).unwrap();
            let secret = get_blob(&mut body).unwrap().to_vec();
            let user_name = get_blob(&mut body).unwrap().to_vec();
            let _device_id = get_blob(&mut body).unwrap();
            // 4+2+2+4+1+4+2+1+2 = 22 bytes before clientType
            body.advance(22);
            let client_type = body.get_i8();
            (uid, secret, user_name, client_type)
        }

        let web = test_ticket();
        assert_eq!(
            parse_secret_and_client_type(&prepare_login_body(&web)),
            (100_000_001, b"0".to_vec(), b"user".to_vec(), 7)
        );

        let visitor = Ticket::from_lbs_visitor(
            3_141_783_385,
            "dev123".to_owned(),
            vec![0xaa; 104],
            Vec::new(),
        );
        assert_eq!(
            parse_secret_and_client_type(&prepare_login_body(&visitor)),
            (
                3_141_783_385,
                b"video.live.visitor.android".to_vec(),
                b"0".to_vec(),
                1
            )
        );
    }

    #[test]
    fn encodes_and_decodes_batch_live_status_and_validates_bounds() {
        let high_uid = 0xF123_4567u32;
        let req = query_user_live_status_body(0x0102_0304, &[10_000, high_uid]);
        assert_eq!(req, hex("04030201 02000000 10270000 674523f1"));

        let mut body = Vec::new();
        body.put_u32_le(0x0102_0304);
        body.put_i32_le(0); // resCode
        body.put_i32_le(2); // mapCount
        // Offline uid
        body.put_u32_le(10_000);
        body.put_i32_le(0);
        body.put_i32_le(0);
        // Live high-bit uid
        body.put_u32_le(high_uid);
        body.put_i32_le(1);
        body.put_i32_le(2);
        put_blob(&mut body, b"room_id");
        put_blob(&mut body, b"7477189846412368226");
        put_blob(&mut body, b"owner_uid");
        put_blob(&mut body, b"4045620583");

        let decoded = decode_user_live_status_frame(&Frame {
            uri: QUERY_USER_LIVE_STATUS_ANSWER,
            status: STATUS_OK,
            body: Bytes::from(body),
        })
        .unwrap();
        assert_eq!(decoded.res_code, 0);
        assert!(decoded.statuses[&10_000].is_offline());
        assert_eq!(decoded.statuses[&10_000].room_id, None);
        assert!(decoded.statuses[&high_uid].is_live());
        assert_eq!(
            decoded.statuses[&high_uid].room_id,
            Some(7_477_189_846_412_368_226)
        );
        assert_eq!(decoded.statuses[&high_uid].owner_uid, Some(high_uid));

        // Non-200 status and negative counts are rejected.
        let rejected = decode_user_live_status_frame(&Frame {
            uri: QUERY_USER_LIVE_STATUS_ANSWER,
            status: 500,
            body: Bytes::new(),
        });
        assert!(matches!(
            rejected,
            Err(NativeError::Rejected { result: 500, .. })
        ));

        let mut neg = Vec::new();
        neg.put_u32_le(1);
        neg.put_i32_le(0);
        neg.put_i32_le(-1);
        assert!(matches!(
            decode_user_live_status_frame(&Frame {
                uri: QUERY_USER_LIVE_STATUS_ANSWER,
                status: STATUS_OK,
                body: Bytes::from(neg),
            }),
            Err(NativeError::Protocol(_))
        ));
    }

    #[test]
    fn encodes_and_decodes_pull_live_rooms_including_signed_res_code_and_cover_priority() {
        let req = pull_live_rooms_body(7, 42, &[829_041_923, 10_000]);
        assert_eq!(req.len(), 27 + 8);
        assert_eq!(&req[0..12], &hex("2a000000 07000000 02000000"));
        assert_eq!(&req[20..35], &hex("3c000000 03000000 00000000 01 00 00"));

        let mut body = Vec::new();
        body.put_u32_le(42); // selfUid
        body.put_u32_le(7); // seq
        body.put_i8(0); // resCode
        body.put_i32_le(1); // map1Count
        body.put_u32_le(829_041_923); // map key uid
        body.put_i64_le(7_477_189_846_412_368_226); // roomId
        body.put_u32_le(0); // sid (commonly 0 on 7305)
        body.put_u32_le(829_041_923); // ownerUid
        put_blob(&mut body, b"Main"); // roomName
        body.put_i32_le(79); // userCount
        body.put_i32_le(1_798_124_883); // timeStamp
        body.put_u8(0); // isLocked
        body.put_i32_le(0); // publicId
        body.put_i16_le(1); // roomFlag
        put_blob(&mut body, b"Hello World"); // roomTopic
        body.put_i32_le(3); // reserve count
        put_blob(&mut body, b"cover_webp");
        put_blob(&mut body, b"https://esx.bigo.sg/cover.webp");
        put_blob(&mut body, b"cover_l");
        put_blob(&mut body, b"https://esx.bigo.sg/cover_l.jpg");
        put_blob(&mut body, b"cover_m");
        put_blob(&mut body, b"ftp://invalid.example/cover_m.jpg");
        body.put_i32_le(APP_ID); // appId
        body.put_i32_le(0); // map2Count

        let rooms = decode_pull_live_rooms_frame(&Frame {
            uri: PULL_LIVE_ROOMS_ANSWER,
            status: STATUS_OK,
            body: Bytes::from(body),
        })
        .unwrap();
        let room = &rooms[&829_041_923];
        assert_eq!(room.room_id, 7_477_189_846_412_368_226);
        assert_eq!(room.sid, 0);
        assert_eq!(room.effective_sid(), 2_844_858_722);
        assert_eq!(room.user_count, 79);
        assert_eq!(room.time_stamp, 1_798_124_883);
        assert_eq!(room.room_topic, "Hello World");
        assert_eq!(
            room.cover_url.as_deref(),
            Some("https://esx.bigo.sg/cover_l.jpg")
        );

        // Signed negative resCode (-1 = 0xFF) is preserved as Rejected { result: -1 }.
        let mut err_body = Vec::new();
        err_body.put_u32_le(42);
        err_body.put_u32_le(7);
        err_body.put_i8(-1);
        err_body.put_i32_le(0);
        err_body.put_i32_le(APP_ID);
        err_body.put_i32_le(0);
        let rejected = decode_pull_live_rooms_frame(&Frame {
            uri: PULL_LIVE_ROOMS_ANSWER,
            status: STATUS_OK,
            body: Bytes::from(err_body),
        });
        assert!(matches!(
            rejected,
            Err(NativeError::Rejected { result: -1, .. })
        ));
    }

    #[test]
    fn encodes_and_decodes_show_notice_list() {
        let high_uid = 0xF123_4567u32;
        let req = get_show_notice_list_body(5, high_uid, 1234, 20);
        assert_eq!(req.len(), 28);
        assert_eq!(&req[0..12], &hex("3c000000 05000000 674523f1"));

        let mut body = Vec::new();
        body.put_u32_le(5); // seq
        body.put_i32_le(0); // err
        body.put_i64_le(5678); // next offset
        body.put_i32_le(20); // limit
        body.put_u8(1); // all_enabled
        body.put_u8(1); // last_page
        body.put_i32_le(2); // uid count
        body.put_u32_le(829_041_923);
        body.put_u32_le(high_uid);
        body.put_i32_le(2); // info count
        body.put_i32_le(1); // version = 1 (enabled)
        body.put_i32_le(1);
        put_blob(&mut body, b"nick_name");
        put_blob(&mut body, b"Host");
        body.put_i32_le(0); // version = 0 (disabled)
        body.put_i32_le(0);

        let page = decode_show_notice_list_frame(&Frame {
            uri: GET_SHOW_NOTICE_LIST_ANSWER,
            status: STATUS_OK,
            body: Bytes::from(body),
        })
        .unwrap();
        assert_eq!(page.next_offset, 5678);
        assert!(page.all_enabled);
        assert!(page.last_page);
        assert_eq!(
            page.entries,
            vec![
                ShowNoticeEntry {
                    uid: 829_041_923,
                    enabled: true,
                },
                ShowNoticeEntry {
                    uid: high_uid,
                    enabled: false,
                },
            ]
        );
    }

    fn test_ticket() -> Ticket {
        Ticket {
            uid: 100_000_001,
            user_name: "user".to_owned(),
            device_id: "0123456789abcdef0123456789abcdef".to_owned(),
            token: vec![1, 2, 3, 4],
            addresses: Vec::new(),
            kind: ticket::TicketKind::Web,
        }
    }

    async fn local_node(code: i32) -> Endpoint {
        let addr = test_server::spawn_fake_linkd_with_prepare_result(code, |_| None).await;
        (addr.ip().to_string(), addr.port())
    }

    #[tokio::test]
    async fn node_refusal_falls_through_and_demotes_only_that_node() {
        let route = Route::new(default_client(), None);
        let refused = local_node(421).await;
        let healthy = local_node(200).await;
        let peers = vec![refused.clone(), healthy.clone()];
        let session = Linkd::connect_candidates(&route, &test_ticket(), peers.clone(), async {
            panic!("a working fallback must avoid visitor activation")
        })
        .await
        .unwrap();
        assert_eq!(session.peer, healthy);
        assert_eq!(health_order(peers), vec![healthy, refused]);
    }

    #[tokio::test]
    async fn exhaustion_uses_discovery_once_and_keeps_web_identity() {
        let route = Route::new(default_client(), None);
        let ticket = test_ticket();
        let refused = local_node(421).await;
        let fresh = local_node(200).await;
        let session = Linkd::connect_candidates(&route, &ticket, vec![refused.clone()], async {
            vec![refused, fresh.clone()]
        })
        .await
        .unwrap();
        assert_eq!(session.peer, fresh);
        assert_eq!(session.uid, ticket.uid);
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_nodes_allow_slow_logins_but_leave_time_for_discovery() {
        let route = Route::new(default_client(), None);
        // Leave the sockets in the listen backlog so neither handshake can finish.
        let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let second = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer = |socket: &tokio::net::TcpListener| {
            ("127.0.0.1".to_owned(), socket.local_addr().unwrap().port())
        };
        for (peers, seconds) in [
            (vec![peer(&first)], 15),
            (vec![peer(&first), peer(&second)], 18),
        ] {
            let started = tokio::time::Instant::now();
            let mut discovered = false;
            let result = Linkd::connect_candidates(&route, &test_ticket(), peers, async {
                discovered = true;
                Vec::new()
            })
            .await;
            assert!(matches!(result, Err(NativeError::Timeout(_))));
            assert!(discovered);
            assert_eq!(started.elapsed(), Duration::from_secs(seconds));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn connection_deadline_includes_waiting_for_discovery() {
        let route = Route::new(default_client(), None);
        let started = tokio::time::Instant::now();
        let result =
            Linkd::connect_candidates(&route, &test_ticket(), vec![], std::future::pending()).await;
        assert!(matches!(result, Err(NativeError::Timeout(_))));
        assert_eq!(started.elapsed(), CONNECT_TIMEOUT);
    }

    #[tokio::test]
    async fn prepare_login_maps_apk_auth_and_restriction_codes() {
        let route = Route::new(default_client(), None);
        let ticket = test_ticket();
        let healthy = local_node(200).await;

        for (code, expected) in [
            (527, "auth"),
            (528, "auth"),
            (530, "app_blacklist"),
            (531, "user_blacklist"),
            (532, "user_whitelist"),
            (533, "exceed_limits"),
            (10, "ip_restricted"),
        ] {
            let mut candidates = vec![local_node(code).await];
            if code != 10 {
                candidates.push(healthy.clone());
            }
            let err = Linkd::connect_candidates(&route, &ticket, candidates, async {
                panic!("an explicit restriction must not trigger visitor activation")
            })
            .await
            .err()
            .expect("expected prepare-login failure");
            match expected {
                "auth" => assert!(
                    matches!(err, NativeError::AuthRejected { result } if result == code),
                    "code {code}: {err:?}"
                ),
                "app_blacklist" => assert!(
                    matches!(
                        err,
                        NativeError::LoginRestricted(LoginRestriction::AppBlacklist)
                    ),
                    "{err:?}"
                ),
                "user_blacklist" => assert!(
                    matches!(
                        err,
                        NativeError::LoginRestricted(LoginRestriction::UserBlacklist)
                    ),
                    "{err:?}"
                ),
                "user_whitelist" => assert!(
                    matches!(
                        err,
                        NativeError::LoginRestricted(LoginRestriction::UserWhitelist)
                    ),
                    "{err:?}"
                ),
                "exceed_limits" => assert!(
                    matches!(
                        err,
                        NativeError::LoginRestricted(LoginRestriction::ExceedUserLimits)
                    ),
                    "{err:?}"
                ),
                "ip_restricted" => assert!(matches!(err, NativeError::IpRestricted), "{err:?}"),
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn control_frames_decode_kicks_and_deprioritize_pressured_candidates() {
        let linkd = Linkd::unconnected(100_000_001);

        let im_kick = Frame {
            uri: IM_KICK,
            status: STATUS_OK,
            body: Bytes::from(12i16.to_le_bytes().to_vec()),
        };
        assert!(matches!(
            linkd.check_control_frame(&im_kick),
            Some(NativeError::Kicked(LinkdKick::Im { cause: 12 }))
        ));

        let mut global_body = Vec::new();
        global_body.put_u32_le(0);
        global_body.put_i16_le(2);
        put_blob(&mut global_body, b"banned");
        let global_kick = Frame {
            uri: GLOBAL_KICK,
            status: STATUS_OK,
            body: Bytes::from(global_body),
        };
        assert!(matches!(
            linkd.check_control_frame(&global_kick),
            Some(NativeError::Kicked(LinkdKick::Global {
                cause: GlobalKickCause::Blacklist,
            }))
        ));

        // Level 1 pressure notice is ignored; levels 2 and 3 request disconnect.
        let pressure = |level: u8| {
            let mut body = Vec::new();
            body.put_i32_le(7);
            body.put_u8(level);
            Frame {
                uri: PRESSURE_NOTICE,
                status: STATUS_OK,
                body: Bytes::from(body),
            }
        };
        assert!(linkd.check_control_frame(&pressure(1)).is_none());
        assert!(matches!(
            linkd.check_control_frame(&pressure(2)),
            Some(NativeError::LinkdOverloaded { level: 2 })
        ));
        assert!(matches!(
            linkd.check_control_frame(&pressure(3)),
            Some(NativeError::LinkdOverloaded { level: 3 })
        ));

        // Pressured candidates move behind healthy candidates while remaining fallback targets.
        let now = Instant::now();
        let candidates = vec![
            ("164.90.67.6".to_owned(), 54953),
            ("45.249.47.10".to_owned(), 54953),
            ("164.90.64.60".to_owned(), 1299),
        ];
        let pressured = HashMap::from([
            (
                ("164.90.67.6".to_owned(), 54953),
                now + Duration::from_secs(60),
            ),
            (
                ("45.249.47.10".to_owned(), 54953),
                now - Duration::from_secs(1),
            ),
        ]);
        assert_eq!(
            order_candidates_by_pressure(candidates, &pressured, now),
            vec![
                ("45.249.47.10".to_owned(), 54953),
                ("164.90.64.60".to_owned(), 1299),
                ("164.90.67.6".to_owned(), 54953),
            ]
        );
    }

    #[tokio::test]
    async fn connect_guest_preserves_ticket_refused_when_lbs_fallback_fails() {
        let err = Linkd::connect_guest_with(
            Err(NativeError::TicketRefused(
                reqwest::StatusCode::PRECONDITION_FAILED,
            )),
            |_| async { unreachable!() },
            || async { Err(NativeError::Timeout("a BIGO LBS server")) },
        )
        .await
        .err()
        .unwrap();
        assert!(matches!(
            err,
            NativeError::TicketRefused(reqwest::StatusCode::PRECONDITION_FAILED)
        ));

        let err = Linkd::connect_guest_with(
            Err(NativeError::TicketRefused(
                reqwest::StatusCode::PRECONDITION_FAILED,
            )),
            |_| async { unreachable!() },
            || async { Err(NativeError::IpRestricted) },
        )
        .await
        .err()
        .unwrap();
        assert!(matches!(err, NativeError::IpRestricted));
    }

    #[tokio::test]
    async fn answer_frame_fails_immediately_on_server_im_kick() {
        let addr = test_server::spawn_fake_linkd(|frame| {
            (frame.uri == QUERY_USER_LIVE_STATUS)
                .then(|| (IM_KICK, STATUS_OK, 12i16.to_le_bytes().to_vec()))
        })
        .await;
        let route = Route::new(default_client(), None);
        let ticket = Ticket {
            uid: 100_000_001,
            user_name: "guest".to_owned(),
            device_id: "0123456789abcdef0123456789abcdef".to_owned(),
            token: vec![1, 2, 3, 4],
            addresses: Vec::new(),
            kind: ticket::TicketKind::Web,
        };
        let mut linkd = Linkd::connect_to_addr(addr, &route, &ticket).await.unwrap();
        let err = linkd.query_user_live_status(&[10_000]).await.unwrap_err();
        assert!(
            matches!(err, NativeError::Kicked(LinkdKick::Im { cause: 12 })),
            "{err:?}"
        );
    }

    #[tokio::test]
    #[ignore = "signs in to BIGO's Linkd as a guest"]
    async fn a_guest_looks_up_a_live_room() {
        let route = Route::new(default_client(), None);
        let list: Value = route
            .client
            .get("https://ta.bigo.tv/official_website/OInterfaceWeb/vedioList/72")
            .header(reqwest::header::USER_AGENT, DEFAULT_UA)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let rooms = list["data"]["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|room| room["room_id"].as_u64())
            .take(3);

        // A listed room may have ended since.
        for room_id in rooms {
            let ticket = ticket::guest(&route).await.unwrap();
            let linkd = Linkd::connect(&route, &ticket).await.unwrap();
            match linkd.join_channel(room_id).await {
                Err(NativeError::RoomEnded) => continue,
                result => {
                    let channel = result.unwrap();
                    assert_eq!(channel.sid, room_id as u32);
                    assert!(!channel.media_ticket.is_empty());
                    assert!(!channel.audio_servers.is_empty());
                    assert!(!channel.video_servers.is_empty());
                    return;
                }
            }
        }
        panic!("every listed room had ended");
    }
}
