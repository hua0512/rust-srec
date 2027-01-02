//! Recording a room natively: a guest ticket, a Linkd room lookup, then the
//! room's video and audio from its media servers, as one FLV stream.

use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::pin::Pin;
use std::sync::LazyLock;
use std::time::Duration;

use ::flv::FlvData;
use bytes::Bytes;
use futures::Stream;
use futures::future::BoxFuture;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use tokio::time::{Instant, Sleep, sleep, sleep_until, timeout};
use tracing::{debug, info, warn};
use url::Url;

use super::depacketize::{VideoDepacketizer, audio_frames};
use super::flv::Muxer;
use super::linkd::{Channel, MediaServer};
use super::media::{MediaConnection, Track};
use super::{NativeError, Route};

/// Bound on reaching both media servers and logging in. The room lookup's
/// media ticket is only accepted for a few seconds (2 s to 5 s seen).
const MEDIA_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// A connection must deliver a keyframe this soon.
const KEYFRAME_TIMEOUT: Duration = Duration::from_secs(12);
/// After that, it fails when this long passes without video written.
const VIDEO_TIMEOUT: Duration = Duration::from_secs(20);
/// How long the start of the stream waits for audio after the first
/// keyframe, so that a room with audio starts with both sequence headers. A
/// room without audio is recorded without it.
const AUDIO_WAIT: Duration = Duration::from_secs(2);
const MAX_RECONNECTS: u32 = 3;
/// The wait before each reconnect but the first, which goes out at once:
/// usually the room is still live, and every second here is lost video.
const RECONNECT_DELAY: Duration = Duration::from_secs(2);
/// The least time between two reconnects of the audio alone. The first goes
/// out at once.
const AUDIO_RECONNECT_INTERVAL: Duration = Duration::from_secs(10);
/// A connection that has delivered media this long restores the reconnects,
/// so that a room whose connections start and then die runs out of them.
const HEALTHY_AFTER: Duration = Duration::from_secs(30);
/// How long a broadcaster whose native recording failed is left to the web
/// stream, unless the profile reads offline first. A failure before the
/// media became stable tends to repeat for the whole broadcast (an
/// unsupported codec, servers that send no video), and each attempt costs up
/// to a minute of recording; a passing problem gets the native stream again
/// soon, and the broadcaster's next stream gets it at once.
const FAILURE_MEMORY: Duration = Duration::from_secs(30 * 60);

/// Broadcasters whose last native recording failed before its media became
/// stable, by owner uid, with when it failed.
static FAILED_OWNERS: LazyLock<Mutex<FxHashMap<u32, std::time::Instant>>> =
    LazyLock::new(Mutex::default);

/// Whether a native recording of `owner_uid`'s stream failed in the last 30
/// minutes before its media became stable.
pub(crate) fn recently_failed(owner_uid: u32) -> bool {
    FAILED_OWNERS
        .lock()
        .get(&owner_uid)
        .is_some_and(|at| at.elapsed() < FAILURE_MEMORY)
}

pub(crate) fn remember_failure(owner_uid: u32) {
    let mut owners = FAILED_OWNERS.lock();
    owners.retain(|_, at| at.elapsed() < FAILURE_MEMORY);
    owners.insert(owner_uid, std::time::Instant::now());
}

/// Forgets a failed native recording of `owner_uid`'s stream, so that the
/// next one is recorded natively again.
pub(crate) fn forget_failure(owner_uid: u32) {
    FAILED_OWNERS.lock().remove(&owner_uid);
}

/// A room to record natively, written as the stream URL
/// `bigo://room/<room id>?uid=<owner uid>`. No HTTP client can open that URL;
/// only [`open`] records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeRoom {
    pub room_id: u64,
    pub owner_uid: u32,
}

impl NativeRoom {
    pub fn url(&self) -> String {
        format!("bigo://room/{}?uid={}", self.room_id, self.owner_uid)
    }

    /// The room a native stream URL names; `None` for any other URL.
    pub fn parse(url: &str) -> Option<Self> {
        if !url.starts_with("bigo://") {
            return None;
        }
        let url = Url::parse(url).ok()?;
        if url.host_str() != Some("room") {
            return None;
        }
        let room_id = url.path().strip_prefix('/')?.parse::<u64>().ok()?;
        let owner_uid = url
            .query_pairs()
            .find(|(key, _)| key == "uid")?
            .1
            .parse::<u32>()
            .ok()?;
        (room_id != 0 && owner_uid != 0).then_some(Self { room_id, owner_uid })
    }
}

/// What a room lookup says about recording a room natively.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomKind {
    /// A single host, with video and audio servers: recordable.
    Host,
    /// Several hosts share the room. Their mixed picture is only on the web.
    MultiGuest,
    /// The lookup lists no video or no audio servers.
    NoMedia,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RoomProbe {
    pub(crate) kind: RoomKind,
    pub(crate) hls_url: Option<String>,
}

pub(crate) fn room_kind(channel: &Channel) -> RoomKind {
    if channel.video_servers.is_empty() || channel.audio_servers.is_empty() {
        RoomKind::NoMedia
    } else if channel.multi_guest() {
        RoomKind::MultiGuest
    } else {
        RoomKind::Host
    }
}

pub(crate) fn room_probe(channel: Channel) -> RoomProbe {
    RoomProbe {
        kind: room_kind(&channel),
        hls_url: channel.hls_url,
    }
}

/// Looks up `room_id` on `route`, preferring a connected shared Linkd session
/// before falling back to a guest login. A room that has ended is
/// [`NativeError::RoomEnded`].
pub async fn probe(room_id: u64, route: &Route) -> Result<RoomKind, NativeError> {
    let channel = route.join_channel(room_id).await?;
    Ok(room_kind(&channel))
}

/// Looks up `room_id` using a fresh guest Linkd login on `route`.
pub(crate) async fn probe_guest(room_id: u64, route: &Route) -> Result<RoomProbe, NativeError> {
    let channel = route.join_channel_guest(room_id).await?;
    Ok(room_probe(channel))
}

/// Records the room `room_id` of the streamer `owner_uid` as FLV.
///
/// The stream starts with the FLV header, which announces audio and video.
/// Each media connection must deliver a keyframe within 12 s, and then
/// video at least every 20 s; audio is written whenever it comes. When the
/// media drops, stalls or is refused, the stream reconnects up to 3 times,
/// at once and then 2 s apart, each time doing a fresh room lookup (reusing a
/// cached 1080p guest ticket when available), and continues as the same FLV
/// stream, its video at the next keyframe; 30 s of media restore the reconnects. Packets that cannot be
/// read are skipped.
///
/// When only the audio drops or stalls while video is being written, the
/// audio alone reconnects, at once and then every 10 s for as long as the
/// video runs, so the video has no gap.
///
/// It ends without an error when the room ends, and when a stream that once
/// had 30 s of media runs out of reconnects on a timeout: after a broadcast
/// ends, BIGO keeps answering the room lookup for about 45 s while its
/// servers send nothing. Otherwise it ends after its first error that is not
/// retried. An error before 30 s of media leaves the broadcaster to the web
/// stream for up to 30 minutes.
pub fn open(
    room_id: u64,
    owner_uid: u32,
    route: Route,
) -> impl Stream<Item = Result<FlvData, NativeError>> + Send + 'static {
    let recorder = Recorder::new(room_id, owner_uid, route);
    futures::stream::unfold(recorder, |mut recorder| async move {
        let item = recorder.next().await?;
        Some((item, recorder))
    })
}

struct Recorder {
    room_id: u64,
    owner_uid: u32,
    route: Route,
    muxer: Muxer,
    session: Option<Session>,
    /// Whether the stream has started. Until then the output is held, so
    /// that a failed start yields nothing.
    started: bool,
    held: Vec<FlvData>,
    output: VecDeque<FlvData>,
    /// Connection attempts, which pick the servers.
    connects: usize,
    reconnects: u32,
    /// Whether a connection has delivered media for [`HEALTHY_AFTER`].
    stable: bool,
    done: bool,
}

/// One pair of media connections.
struct Session {
    video: MediaConnection,
    audio: Audio,
    /// The earliest start of the next reconnect of the audio alone.
    audio_reconnect_at: Instant,
    depacketizer: VideoDepacketizer,
    startup: Startup,
    /// The muxer's video frame count when this session last wrote one.
    video_frames: u64,
    /// When this session fails unless it writes video.
    video_deadline: Instant,
    /// Fires at the next deadline: the video deadline, or the end of the
    /// wait for audio. It lasts as long as the session, so that a packet
    /// costs no new timer.
    deadline: Pin<Box<Sleep>>,
    /// When this session will have delivered media long enough to restore
    /// the reconnects.
    healthy_at: Option<Instant>,
}

/// A session's audio connection.
enum Audio {
    Connected(MediaConnection),
    /// Being replaced while the video runs on.
    Reconnecting(BoxFuture<'static, Result<MediaConnection, NativeError>>),
}

impl Audio {
    /// The next audio packet, once connected. After an error the audio must
    /// be replaced.
    ///
    /// Cancel-safe.
    async fn next_packet(&mut self) -> Result<Bytes, NativeError> {
        loop {
            match self {
                Self::Connected(connection) => return connection.next_packet().await,
                Self::Reconnecting(connect) => *self = Self::Connected(connect.await?),
            }
        }
    }
}

/// What a session waits for.
#[derive(Clone, Copy)]
enum Startup {
    /// A keyframe, by the video deadline.
    Keyframe,
    /// Audio, before the stream starts; without it the stream starts anyway.
    Audio(Instant),
    Done,
}

enum Received {
    Video(Bytes),
    Audio(Bytes),
}

/// How the stream goes on after an error.
#[derive(Debug)]
enum AfterError {
    Reconnect,
    End,
    Fail(NativeError),
}

impl Recorder {
    fn new(room_id: u64, owner_uid: u32, route: Route) -> Self {
        Self {
            room_id,
            owner_uid,
            route,
            muxer: Muxer::default(),
            session: None,
            started: false,
            held: Vec::new(),
            output: VecDeque::new(),
            connects: 0,
            reconnects: 0,
            stable: false,
            done: false,
        }
    }

    async fn next(&mut self) -> Option<Result<FlvData, NativeError>> {
        loop {
            if let Some(data) = self.output.pop_front() {
                return Some(Ok(data));
            }
            if self.done {
                return None;
            }
            let Err(error) = self.step().await else {
                continue;
            };
            self.session = None;
            match self.after_error(error) {
                AfterError::Reconnect if self.reconnects == 1 => {}
                AfterError::Reconnect => sleep(RECONNECT_DELAY).await,
                AfterError::End => {
                    if self.started {
                        let mut tail = Vec::new();
                        self.muxer.finish(&mut tail);
                        self.output.extend(tail);
                    }
                    self.done = true;
                }
                AfterError::Fail(error) => {
                    self.done = true;
                    return Some(Err(error));
                }
            }
        }
    }

    fn after_error(&mut self, error: NativeError) -> AfterError {
        match error {
            NativeError::RoomEnded => {
                debug!(room_id = self.room_id, "room ended");
                AfterError::End
            }
            error if is_transient(&error) && self.reconnects < MAX_RECONNECTS => {
                self.reconnects += 1;
                warn!(
                    room_id = self.room_id,
                    %error,
                    attempt = self.reconnects,
                    "native stream interrupted; reconnecting"
                );
                if !self.started {
                    // Nothing went out yet, so start over cleanly.
                    self.muxer = Muxer::default();
                    self.held.clear();
                }
                AfterError::Reconnect
            }
            error @ NativeError::Timeout(_) if self.stable => {
                info!(
                    room_id = self.room_id,
                    %error,
                    "native stream out of reconnects; taking it as the end of the broadcast"
                );
                AfterError::End
            }
            error => {
                if !self.stable {
                    remember_failure(self.owner_uid);
                }
                AfterError::Fail(error)
            }
        }
    }

    /// Connects if needed, then handles one packet.
    async fn step(&mut self) -> Result<(), NativeError> {
        let session = match &mut self.session {
            Some(session) => session,
            None => {
                let session = self.connect().await?;
                self.session.insert(session)
            }
        };

        let deadline = match session.startup {
            Startup::Audio(at) => at.min(session.video_deadline),
            Startup::Keyframe | Startup::Done => session.video_deadline,
        };
        if session.deadline.deadline() != deadline {
            session.deadline.as_mut().reset(deadline);
        }
        let received = tokio::select! {
            packet = session.video.next_packet() => Some(Received::Video(packet?)),
            packet = session.audio.next_packet() => match packet {
                Ok(packet) => Some(Received::Audio(packet)),
                Err(error) if matches!(session.startup, Startup::Done) => {
                    self.reconnect_audio(error);
                    return Ok(());
                }
                Err(error) => return Err(error),
            },
            () = &mut session.deadline => None,
        };
        // Read once for the whole step: on some machines a clock read is a
        // system call.
        let now = Instant::now();

        let mut tags = Vec::new();
        match received {
            None => match session.startup {
                Startup::Keyframe => return Err(NativeError::Timeout("a keyframe")),
                _ if now >= session.video_deadline => {
                    return Err(NativeError::Timeout("video"));
                }
                _ => {
                    debug!(room_id = self.room_id, "no audio yet; starting without it");
                    session.startup = Startup::Done;
                }
            },
            Some(Received::Video(packet)) => {
                let mut frames = Vec::new();
                session.depacketizer.push(packet, &mut frames)?;
                for frame in frames {
                    self.muxer.push_video(frame, &mut tags)?;
                }
            }
            Some(Received::Audio(packet)) => {
                for frame in audio_frames(&packet, self.owner_uid)? {
                    self.muxer.push_audio(frame, &mut tags)?;
                }
            }
        }

        if self.muxer.video_frames() > session.video_frames {
            session.video_frames = self.muxer.video_frames();
            session.video_deadline = now + VIDEO_TIMEOUT;
            // The muxer starts a session's video at a keyframe.
            if let Startup::Keyframe = session.startup {
                session.healthy_at = Some(now + HEALTHY_AFTER);
                session.startup = if self.started {
                    Startup::Done
                } else {
                    Startup::Audio(now + AUDIO_WAIT)
                };
            }
        }
        if let Startup::Audio(_) = session.startup
            && self.muxer.has_audio()
        {
            session.startup = Startup::Done;
        }
        if session.healthy_at.is_some_and(|at| now >= at) {
            session.healthy_at = None;
            self.reconnects = 0;
            if !self.stable {
                self.stable = true;
                forget_failure(self.owner_uid);
            }
        }
        if !self.started && matches!(session.startup, Startup::Done) {
            self.started = true;
            self.output.extend(self.held.drain(..));
        }
        if self.started {
            self.output.extend(tags);
        } else {
            self.held.extend(tags);
        }
        Ok(())
    }

    /// A room lookup (reusing a connected shared Linkd session when its uid is
    /// in BIGO's 1080p bucket, otherwise a cached `uid % 10 >= 5` guest login),
    /// then both media servers.
    async fn connect(&mut self) -> Result<Session, NativeError> {
        let channel = self.route.join_channel_for_video(self.room_id).await?;
        // The media ticket is accepted for a few seconds from here. A server
        // that fails is not retried on this ticket; the next attempt rotates.
        let attempt = self.connects;
        self.connects += 1;
        let (Some(video_server), Some(audio_server)) = (
            pick(&channel.video_servers, attempt),
            pick(&channel.audio_servers, attempt),
        ) else {
            return Err(NativeError::Unsupported(
                "a room without TCP video or audio servers",
            ));
        };
        let (video, audio) = timeout(
            MEDIA_CONNECT_TIMEOUT,
            futures::future::try_join(
                MediaConnection::connect(
                    Track::Video,
                    video_server,
                    &channel,
                    self.owner_uid,
                    &self.route,
                ),
                MediaConnection::connect(
                    Track::Audio,
                    audio_server,
                    &channel,
                    self.owner_uid,
                    &self.route,
                ),
            ),
        )
        .await
        .map_err(|_| NativeError::Timeout("the media servers"))??;
        self.muxer.wait_for_keyframe();
        Ok(Session::new(
            video,
            audio,
            self.owner_uid,
            self.muxer.video_frames(),
        ))
    }

    /// Replaces the session's audio connection after `error`. The video runs
    /// on: BIGO's servers keep a viewer's video going when another audio
    /// connection opens, whether the lookup gives the same viewer id or a
    /// new one.
    fn reconnect_audio(&mut self, error: NativeError) {
        let Some(session) = &mut self.session else {
            return;
        };
        warn!(
            room_id = self.room_id,
            %error,
            "native audio interrupted; reconnecting the audio alone"
        );
        let at = session.audio_reconnect_at.max(Instant::now());
        session.audio_reconnect_at = at + AUDIO_RECONNECT_INTERVAL;
        let attempt = self.connects;
        self.connects += 1;
        let (room_id, owner_uid, route) = (self.room_id, self.owner_uid, self.route.clone());
        session.audio = Audio::Reconnecting(Box::pin(async move {
            sleep_until(at).await;
            let channel = route.join_channel(room_id).await?;
            let server = pick(&channel.audio_servers, attempt)
                .ok_or(NativeError::Unsupported("a room without TCP audio servers"))?;
            timeout(
                MEDIA_CONNECT_TIMEOUT,
                MediaConnection::connect(Track::Audio, server, &channel, owner_uid, &route),
            )
            .await
            .map_err(|_| NativeError::Timeout("the audio server"))?
        }));
    }
}

impl Session {
    /// A session on fresh media connections, waiting for a keyframe.
    /// `video_frames` is the muxer's video frame count so far.
    fn new(
        video: MediaConnection,
        audio: MediaConnection,
        owner_uid: u32,
        video_frames: u64,
    ) -> Self {
        let now = Instant::now();
        let video_deadline = now + KEYFRAME_TIMEOUT;
        Self {
            video,
            audio: Audio::Connected(audio),
            audio_reconnect_at: now,
            depacketizer: VideoDepacketizer::new(owner_uid),
            startup: Startup::Keyframe,
            video_frames,
            video_deadline,
            deadline: Box::pin(sleep_until(video_deadline)),
            healthy_at: None,
        }
    }
}

/// The server and port for connection attempt `attempt`: each server with a
/// TCP port in turn, then each with its next port.
fn pick(servers: &[MediaServer], attempt: usize) -> Option<(Ipv4Addr, u16)> {
    let servers: Vec<_> = servers
        .iter()
        .filter(|server| !server.tcp_ports.is_empty())
        .collect();
    let server = servers.get(attempt % servers.len().max(1))?;
    let round = attempt / servers.len();
    let port = server.tcp_ports.get(round % server.tcp_ports.len())?;
    Some((server.ip, *port))
}

/// Whether a fresh connection may get past `error`.
fn is_transient(error: &NativeError) -> bool {
    matches!(
        error,
        NativeError::Http(_)
            | NativeError::TicketRefused(_)
            | NativeError::Io(_)
            | NativeError::Timeout(_)
            | NativeError::Protocol(_)
            | NativeError::Rejected { .. }
    )
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::BufWriter;
    use std::sync::Arc;

    use ::flv::FlvWriter;
    use async_trait::async_trait;
    use futures::StreamExt;
    use serde_json::Value;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    use super::*;
    use crate::danmaku::DanmuProxy;
    use crate::extractor::default::{DEFAULT_UA, create_client_builder};
    use crate::extractor::platforms::bigo::native::RoomLookup;
    use crate::extractor::platforms::bigo::native::depacketize::tests::{
        AUDIO_HEADERS, H264_KEY_FIRST, H264_KEY_LAST, OWNER, audio_packet, frame_start, numbered,
        packet, second_and_last,
    };
    use crate::extractor::platforms::bigo::native::flv::tests::{AVC_PPS, AVC_SPS, annex_b};

    /// A stream that once had 30 s of media ends without an error when its
    /// reconnects run out on timeouts, as after a broadcast ends. Before
    /// that, the same is a failure, remembered for the broadcaster.
    #[test]
    fn running_out_of_reconnects_ends_a_stable_stream() {
        // Broadcasters of their own: the memory is shared by the whole
        // process.
        const STABLE: u32 = 4_000_000_101;
        const STARTING: u32 = 4_000_000_102;
        let route = Route::new(reqwest::Client::new(), None);
        let timeout = || NativeError::Timeout("a keyframe");

        let mut recorder = Recorder::new(1, STABLE, route.clone());
        recorder.stable = true;
        for _ in 0..MAX_RECONNECTS {
            let next = recorder.after_error(timeout());
            assert!(matches!(next, AfterError::Reconnect), "{next:?}");
        }
        let next = recorder.after_error(timeout());
        assert!(matches!(next, AfterError::End), "{next:?}");
        // Only a timeout: servers that refuse the connection still fail it.
        let refused = NativeError::Rejected {
            request: "media login",
            result: 1,
        };
        let next = recorder.after_error(refused);
        assert!(matches!(next, AfterError::Fail(_)), "{next:?}");
        assert!(!recently_failed(STABLE));

        let mut recorder = Recorder::new(2, STARTING, route);
        recorder.reconnects = MAX_RECONNECTS;
        let next = recorder.after_error(timeout());
        assert!(matches!(next, AfterError::Fail(_)), "{next:?}");
        assert!(recently_failed(STARTING));
    }

    /// An H.264 keyframe of two fragments, as packed media packets.
    fn h264_keyframe(frame: u32, dts: u32) -> Vec<u8> {
        let access_unit = annex_b(&[AVC_SPS, AVC_PPS, b"\x65\xb8\x04\x13"]);
        [
            packet(H264_KEY_FIRST, &frame_start(dts, dts, &access_unit)),
            second_and_last(H264_KEY_LAST, b"frame"),
        ]
        .into_iter()
        .flat_map(|fragment| {
            let mut packet = numbered(fragment, frame).to_vec();
            // The packet size, in bits 4-15 of the first word.
            let word = (u32::from_le_bytes(packet[..4].try_into().unwrap()) & !0xfff0)
                | ((packet.len() as u32) << 4);
            packet[..4].copy_from_slice(&word.to_le_bytes());
            packet
        })
        .collect()
    }

    /// The session's deadline moves with the stream: a room without audio
    /// starts 2 s after its first keyframe, and fails 20 s after its last
    /// video.
    #[tokio::test(start_paused = true)]
    async fn a_room_without_audio_starts_after_the_audio_wait_and_fails_without_video() {
        let (video, mut server) = tokio::io::duplex(64 * 1024);
        let (audio, _audio_server) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            sleep(Duration::from_secs(1)).await;
            server.write_all(&h264_keyframe(1, 1_000)).await.unwrap();
            sleep(Duration::from_secs(9)).await;
            server.write_all(&h264_keyframe(2, 10_000)).await.unwrap();
            // Keeps the connection open.
            std::future::pending::<()>().await;
        });
        let start = Instant::now();
        let route = Route::new(reqwest::Client::new(), None);
        let mut recorder = Recorder::new(1, OWNER, route);
        recorder.session = Some(Session::new(
            MediaConnection::logged_in(Box::new(video), Track::Video),
            MediaConnection::logged_in(Box::new(audio), Track::Audio),
            OWNER,
            0,
        ));

        let mut started_at = None;
        let mut steps = 0;
        let error = loop {
            // Two steps a keyframe and one a deadline; many more mean that
            // the deadline fires when it should not.
            steps += 1;
            assert!(steps < 10, "still stepping at {:?}", start.elapsed());
            if let Err(error) = recorder.step().await {
                break error;
            }
            if recorder.started && started_at.is_none() {
                started_at = Some(start.elapsed().as_secs());
            }
        };
        assert_eq!(started_at, Some(3));
        assert!(matches!(error, NativeError::Timeout("video")), "{error}");
        assert_eq!(start.elapsed().as_secs(), 30);
    }

    /// Room lookups that find one audio server on this machine, or fail
    /// without one. They note when they were made.
    struct Lookups {
        audio_port: Option<u16>,
        made: Mutex<Vec<Instant>>,
    }

    #[async_trait]
    impl RoomLookup for Lookups {
        async fn join_channel(
            &self,
            room_id: u64,
            _proxy: Option<&DanmuProxy>,
        ) -> Option<Result<Channel, NativeError>> {
            self.made.lock().push(Instant::now());
            Some(match self.audio_port {
                Some(port) => Ok(Channel {
                    source: 1,
                    sid: room_id as u32,
                    media_ticket: Bytes::from_static(b"ticket"),
                    timestamp: 1,
                    audio_servers: vec![MediaServer {
                        ip: Ipv4Addr::LOCALHOST,
                        tcp_ports: vec![port],
                    }],
                    video_servers: Vec::new(),
                    flags: None,
                    hls_url: None,
                }),
                None => Err(NativeError::Protocol("no answer".to_owned())),
            })
        }
    }

    fn lookups(audio_port: Option<u16>) -> (Arc<Lookups>, Route) {
        let lookups = Arc::new(Lookups {
            audio_port,
            made: Mutex::default(),
        });
        let route = Route::new(reqwest::Client::new(), None).with_lookup(lookups.clone());
        (lookups, route)
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_reconnect_goes_out_at_once_and_the_others_2_s_apart() {
        // A broadcaster of its own, because the failure is remembered.
        const FAILING: u32 = 4_000_000_103;
        let (lookups, route) = lookups(None);
        let start = Instant::now();
        let mut stream = std::pin::pin!(open(1, FAILING, route));
        assert!(matches!(stream.next().await, Some(Err(_))));
        assert!(stream.next().await.is_none());
        let made: Vec<_> = lookups
            .made
            .lock()
            .iter()
            .map(|at| (*at - start).as_secs())
            .collect();
        assert_eq!(made, [0, 0, 2, 4]);
    }

    /// The source time of the audio in [`AUDIO_HEADERS`]' first packet.
    const AUDIO_PTS: u32 = 2_350_351_725;

    /// The broadcaster's audio, `since` ms after [`AUDIO_PTS`].
    fn audio_at(since: u32) -> Vec<u8> {
        let mut packet = audio_packet(AUDIO_HEADERS[0]).to_vec();
        packet[8..12].copy_from_slice(&(AUDIO_PTS + since).to_le_bytes());
        packet
    }

    /// A recorder on in-memory connections, and their server ends.
    fn recorder_with_servers(
        route: Route,
    ) -> (Recorder, tokio::io::DuplexStream, tokio::io::DuplexStream) {
        let (video, video_server) = tokio::io::duplex(64 * 1024);
        let (audio, audio_server) = tokio::io::duplex(64 * 1024);
        let mut recorder = Recorder::new(1, OWNER, route);
        recorder.session = Some(Session::new(
            MediaConnection::logged_in(Box::new(video), Track::Video),
            MediaConnection::logged_in(Box::new(audio), Track::Audio),
            OWNER,
            0,
        ));
        (recorder, video_server, audio_server)
    }

    /// The audio comes back over a connection of its own, while the video
    /// goes on over the one it had.
    #[tokio::test]
    async fn lost_audio_reconnects_without_the_video() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let (lookups, route) = lookups(Some(listener.local_addr().unwrap().port()));
        let (mut recorder, mut video, mut audio) = recorder_with_servers(route);
        video.write_all(&h264_keyframe(1, AUDIO_PTS)).await.unwrap();
        audio.write_all(&audio_at(0)).await.unwrap();
        while !recorder.started {
            recorder.step().await.unwrap();
        }
        recorder.output.clear();

        drop(audio);
        let server = async {
            let (mut audio, _) = listener.accept().await.unwrap();
            audio.write_all(&audio_at(900)).await.unwrap();
            video
                .write_all(&h264_keyframe(2, AUDIO_PTS + 1_000))
                .await
                .unwrap();
            // Keeps the connection open.
            std::future::pending::<()>().await;
        };
        let received = async {
            let (mut video_at, mut audio_at) = (None, None);
            while video_at.is_none() || audio_at.is_none() {
                recorder.step().await.unwrap();
                for data in recorder.output.drain(..) {
                    if let FlvData::Tag(tag) = data {
                        let at = if tag.is_audio_tag() {
                            &mut audio_at
                        } else {
                            &mut video_at
                        };
                        at.get_or_insert(tag.timestamp_ms);
                    }
                }
            }
            (video_at, audio_at)
        };
        let received = tokio::select! {
            () = server => unreachable!(),
            received = timeout(Duration::from_secs(10), received) => received.unwrap(),
        };
        assert_eq!(received, (Some(1_000), Some(900)));
        assert_eq!(lookups.made.lock().len(), 1);
    }

    /// Audio that cannot reconnect is tried every 10 s, and never takes the
    /// video down with it.
    #[tokio::test(start_paused = true)]
    async fn audio_that_cannot_reconnect_leaves_the_video_running() {
        let (lookups, route) = lookups(None);
        let (mut recorder, mut video, mut audio) = recorder_with_servers(route);
        let start = Instant::now();
        tokio::spawn(async move {
            audio.write_all(&audio_at(0)).await.unwrap();
            for second in 0.. {
                let keyframe = h264_keyframe(second + 1, AUDIO_PTS + second * 1_000);
                if video.write_all(&keyframe).await.is_err() {
                    break;
                }
                if second == 5 {
                    audio.shutdown().await.unwrap();
                }
                sleep(Duration::from_secs(1)).await;
            }
        });
        while start.elapsed() < Duration::from_secs(29) {
            recorder.step().await.unwrap();
        }
        assert!(recorder.muxer.video_frames() >= 28);
        let made: Vec<_> = lookups
            .made
            .lock()
            .iter()
            .map(|at| (*at - start).as_secs())
            .collect();
        assert_eq!(made, [5, 15, 25]);
    }

    /// Records 20 s of `room_id` to `path`, returning the keyframes, the
    /// audio tags and the last tag time.
    async fn record(
        room_id: u64,
        owner_uid: u32,
        route: Route,
        path: &std::path::Path,
    ) -> Result<(usize, usize, u32), NativeError> {
        let mut writer = FlvWriter::new(BufWriter::new(File::create(path)?))?;
        let mut stream = std::pin::pin!(open(room_id, owner_uid, route));
        let (mut keyframes, mut audio, mut last_time) = (0, 0, 0);
        while last_time < 20_000 {
            let Some(data) = stream.next().await else {
                return Err(NativeError::RoomEnded);
            };
            match data? {
                FlvData::Header(header) => writer.write_header(&header)?,
                FlvData::Tag(tag) => {
                    keyframes += usize::from(tag.is_key_frame_nalu());
                    audio += usize::from(tag.is_audio_tag());
                    last_time = last_time.max(tag.timestamp_ms);
                    writer.write_tag_f(&tag)?;
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        writer.flush()?;
        Ok((keyframes, audio, last_time))
    }

    /// Records 20 s of a live room to `BIGO_FLV_OUT` (default
    /// `bigo-native.flv` in the temp directory), to check by hand with
    /// ffprobe. `BIGO_ROOM=<room id>:<owner uid>` picks the room; otherwise
    /// it is the first single-host room of the public live list that
    /// records.
    #[tokio::test]
    #[ignore = "records a live BIGO room"]
    async fn records_a_live_room() {
        // Shows reconnects and substream switches.
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_test_writer()
            .try_init();
        // Direct, so that the ticket and the media servers see the same
        // address.
        let client = create_client_builder(None).no_proxy().build().unwrap();
        let route = Route::new(client, None);
        let rooms: Vec<(u64, u32)> = match std::env::var("BIGO_ROOM") {
            Ok(room) => {
                let (room_id, owner_uid) = room.split_once(':').unwrap();
                vec![(room_id.parse().unwrap(), owner_uid.parse().unwrap())]
            }
            Err(_) => {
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
                list["data"]["data"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|room| {
                        Some((room["room_id"].as_u64()?, room["owner"].as_u64()? as u32))
                    })
                    .collect()
            }
        };
        let path = std::env::var("BIGO_FLV_OUT")
            .map_or_else(|_| std::env::temp_dir().join("bigo-native.flv"), Into::into);
        for (room_id, owner_uid) in rooms.into_iter().take(5) {
            match probe(room_id, &route).await {
                Ok(RoomKind::Host) => {}
                result => {
                    eprintln!("room {room_id}: {result:?}");
                    continue;
                }
            }
            // A failing room spends its reconnects, which takes under 2 min.
            let recorded = timeout(
                Duration::from_secs(180),
                record(room_id, owner_uid, route.clone(), &path),
            )
            .await
            .unwrap_or(Err(NativeError::Timeout("20 s of media")));
            match recorded {
                Ok((keyframes, audio, last_time)) => {
                    eprintln!(
                        "room {room_id}: wrote {}: {keyframes} keyframes, {audio} audio tags, \
                         {last_time} ms",
                        path.display()
                    );
                    // A room can have no audio.
                    assert!(keyframes >= 5);
                    return;
                }
                Err(error) => eprintln!("room {room_id}: {error}"),
            }
        }
        panic!("no listed room recorded");
    }
}
