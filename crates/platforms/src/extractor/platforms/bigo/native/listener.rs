//! A signed-in Linkd connection that reports when followed streamers go
//! live.
//!
//! The account follows each streamer and turns on its live notices; BIGO
//! then pushes a notice when one of them starts streaming. A guest cannot
//! follow, so this needs an [`account`](super::ticket::account) ticket, and
//! BIGO's one native session per account means the account must not be
//! signed in to the app at the same time.
//!
//! The caller owns everything around one connection: reconnecting with a
//! fresh ticket, and subscribing streamers not yet confirmed for the account.

use std::collections::HashMap;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::{Buf, BufMut};
use serde_json::Value;
use tokio::sync::oneshot;
use tokio::time::{Instant, sleep_until, timeout};
use tracing::debug;
use url::Url;

use super::linkd::{
    Channel, Frame, JOIN_CHANNEL, JOIN_CHANNEL_ANSWER, Linkd, STATUS_OK, decode_channel_frame,
    get_blob, join_channel_body, take,
};
use super::ticket::Ticket;
use super::{NativeError, Route};

const HEARTBEAT: u32 = 791;
const HEARTBEAT_ANSWER: u32 = 1047;
const FOLLOW: u32 = 845_341;
const FOLLOW_ANSWER: u32 = 845_597;
const LIVE_NOTICE: u32 = 1_007_901;
const LIVE_NOTICE_ANSWER: u32 = 1_008_157;
const LIVE_START_NOTIFY: u32 = 524_823;
const LIVE_START_ACK: u32 = 525_079;
const NEW_LIVE_NOTIFY: u32 = 525_335;

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(20);
/// The connection counts as dead after this long without any frame.
const SILENCE_LIMIT: Duration = Duration::from_secs(60);
/// Bound on BIGO accepting what is queued for it.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// The app id requests carry.
const APP_ID: i32 = 60;
/// Follow results meaning the account follows the streamer: followed now,
/// or already.
const FOLLOWED: [i32; 2] = [0, 8];
/// Maximum number of key-value pairs accepted in a `NEW_LIVE_NOTIFY` map.
const MAX_NOTICE_FIELDS: usize = 4096;
/// Maximum byte length of a public `bigo_id` accepted from a push.
const MAX_BIGO_ID_LEN: usize = 128;
/// Maximum byte length of an avatar URL normalized for notice pairing.
const MAX_AVATAR_URL_LEN: usize = 4096;

/// A signed-in Linkd connection that receives live notices and can multiplex
/// `PJoinChannel2` room lookups over the same session.
pub struct Listener {
    linkd: Linkd,
    seq: u32,
    /// The streamer of each follow or live-notice request still awaiting
    /// its answer, by seq.
    pending: HashMap<u32, u32>,
    /// In-flight `PJoinChannel2` room lookups awaiting their answer, by seq.
    pending_joins: HashMap<u32, (u64, oneshot::Sender<Result<Channel, NativeError>>)>,
    heartbeat_at: Instant,
    last_frame: Instant,
}

/// Identity and avatar clues extracted from a BIGO live-start push
/// (`LIVE_START_NOTIFY` or `NEW_LIVE_NOTIFY`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveNotice {
    /// Streamer's numeric BIGO uid, when present and unambiguous.
    pub uid: Option<u32>,
    /// Streamer's public BIGO id (`bigo_id`), when present and unambiguous.
    pub bigo_id: Option<String>,
    /// Normalized avatar keys (`host + path`, without scheme or query) used
    /// to pair an unnamed push with its companion detailed push or match a
    /// monitored streamer's stored avatar.
    pub avatars: Vec<String>,
    /// Optional `(uri, app_id, seq)` deduplication key when the frame carries
    /// a nonzero sequence number.
    pub dedup_key: Option<(u32, i32, i32)>,
}

impl LiveNotice {
    /// Whether this notice carries an explicit streamer identity (`uid` or
    /// `bigo_id`).
    pub fn is_named(&self) -> bool {
        self.uid.is_some() || self.bigo_id.is_some()
    }
}

/// Normalizes an avatar URL into a stable `host + path` key for comparing
/// avatars across paired BIGO live pushes and stored streamer profiles, which
/// may differ in HTTP/HTTPS scheme or signed query strings.
pub fn normalize_avatar_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_AVATAR_URL_LEN {
        return None;
    }
    let url = Url::parse(trimmed).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let host = url.host_str()?;
    let path = url.path();
    if host.is_empty() || path.is_empty() || path == "/" {
        return None;
    }
    Some(format!("{}{path}", host.to_ascii_lowercase()))
}

/// What a [`Listener`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A followed streamer went live.
    Live(LiveNotice),
    /// BIGO answered [`Listener::subscribe`] for `uid`.
    Subscribed {
        uid: u32,
        result: Result<(), Refusal>,
    },
}

/// A refused subscription, with BIGO's result: `None` when the answer
/// reported a failure or carried no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A guest account gets result 5.
    Follow(Option<i32>),
    LiveNotice(Option<i32>),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (refused, result) = match self {
            Self::Follow(result) => ("follow the streamer", result),
            Self::LiveNotice(result) => ("turn on the streamer's live notices", result),
        };
        match result {
            Some(result) => write!(f, "BIGO refused to {refused} (result {result})"),
            None => write!(f, "BIGO refused to {refused} (no result)"),
        }
    }
}

impl std::error::Error for Refusal {}

impl Listener {
    /// Signs in to Linkd with an account ticket.
    pub async fn connect(route: &Route, ticket: &Ticket) -> Result<Self, NativeError> {
        let linkd = Linkd::connect(route, ticket).await?;
        let now = Instant::now();
        Ok(Self {
            linkd,
            seq: 0,
            pending: HashMap::new(),
            pending_joins: HashMap::new(),
            heartbeat_at: now + HEARTBEAT_INTERVAL,
            last_frame: now,
        })
    }

    /// Queues a `PJoinChannel2` room lookup on this Linkd session. The request
    /// is flushed while [`next_event`](Self::next_event) runs, and its answer
    /// is delivered through `reply`.
    pub fn join_channel(
        &mut self,
        room_id: u64,
        reply: oneshot::Sender<Result<Channel, NativeError>>,
    ) {
        self.pending_joins.retain(|_, (_, tx)| !tx.is_closed());
        let seq = self.next_seq();
        let sid = room_id as u32;
        self.linkd
            .queue(JOIN_CHANNEL, &join_channel_body(seq, self.linkd.uid, sid));
        self.pending_joins.insert(seq, (room_id, reply));
    }

    /// Follows the streamer `uid` and turns on its live notices. The
    /// requests go out while [`next_event`](Self::next_event) runs, and the
    /// outcome arrives as [`Event::Subscribed`].
    pub fn subscribe(&mut self, uid: u32) {
        let seq = self.next_seq();
        let mut body = Vec::with_capacity(36);
        body.put_i32_le(APP_ID);
        body.put_u32_le(seq);
        body.put_u32_le(self.linkd.uid);
        // A list of one streamer.
        body.put_u32_le(1);
        body.put_u32_le(uid);
        body.put_bytes(0, 16);
        self.linkd.queue(FOLLOW, &body);
        self.pending.insert(seq, uid);
    }

    /// The next event. Meanwhile it sends the heartbeat, subscription
    /// requests and push acknowledgements, so the connection only stays
    /// alive while this is awaited. An error means the connection is gone,
    /// with every subscription still awaiting its answer.
    ///
    /// Cancel-safe.
    pub async fn next_event(&mut self) -> Result<Event, NativeError> {
        loop {
            let now = Instant::now();
            if now >= self.heartbeat_at {
                self.pending_joins.retain(|_, (_, tx)| !tx.is_closed());
                let seq = self.next_seq();
                let mut body = Vec::with_capacity(6);
                body.put_i16_le(0);
                body.put_u32_le(seq);
                self.linkd.queue(HEARTBEAT, &body);
                self.heartbeat_at = now + HEARTBEAT_INTERVAL;
            }
            timeout(WRITE_TIMEOUT, self.linkd.flush())
                .await
                .map_err(|_| NativeError::Timeout("Linkd to accept data"))??;

            let heartbeat_at = self.heartbeat_at;
            let silent_at = self.last_frame + SILENCE_LIMIT;
            tokio::select! {
                biased;
                frame = self.linkd.read_frame() => {
                    self.last_frame = Instant::now();
                    if let Some(event) = self.dispatch(frame?) {
                        return Ok(event);
                    }
                }
                () = sleep_until(heartbeat_at) => {}
                () = sleep_until(silent_at) => {
                    return Err(NativeError::Timeout("any frame from Linkd"));
                }
            }
        }
    }

    fn next_seq(&mut self) -> u32 {
        self.seq = self.seq.wrapping_add(1);
        if self.seq == 0 {
            self.seq = 1;
        }
        self.seq
    }

    /// Handles one incoming frame. Every frame goes through here, so pushes
    /// and answers that arrive in any order are all seen. A malformed frame
    /// never ends the connection.
    fn dispatch(&mut self, frame: Frame) -> Option<Event> {
        match frame.uri {
            LIVE_START_NOTIFY => {
                let notice = match LiveStart::decode(&frame.body) {
                    Ok(push) => {
                        self.linkd
                            .queue(LIVE_START_ACK, &push.ack(self.linkd.uid, unix_time()));
                        push.notice
                    }
                    Err(error) => {
                        debug!(%error, "live notice without its header");
                        LiveNotice::default()
                    }
                };
                debug!(
                    uid = ?notice.uid,
                    bigo_id = ?notice.bigo_id,
                    avatars = notice.avatars.len(),
                    "live notice"
                );
                Some(Event::Live(notice))
            }
            NEW_LIVE_NOTIFY => {
                let notice = decode_new_live_notify(&frame.body).unwrap_or_else(|error| {
                    debug!(%error, "new-live notice could not be parsed");
                    LiveNotice::default()
                });
                debug!(
                    uid = ?notice.uid,
                    bigo_id = ?notice.bigo_id,
                    avatars = notice.avatars.len(),
                    "new-live notice"
                );
                Some(Event::Live(notice))
            }
            // App id, seq, uid, result.
            FOLLOW_ANSWER => {
                let (uid, result) = self.answered(&frame, 4, 12)?;
                if !result.is_some_and(|result| FOLLOWED.contains(&result)) {
                    debug!(uid, ?result, status = frame.status, "follow refused");
                    return Some(Event::Subscribed {
                        uid,
                        result: Err(Refusal::Follow(result)),
                    });
                }
                // Live notices apply only to followed streamers.
                let seq = self.next_seq();
                let mut body = Vec::with_capacity(20);
                body.put_i32_le(APP_ID);
                body.put_u32_le(seq);
                body.put_u32_le(self.linkd.uid);
                body.put_u32_le(uid);
                // On.
                body.put_i32_le(1);
                self.linkd.queue(LIVE_NOTICE, &body);
                self.pending.insert(seq, uid);
                None
            }
            // Seq, result.
            LIVE_NOTICE_ANSWER => {
                let (uid, result) = self.answered(&frame, 0, 4)?;
                let result = match result {
                    Some(0) => Ok(()),
                    result => Err(Refusal::LiveNotice(result)),
                };
                debug!(uid, ?result, status = frame.status, "subscription answered");
                Some(Event::Subscribed { uid, result })
            }
            // PJoinChannel2 answer: u16 code, u32 seq, ...
            JOIN_CHANNEL_ANSWER => {
                let seq = frame
                    .body
                    .get(2..6)
                    .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
                    .map(u32::from_le_bytes);
                let Some((room_id, reply)) = seq.and_then(|seq| self.pending_joins.remove(&seq))
                else {
                    debug!(uri = frame.uri, "room lookup answer to nothing pending");
                    return None;
                };
                let channel = decode_channel_frame(&frame, room_id as u32);
                match &channel {
                    Ok(channel) => debug!(room_id, ?channel, "shared Linkd room lookup answered"),
                    Err(error) => debug!(room_id, %error, "shared Linkd room lookup failed"),
                }
                let _ = reply.send(channel);
                None
            }
            HEARTBEAT | HEARTBEAT_ANSWER => None,
            // Log unhandled non-heartbeat Linkd frames (header metadata only,
            // never the payload) so alternate push URIs are visible in debug logs.
            uri => {
                debug!(
                    uri,
                    uri_hex = %format_args!("{uri:#x}"),
                    status = frame.status,
                    len = frame.body.len(),
                    "unhandled Linkd frame"
                );
                None
            }
        }
    }

    /// The streamer a subscription answer is for, no longer pending, and the
    /// answer's result: `None` when the frame reports a failure or is too
    /// short to hold one. `None` overall, ignoring the frame, when its seq is
    /// unreadable or answers nothing pending.
    fn answered(
        &mut self,
        frame: &Frame,
        seq_at: usize,
        result_at: usize,
    ) -> Option<(u32, Option<i32>)> {
        let field = |at: usize| {
            frame
                .body
                .get(at..at + 4)
                .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
        };
        let Some(uid) = field(seq_at)
            .map(u32::from_le_bytes)
            .and_then(|seq| self.pending.remove(&seq))
        else {
            debug!(uri = frame.uri, "answer to nothing pending");
            return None;
        };
        let result = field(result_at)
            .map(i32::from_le_bytes)
            .filter(|_| frame.status == STATUS_OK);
        Some((uid, result))
    }
}

/// A LiveStartNotify push.
struct LiveStart<'a> {
    /// App id, seq and route, which the ack repeats.
    header: &'a [u8],
    notice: LiveNotice,
    message_id: u64,
}

impl<'a> LiveStart<'a> {
    fn decode(mut body: &'a [u8]) -> Result<Self, NativeError> {
        let header = take(&mut body, 12)?;
        let app_id = i32::from_le_bytes(header[0..4].try_into().unwrap_or_default());
        let seq = i32::from_le_bytes(header[4..8].try_into().unwrap_or_default());
        let (mut notice, message_id) = content_fields(get_blob(&mut body)?);
        if seq != 0 {
            notice.dedup_key = Some((LIVE_START_NOTIFY, app_id, seq));
        }
        Ok(Self {
            header,
            notice,
            message_id,
        })
    }

    fn ack(&self, own_uid: u32, now: u32) -> Vec<u8> {
        let mut body = Vec::with_capacity(32);
        body.put_slice(self.header);
        body.put_u32_le(own_uid);
        body.put_u64_le(self.message_id);
        body.put_u32_le(now);
        body
    }
}

/// Decodes a `NEW_LIVE_NOTIFY` (`525335`) frame: `[app_id i32][seq i32]`
/// followed optionally by a string map `[count i32][key blob][val blob]...`.
fn decode_new_live_notify(mut body: &[u8]) -> Result<LiveNotice, NativeError> {
    let app_id = body.try_get_i32_le()?;
    let seq = body.try_get_i32_le()?;
    let mut parser = NoticeParser::default();
    if !body.is_empty() {
        let count = body.try_get_i32_le()?;
        if !(0..=MAX_NOTICE_FIELDS as i32).contains(&count) {
            return Err(NativeError::Protocol(format!(
                "new-live notice field count {count} out of bounds"
            )));
        }
        let mut map = serde_json::Map::with_capacity(count as usize);
        for _ in 0..count {
            let key = get_blob(&mut body)?;
            let value = get_blob(&mut body)?;
            if let (Ok(key), Ok(value)) = (std::str::from_utf8(key), std::str::from_utf8(value)) {
                map.insert(key.to_owned(), Value::String(value.to_owned()));
            }
        }
        parser.read_object(&Value::Object(map));
    }
    let mut notice = parser.finish();
    if seq != 0 {
        notice.dedup_key = Some((NEW_LIVE_NOTIFY, app_id, seq));
    }
    Ok(notice)
}

/// Extracts identity fields, normalized avatars, and the acknowledgement
/// `seqid` from a `LIVE_START_NOTIFY`'s JSON content.
fn content_fields(content: &[u8]) -> (LiveNotice, u64) {
    let Ok(value) = serde_json::from_slice::<Value>(content) else {
        return (LiveNotice::default(), 0);
    };
    let mut parser = NoticeParser::default();
    let message_id = parser.read_object(&value);
    (parser.finish(), message_id)
}

#[derive(Default)]
struct NoticeParser {
    uid: Option<u32>,
    bigo_id: Option<String>,
    avatars: Vec<String>,
    conflict: bool,
}

impl NoticeParser {
    /// Reads explicit identity and avatar fields from a notice JSON object
    /// (including nested `key_reserved`, whether an object or JSON-in-a-string,
    /// and the `uid` query parameter of `bigolive://livevideoshow` in
    /// `key_extra`). Returns `key_reserved.seqid` when present.
    fn read_object(&mut self, value: &Value) -> u64 {
        let Some(object) = value.as_object() else {
            return 0;
        };
        self.read_fields(object);

        if let Some(extra) = object.get("key_extra").and_then(Value::as_str)
            && let Ok(link) = Url::parse(extra)
            && link.scheme() == "bigolive"
            && link.host_str() == Some("livevideoshow")
            && link.username().is_empty()
            && link.password().is_none()
        {
            let mut uids = link
                .query_pairs()
                .filter(|(name, _)| name == "uid")
                .map(|(_, val)| val);
            if let (Some(first), None) = (uids.next(), uids.next())
                && let Ok(uid) = first.trim().parse::<u32>()
            {
                self.add_uid(uid);
            }
        }

        let reserved_owned;
        let reserved = match object.get("key_reserved") {
            Some(Value::String(text)) => {
                reserved_owned = serde_json::from_str::<Value>(text).ok();
                reserved_owned.as_ref().and_then(Value::as_object)
            }
            Some(Value::Object(map)) => Some(map),
            _ => None,
        };
        let Some(reserved) = reserved else {
            return 0;
        };
        self.read_fields(reserved);
        parse_u64(reserved.get("seqid")).unwrap_or(0)
    }

    fn read_fields(&mut self, object: &serde_json::Map<String, Value>) {
        for key in ["uid", "owner_uid"] {
            if let Some(uid) = parse_u64(object.get(key)).and_then(|v| u32::try_from(v).ok()) {
                self.add_uid(uid);
            }
        }
        if let Some(raw) = object.get("bigo_id").and_then(Value::as_str) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && trimmed.len() <= MAX_BIGO_ID_LEN {
                match &self.bigo_id {
                    Some(existing) if !existing.eq_ignore_ascii_case(trimmed) => {
                        self.conflict = true;
                    }
                    Some(_) => {}
                    None => self.bigo_id = Some(trimmed.to_owned()),
                }
            }
        }
        for key in ["avatar", "loc-avatar", "big-loc-avatar", "loc-avatar_2"] {
            if let Some(raw) = object.get(key).and_then(Value::as_str)
                && let Some(normalized) = normalize_avatar_key(raw)
                && !self.avatars.contains(&normalized)
            {
                self.avatars.push(normalized);
            }
        }
    }

    fn add_uid(&mut self, uid: u32) {
        if uid == 0 {
            return;
        }
        match self.uid {
            Some(existing) if existing != uid => self.conflict = true,
            Some(_) => {}
            None => self.uid = Some(uid),
        }
    }

    fn finish(self) -> LiveNotice {
        if self.conflict {
            LiveNotice::default()
        } else {
            LiveNotice {
                uid: self.uid,
                bigo_id: self.bigo_id,
                avatars: self.avatars,
                dedup_key: None,
            }
        }
    }
}

fn parse_u64(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn unix_time() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as u32)
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::*;

    fn listener() -> Listener {
        let now = Instant::now();
        Listener {
            linkd: Linkd::unconnected(100_000_001),
            seq: 0,
            pending: HashMap::new(),
            pending_joins: HashMap::new(),
            heartbeat_at: now + HEARTBEAT_INTERVAL,
            last_frame: now,
        }
    }

    fn frame(uri: u32, status: u16, fields: &[i64]) -> Frame {
        let mut body = Vec::new();
        for &field in fields {
            body.put_u32_le(field as u32);
        }
        Frame {
            uri,
            status,
            body: Bytes::from(body),
        }
    }

    #[test]
    fn a_followed_streamer_then_gets_live_notices() {
        let mut listener = listener();
        for uid in [3_000_000_123, 200_000_002, 200_000_003, 200_000_004] {
            listener.subscribe(uid);
        }
        let refused = |uid, result| {
            Some(Event::Subscribed {
                uid,
                result: Err(Refusal::Follow(result)),
            })
        };

        // Follow answers: app id, seq, uid, result. "Already following"
        // counts as followed.
        let follow = |seq, result| frame(FOLLOW_ANSWER, 200, &[60, seq, 100_000_001, result]);
        assert_eq!(listener.dispatch(follow(1, 8)), None);
        assert_eq!(
            listener.dispatch(follow(2, 5)),
            refused(200_000_002, Some(5))
        );
        // An answer without a result, or with a failure status, is a
        // refusal; a stray short answer is ignored.
        let short = frame(FOLLOW_ANSWER, 200, &[60, 3]);
        assert_eq!(listener.dispatch(short), refused(200_000_003, None));
        let failed = frame(FOLLOW_ANSWER, 500, &[60, 4, 100_000_001, 0]);
        assert_eq!(listener.dispatch(failed), refused(200_000_004, None));
        assert_eq!(listener.dispatch(frame(LIVE_NOTICE_ANSWER, 200, &[])), None);

        // The live-notice request went out as seq 5; its answer is seq,
        // result.
        assert_eq!(
            listener.dispatch(frame(LIVE_NOTICE_ANSWER, 200, &[5, 0])),
            Some(Event::Subscribed {
                uid: 3_000_000_123,
                result: Ok(()),
            })
        );
    }

    #[test]
    fn a_live_start_push_names_its_streamer_and_is_acknowledged() {
        // The shape of a captured push, with every id, name and URL replaced.
        // The header values are made up.
        let content = r#"{"key_extra":"bigolive://livevideoshow?roomid=7000000000000000001&uid=3000000123","key_msg":"ID:100200300, Hello","key_push_id":2,"key_push_type":1,"key_reserved":{"is_model":1,"k_model":{"@hostname":"Host","@location":"","@title":""},"loc-avatar":"https://esx.bigo.sg/avatar.jpg","owner_uid":3000000123,"seqid":"12345678901234567890","txt_type":1000000000000000001,"poster_uid":3000000123,"poster_nickname":"Host","key_show_type":"8","channelId":"live","pri":"normal","tag":"-1"},"key_sound":"","key_title":"Host 正在直播中"}"#;
        let mut body = Vec::new();
        body.put_i32_le(60);
        body.put_i32_le(7);
        body.put_i32_le(3);
        body.put_u16_le(content.len() as u16);
        body.put_slice(content.as_bytes());

        let push = LiveStart::decode(&body).unwrap();
        assert_eq!(push.notice.uid, Some(3_000_000_123));
        assert_eq!(push.notice.avatars, ["esx.bigo.sg/avatar.jpg"]);
        assert_eq!(push.notice.dedup_key, Some((LIVE_START_NOTIFY, 60, 7)));
        // Either source names the streamer on its own.
        for source in [
            r#""owner_uid":3000000123,"#,
            r#""key_extra":"bigolive://livevideoshow?roomid=7000000000000000001&uid=3000000123","#,
        ] {
            let (notice, _) = content_fields(content.replace(source, "").as_bytes());
            assert_eq!(notice.uid, Some(3_000_000_123), "without {source}");
        }

        let mut ack = Vec::new();
        ack.put_slice(&body[..12]);
        ack.put_u32_le(100_000_001);
        ack.put_u64_le(12_345_678_901_234_567_890);
        ack.put_u32_le(1_795_000_000);
        assert_eq!(push.ack(100_000_001, 1_795_000_000), ack);
    }

    fn join_answer_body(code: u16, seq: u32, sid: u32) -> Bytes {
        let mut body = Vec::new();
        body.put_u16_le(code);
        body.put_u32_le(seq);
        if code == 200 {
            body.put_u32_le(100_000_001); // source
            body.put_u32_le(sid);
            body.put_u32_le(100_000_001); // viewer uid
            body.put_u16_le(4);
            body.put_slice(b"tick");
            body.put_u32_le(1_700_000_000); // timestamp
            body.put_u32_le(0);
            // 1 audio server, 1 video server
            for ip in [[1, 2, 3, 4], [5, 6, 7, 8]] {
                body.put_u32_le(1);
                body.put_slice(&ip);
                body.put_u32_le(1);
                body.put_u16_le(443);
                body.put_u32_le(0);
            }
        }
        Bytes::from(body)
    }

    #[test]
    fn join_channel_multiplexes_answers_by_seq_and_validates_status_and_sid() {
        let mut listener = listener();
        let (tx1, mut rx1) = oneshot::channel();
        let (tx2, mut rx2) = oneshot::channel();
        let (tx3, mut rx3) = oneshot::channel();
        let (tx4, mut rx4) = oneshot::channel();
        let (tx_dropped, rx_dropped) = oneshot::channel();

        // seq 1..=5
        listener.join_channel(0x1_0000_0000 | 11, tx1);
        listener.join_channel(0x1_0000_0000 | 22, tx2);
        listener.join_channel(0x1_0000_0000 | 33, tx3);
        listener.join_channel(0x1_0000_0000 | 44, tx4);
        listener.join_channel(0x1_0000_0000 | 55, tx_dropped);
        drop(rx_dropped);

        // Next join_channel prunes the dropped receiver (seq 5) before inserting seq 6.
        let (tx6, mut rx6) = oneshot::channel();
        listener.join_channel(0x1_0000_0000 | 66, tx6);
        assert!(!listener.pending_joins.contains_key(&5));

        // Stray seq is ignored without error.
        assert_eq!(
            listener.dispatch(Frame {
                uri: JOIN_CHANNEL_ANSWER,
                status: STATUS_OK,
                body: join_answer_body(200, 999, 11),
            }),
            None
        );

        // Out-of-order answers match their callers by seq.
        assert_eq!(
            listener.dispatch(Frame {
                uri: JOIN_CHANNEL_ANSWER,
                status: STATUS_OK,
                body: join_answer_body(404, 2, 22),
            }),
            None
        );
        assert!(matches!(
            rx2.try_recv().unwrap(),
            Err(NativeError::RoomEnded)
        ));

        assert_eq!(
            listener.dispatch(Frame {
                uri: JOIN_CHANNEL_ANSWER,
                status: STATUS_OK,
                body: join_answer_body(200, 1, 11),
            }),
            None
        );
        let channel = rx1.try_recv().unwrap().unwrap();
        assert_eq!(channel.sid, 11);
        assert_eq!(channel.media_ticket.as_ref(), b"tick");

        // Non-200 Linkd frame status rejects the lookup.
        assert_eq!(
            listener.dispatch(Frame {
                uri: JOIN_CHANNEL_ANSWER,
                status: 500,
                body: join_answer_body(200, 3, 33),
            }),
            None
        );
        assert!(matches!(
            rx3.try_recv().unwrap(),
            Err(NativeError::Rejected { result: 500, .. })
        ));

        // Mismatched sid is a protocol error.
        assert_eq!(
            listener.dispatch(Frame {
                uri: JOIN_CHANNEL_ANSWER,
                status: STATUS_OK,
                body: join_answer_body(200, 4, 999),
            }),
            None
        );
        assert!(matches!(
            rx4.try_recv().unwrap(),
            Err(NativeError::Protocol(_))
        ));

        // Dropping the listener notifies remaining waiters immediately.
        drop(listener);
        assert!(rx6.try_recv().is_err());
    }

    fn new_live_frame(app_id: i32, seq: i32, fields: &[(&str, &str)]) -> Frame {
        let mut body = Vec::new();
        body.put_i32_le(app_id);
        body.put_i32_le(seq);
        body.put_i32_le(fields.len() as i32);
        for (key, value) in fields {
            body.put_u16_le(key.len() as u16);
            body.put_slice(key.as_bytes());
            body.put_u16_le(value.len() as u16);
            body.put_slice(value.as_bytes());
        }
        Frame {
            uri: NEW_LIVE_NOTIFY,
            status: STATUS_OK,
            body: Bytes::from(body),
        }
    }

    #[test]
    fn new_live_notify_extracts_fields_normalizes_avatars_and_rejects_conflicts() {
        let mut listener = listener();

        let avatar_only = new_live_frame(
            60,
            42,
            &[
                (
                    "loc-avatar",
                    "http://ESX.BIGO.SG/g/2026/host.jpg?sign=aaa&exp=1",
                ),
                (
                    "avatar",
                    "https://esx.bigo.sg/g/2026/host.jpg?sign=bbb&exp=2",
                ),
            ],
        );
        assert_eq!(
            listener.dispatch(avatar_only),
            Some(Event::Live(LiveNotice {
                uid: None,
                bigo_id: None,
                avatars: vec!["esx.bigo.sg/g/2026/host.jpg".to_owned()],
                dedup_key: Some((NEW_LIVE_NOTIFY, 60, 42)),
            }))
        );

        let with_reserved = new_live_frame(
            60,
            43,
            &[
                ("bigo_id", "  Host_123 "),
                ("key_reserved", r#"{"owner_uid":"908117924"}"#),
            ],
        );
        assert_eq!(
            listener.dispatch(with_reserved),
            Some(Event::Live(LiveNotice {
                uid: Some(908_117_924),
                bigo_id: Some("Host_123".to_owned()),
                avatars: Vec::new(),
                dedup_key: Some((NEW_LIVE_NOTIFY, 60, 43)),
            }))
        );

        // Conflicting uids discard identity and avatars rather than trusting either.
        let conflicting = new_live_frame(
            60,
            44,
            &[
                ("uid", "111"),
                ("owner_uid", "222"),
                ("avatar", "https://esx.bigo.sg/g/2026/host.jpg"),
            ],
        );
        assert_eq!(
            listener.dispatch(conflicting),
            Some(Event::Live(LiveNotice {
                uid: None,
                bigo_id: None,
                avatars: Vec::new(),
                dedup_key: Some((NEW_LIVE_NOTIFY, 60, 44)),
            }))
        );

        // A malformed NEW_LIVE_NOTIFY still emits a generic live signal safely.
        let malformed = Frame {
            uri: NEW_LIVE_NOTIFY,
            status: STATUS_OK,
            body: Bytes::from_static(&[1, 2]),
        };
        assert_eq!(
            listener.dispatch(malformed),
            Some(Event::Live(LiveNotice::default()))
        );
    }
}
