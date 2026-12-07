//! Linkd, BIGO's app service: an encrypted TCP connection the app signs in
//! on. A guest login looks up a room's media servers
//! ([`Linkd::join_channel`]); the listener keeps a signed-in one open.
//!
//! Every frame is `[len u32][uri u32][status u16][body]`, little-endian, with
//! `len` counting the whole frame. A connection starts with a key exchange:
//! the client sends an ephemeral RSA-512 public key, and the server answers
//! with an RC4 session key encrypted to it. Each direction then runs its own
//! RC4 keystream from that key.

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use bytes::{Buf, BufMut, Bytes, BytesMut, TryGetError};
use num_bigint::BigUint;
use rand::RngExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;
use tracing::{debug, warn};
use url::Url;

use super::ticket::Ticket;
use super::{NativeError, Route};
use crate::danmaku::proxy::BoxedTransport;

/// Fallback Linkd addresses tried after any valid endpoints advertised in
/// `getWebSocketLink`'s `wssLinkd` list.
const ADDRESSES: [(&str, u16); 2] = [("164.90.67.6", 54953), ("164.90.64.60", 1299)];
/// Maximum number of advertised `wssLinkd` endpoints accepted before fallbacks.
const MAX_ADVERTISED_ADDRESSES: usize = 4;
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

const KEY_REQUEST: u32 = 5636;
const KEY_ANSWER: u32 = 5892;
const PREPARE_LOGIN: u32 = 512_279;
const PREPARE_LOGIN_ANSWER: u32 = 512_535;
const LOGIN: u32 = 512_791;
const LOGIN_ANSWER: u32 = 513_047;
pub(super) const JOIN_CHANNEL: u32 = 5064;
pub(super) const JOIN_CHANNEL_ANSWER: u32 = 1224;

/// Prepare-login result for a refused native login; see
/// [`NativeError::IpRestricted`].
const IP_RESTRICTED: i32 = 10;
/// The app state prepare-login reports.
const FOREGROUND: i16 = 0;
/// The client type prepare-login reports.
const CLIENT_TYPE: i8 = 1;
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
}

/// A frame as received.
pub(super) struct Frame {
    pub(super) uri: u32,
    /// [`STATUS_OK`] unless the request it answers failed.
    pub(super) status: u16,
    pub(super) body: Bytes,
}

impl Linkd {
    /// Signs in with `ticket` at the first address that accepts it. Valid
    /// addresses advertised in the ticket are tried before the fallback list.
    /// An address that is unreachable, times out, fails the binary handshake,
    /// or answers [`NativeError::IpRestricted`] moves on to the next; an
    /// explicit login rejection ends the attempt. When one address answered
    /// `IpRestricted` and the rest could not be reached, that is the error.
    pub async fn connect(route: &Route, ticket: &Ticket) -> Result<Self, NativeError> {
        let candidates = linkd_candidates(&ticket.addresses);
        let mut iter = candidates.iter();
        let Some((first_host, first_port)) = iter.next() else {
            return Err(NativeError::Protocol("no Linkd address available".into()));
        };
        let mut result = Self::connect_to((first_host, *first_port), route, ticket).await;
        let mut restricted = false;
        for (host, port) in iter {
            match result {
                Err(NativeError::IpRestricted) => restricted = true,
                Err(NativeError::Io(_) | NativeError::Timeout(_) | NativeError::Protocol(_)) => {}
                _ => break,
            }
            result = Self::connect_to((host, *port), route, ticket).await;
        }
        let final_result = match result {
            Err(NativeError::Io(_) | NativeError::Timeout(_) | NativeError::Protocol(_))
                if restricted =>
            {
                Err(NativeError::IpRestricted)
            }
            result => result,
        };
        if let Err(ref error) = final_result {
            warn!(
                tried = candidates.len(),
                %error,
                "BIGO Linkd login failed"
            );
        }
        final_result
    }

    async fn connect_to(
        (host, port): (&str, u16),
        route: &Route,
        ticket: &Ticket,
    ) -> Result<Self, NativeError> {
        let result = timeout(LOGIN_TIMEOUT, Self::log_in(host, port, route, ticket))
            .await
            .unwrap_or(Err(NativeError::Timeout("the Linkd login")));
        match &result {
            Ok(_) => debug!(host, port, uid = ticket.uid, "signed in to Linkd"),
            Err(error) => debug!(host, port, %error, "Linkd login failed"),
        }
        result
    }

    async fn log_in(
        host: &str,
        port: u16,
        route: &Route,
        ticket: &Ticket,
    ) -> Result<Self, NativeError> {
        let mut io = route.open(host, port).await?;
        let key = exchange_keys(&mut io).await?;
        let mut linkd = Self {
            io,
            send: Rc4::new(&key),
            recv: Rc4::new(&key),
            input: BytesMut::new(),
            output: BytesMut::new(),
            uid: ticket.uid,
        };

        linkd.queue(PREPARE_LOGIN, &prepare_login_body(ticket));
        let mut answer = &linkd.answer(PREPARE_LOGIN_ANSWER, |_| true).await?[..];
        // The uid, then the result.
        answer.try_get_u32_le()?;
        match answer.try_get_i32_le()? {
            200 => {}
            IP_RESTRICTED => return Err(NativeError::IpRestricted),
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
        let mut answer = &linkd.answer(LOGIN_ANSWER, |_| true).await?[..];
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
        let seq = loop {
            let candidate = rand::rng().random::<u32>();
            if candidate != 0 {
                break candidate;
            }
        };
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

    /// Writes the queued requests, then reads frames until one with `uri`
    /// whose body `matches` arrives, dropping the others.
    async fn answer(
        &mut self,
        uri: u32,
        matches: impl Fn(&[u8]) -> bool,
    ) -> Result<Bytes, NativeError> {
        Ok(self.answer_frame(uri, matches).await?.body)
    }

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
    put_blob(&mut body, b"0");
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
    body.put_i8(CLIENT_TYPE);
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
            && let Some(valid) = valid_hls_url(text)
        {
            hls_url = Some(valid);
        }
    }
    hls_url
}

fn valid_hls_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).ok()?;
    if matches!(parsed.scheme(), "http" | "https") && parsed.has_host() {
        Some(trimmed.to_owned())
    } else {
        None
    }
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
        }
    }
}

/// Builds the ordered, deduplicated Linkd candidate list: valid advertised
/// `wssLinkd` endpoints first (up to [`MAX_ADVERTISED_ADDRESSES`]), followed
/// by the built-in fallback [`ADDRESSES`].
fn linkd_candidates(advertised: &[String]) -> Vec<(String, u16)> {
    let mut seen = HashSet::new();
    let mut result =
        Vec::with_capacity(advertised.len().min(MAX_ADVERTISED_ADDRESSES) + ADDRESSES.len());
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
    for &(host, port) in &ADDRESSES {
        let addr = (host.to_owned(), port);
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
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_public_ip(ip) {
            return None;
        }
        return Some((ip.to_string(), port));
    }
    if is_allowed_bigo_host(host) {
        return Some((host.trim_end_matches('.').to_ascii_lowercase(), port));
    }
    None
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
    fn linkd_candidates_prefers_valid_public_advertised_addresses_and_keeps_fallbacks() {
        let advertised: Vec<String> = [
            "/164.90.64.60:1299", // valid public IP with leading slash (duplicates fallback)
            "203.0.113.10:54953", // RFC 5737 documentation IP -> rejected
            "127.0.0.1:54953",    // loopback -> rejected
            "10.0.0.1:54953",     // private -> rejected
            "169.254.169.254:80", // link-local / IMDS -> rejected
            "100.64.0.1:54953",   // CGNAT -> rejected
            "[::ffff:127.0.0.1]:54953", // IPv4-mapped loopback -> rejected
            "internal.corp:54953", // arbitrary hostname -> rejected
            "wss://164.90.67.6:54953", // URL scheme -> rejected
            "1.1.1.1:0",          // port 0 -> rejected
            "45.249.47.10:54953", // valid public IP
            "linkd.bigo.tv:54953", // valid BIGO hostname
            "/45.249.47.10:54953", // duplicate -> skipped
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();

        assert_eq!(
            linkd_candidates(&advertised),
            vec![
                ("164.90.64.60".to_owned(), 1299),
                ("45.249.47.10".to_owned(), 54953),
                ("linkd.bigo.tv".to_owned(), 54953),
                ("164.90.67.6".to_owned(), 54953),
            ]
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
