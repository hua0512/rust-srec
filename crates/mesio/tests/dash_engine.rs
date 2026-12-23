//! Integration harness for the DASH engine: a scripted mock origin (axum)
//! serving MPD generations and fMP4 media, driven through
//! `MesioDownloader`.
//!
//! Media comes from the ffmpeg-generated fixtures of `crates/mp4`; live
//! streams reuse their first segment with the `tfdt` moved to each
//! segment's time, which yields structurally valid, decodable fragments at
//! any position. Live availability is driven by a manual clock.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::Response;
use bytes::Bytes;
use futures::StreamExt;
use hls::{HlsData, M4sData, SplitReason};
use jiff::Timestamp;
use mp4::independent::IndependentFragmentCheck;

use mesio_engine::dash::{DashConfig, LiveStartPolicy, ManualClock, MediaTrack};
use mesio_engine::{
    ContentSource, DashRequestOptions, DownloadError, DownloadEvent, DownloadRequest,
    DownloadSession, DownloadTerminal, DownloaderSession, MesioConfig, MesioDownloader,
    ProtocolSelection,
};

const VIDEO_INIT: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/video-init.mp4");
const VIDEO_1: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/video-1.m4s");
const VIDEO_2: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/video-2.m4s");
const AUDIO_INIT: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/audio-init.mp4");
const AUDIO_1: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/audio-1.m4s");
const AUDIO_2: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/audio-2.m4s");
const AUDIO_3: &[u8] = include_bytes!("../../mp4/tests/fixtures/dash/audio-3.m4s");

/// Media timescales of the fixtures (`mdhd`).
const VIDEO_TIMESCALE: u64 = 12_288;
const AUDIO_TIMESCALE: u64 = 48_000;

const TEST_TIMEOUT: Duration = Duration::from_secs(20);

// --- Mock origin ---

/// Serves `{prefix}/{n}.m4s` for any `n` from one fixture segment, with the
/// decode time of segment number `n` (1-based, one second each).
#[derive(Clone)]
struct Numbered {
    segment: &'static [u8],
    timescale: u64,
}

#[derive(Default)]
struct FileEntry {
    body: Vec<u8>,
    fail_status: u16,
    fail_times: u32,
    /// `Retry-After` sent with the failures.
    retry_after: Option<&'static str>,
}

/// Rate-limited MPD answers, once `after_serves` MPDs have been served.
#[derive(Clone, Copy)]
struct MpdRateLimit {
    after_serves: u32,
    remaining: u32,
    retry_after: Option<&'static str>,
}

#[derive(Default)]
struct OriginState {
    mpd: String,
    /// Replaces `mpd` when the MPD is next requested, and sets `clock` to
    /// the given server time then.
    next_mpd: Option<(String, Timestamp)>,
    clock: Option<Arc<ManualClock>>,
    /// Numbered media `n` requested with a query `d` at most `description`
    /// answers 404 (see [`Origin::hold`]).
    held: Option<Held>,
    /// `(prefix, d)` of every numbered media request carrying `?d=`.
    descriptions_seen: HashSet<(String, u32)>,
    mpd_serves: u32,
    /// After this many successful MPD serves, the MPD answers 500.
    mpd_fail_after: Option<u32>,
    /// The MPD answers this status (e.g. 404) forever.
    mpd_status: Option<u16>,
    mpd_rate_limit: Option<MpdRateLimit>,
    files: HashMap<String, FileEntry>,
    numbered: HashMap<String, Numbered>,
    /// Path prefixes answered only once their gate opens, after any allowed hits.
    gates: HashMap<String, RequestGate>,
    hits: HashMap<String, u64>,
}

#[derive(Clone, Copy)]
struct Held {
    number: u64,
    description: u32,
}

struct RequestGate {
    after_hits: u64,
    open: tokio::sync::watch::Receiver<bool>,
    arrived: tokio::sync::watch::Sender<usize>,
}

struct GateHandle {
    open: tokio::sync::watch::Sender<bool>,
    arrived: tokio::sync::watch::Receiver<usize>,
}

impl GateHandle {
    fn open(&self) {
        self.open.send_replace(true);
    }

    async fn wait_for_arrivals(&mut self, count: usize) {
        tokio::time::timeout(
            TEST_TIMEOUT,
            self.arrived.wait_for(|arrived| *arrived >= count),
        )
        .await
        .expect("gated request arrives")
        .expect("gate stays alive");
    }
}

#[derive(Clone, Default)]
struct Origin(Arc<Mutex<OriginState>>);

impl Origin {
    fn set_mpd(&self, body: impl Into<String>) {
        self.0.lock().unwrap().mpd = body.into();
    }

    fn add_file(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.add_file_failing(path, body, 0, 0);
    }

    /// Answers 404 to numbered media `number` while requested with a
    /// `?d=` of at most `description`: only a URL from a later MPD
    /// description fetches it.
    fn hold(&self, number: u64, description: u32) {
        self.0.lock().unwrap().held = Some(Held {
            number,
            description,
        });
    }

    /// Whether numbered media under `prefix` was requested with
    /// `?d={description}`.
    fn saw_description(&self, prefix: &str, description: u32) -> bool {
        self.0
            .lock()
            .unwrap()
            .descriptions_seen
            .contains(&(prefix.to_string(), description))
    }

    /// Serves `body` from the next MPD request on, as if fetched at
    /// `server_time`: the clock jumps there when it is served.
    fn serve_next_mpd(
        &self,
        body: impl Into<String>,
        server_time: Timestamp,
        clock: &Arc<ManualClock>,
    ) {
        let mut state = self.0.lock().unwrap();
        state.next_mpd = Some((body.into(), server_time));
        state.clock = Some(Arc::clone(clock));
    }

    fn add_file_failing(&self, path: &str, body: impl Into<Vec<u8>>, status: u16, times: u32) {
        self.rate_limit_file(path, body, status, None, times);
    }

    /// Answers `path` with `status` and `Retry-After: retry_after` `times`
    /// times before serving it.
    fn rate_limit_file(
        &self,
        path: &str,
        body: impl Into<Vec<u8>>,
        status: u16,
        retry_after: Option<&'static str>,
        times: u32,
    ) {
        self.0.lock().unwrap().files.insert(
            path.to_string(),
            FileEntry {
                body: body.into(),
                fail_status: status,
                fail_times: times,
                retry_after,
            },
        );
    }

    /// After `after_serves` MPDs, the next `times` MPD requests answer 429
    /// with `Retry-After: retry_after`.
    fn rate_limit_mpd(&self, after_serves: u32, times: u32, retry_after: Option<&'static str>) {
        self.0.lock().unwrap().mpd_rate_limit = Some(MpdRateLimit {
            after_serves,
            remaining: times,
            retry_after,
        });
    }

    fn mpd_serves(&self) -> u32 {
        self.0.lock().unwrap().mpd_serves
    }

    fn add_numbered(&self, prefix: &str, segment: &'static [u8], timescale: u64) {
        self.0
            .lock()
            .unwrap()
            .numbered
            .insert(prefix.to_string(), Numbered { segment, timescale });
    }

    fn add_av(&self) {
        self.add_file("v/init.mp4", VIDEO_INIT);
        self.add_file("a/init.mp4", AUDIO_INIT);
        self.add_numbered("v", VIDEO_1, VIDEO_TIMESCALE);
        self.add_numbered("a", AUDIO_1, AUDIO_TIMESCALE);
    }

    /// Holds requests under `prefix` until the returned gate is opened.
    fn gate(&self, prefix: &str) -> GateHandle {
        self.gate_after(prefix, 0)
    }

    /// Allows `after_hits` requests for each matching path before holding
    /// its responses until the returned gate is opened.
    fn gate_after(&self, prefix: &str, after_hits: u64) -> GateHandle {
        let (open, gate) = tokio::sync::watch::channel(false);
        let (arrived_tx, arrived_rx) = tokio::sync::watch::channel(0);
        self.0.lock().unwrap().gates.insert(
            prefix.to_string(),
            RequestGate {
                after_hits,
                open: gate,
                arrived: arrived_tx,
            },
        );
        GateHandle {
            open,
            arrived: arrived_rx,
        }
    }

    fn fail_mpd_after(&self, serves: u32) {
        self.0.lock().unwrap().mpd_fail_after = Some(serves);
    }

    fn mpd_status(&self, status: u16) {
        self.0.lock().unwrap().mpd_status = Some(status);
    }

    fn hits(&self, path: &str) -> u64 {
        self.0.lock().unwrap().hits.get(path).copied().unwrap_or(0)
    }

    async fn serve(self) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock origin");
        let addr = listener.local_addr().expect("local addr");
        let app = Router::new().fallback(handler).with_state(self);
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }
}

fn respond(status: StatusCode, body: Vec<u8>) -> Response {
    Response::builder()
        .status(status)
        .body(Body::from(body))
        .expect("response builds")
}

fn fail(status: u16, retry_after: Option<&str>) -> Response {
    let mut response =
        Response::builder().status(StatusCode::from_u16(status).unwrap_or(StatusCode::NOT_FOUND));
    if let Some(retry_after) = retry_after {
        response = response.header("retry-after", retry_after);
    }
    response.body(Body::empty()).expect("response builds")
}

async fn handler(State(origin): State<Origin>, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/').to_string();
    let gate = {
        let state = origin.0.lock().unwrap();
        state
            .gates
            .iter()
            .find(|(prefix, gate)| {
                path.starts_with(prefix.as_str())
                    && state.hits.get(&path).copied().unwrap_or_default() >= gate.after_hits
            })
            .map(|(_, gate)| (gate.open.clone(), gate.arrived.clone()))
    };
    if let Some((mut open, arrived)) = gate {
        arrived.send_modify(|count| *count += 1);
        let _ = open.wait_for(|open| *open).await;
    }
    let mut state = origin.0.lock().unwrap();
    *state.hits.entry(path.clone()).or_default() += 1;

    if path.ends_with(".mpd") {
        if let Some((body, server_time)) = state.next_mpd.take() {
            state.mpd = body;
            if let Some(clock) = &state.clock {
                clock.set(server_time);
            }
        }
        if let Some(status) = state.mpd_status {
            return respond(StatusCode::from_u16(status).unwrap(), Vec::new());
        }
        let serves = state.mpd_serves;
        if let Some(limit) = state.mpd_rate_limit.as_mut()
            && limit.remaining > 0
            && serves >= limit.after_serves
        {
            limit.remaining -= 1;
            return fail(429, limit.retry_after);
        }
        if state
            .mpd_fail_after
            .is_some_and(|after| state.mpd_serves >= after)
        {
            return respond(StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
        }
        state.mpd_serves += 1;
        return respond(StatusCode::OK, state.mpd.clone().into_bytes());
    }
    if let Some(entry) = state.files.get_mut(&path) {
        if entry.fail_times > 0 {
            entry.fail_times -= 1;
            return fail(entry.fail_status, entry.retry_after);
        }
        return respond(StatusCode::OK, entry.body.clone());
    }
    if let Some((prefix, name)) = path.rsplit_once('/')
        && let Some(numbered) = state.numbered.get(prefix).cloned()
        && let Some(number) = name
            .strip_suffix(".m4s")
            .and_then(|number| number.parse::<u64>().ok())
        && number > 0
    {
        let description = uri
            .query()
            .and_then(|query| query.strip_prefix("d="))
            .and_then(|value| value.parse::<u32>().ok());
        if let Some(description) = description {
            state
                .descriptions_seen
                .insert((prefix.to_string(), description));
            if let Some(held) = state.held
                && held.number == number
                && description <= held.description
            {
                return respond(StatusCode::NOT_FOUND, Vec::new());
            }
        }
        let body = with_tfdt(numbered.segment, (number - 1) * numbered.timescale);
        return respond(StatusCode::OK, body);
    }
    respond(StatusCode::NOT_FOUND, Vec::new())
}

/// `segment` with its (version 1) `tfdt` set to `decode_time`.
fn with_tfdt(segment: &[u8], decode_time: u64) -> Vec<u8> {
    let mut data = segment.to_vec();
    let at = data
        .windows(4)
        .position(|window| window == b"tfdt")
        .expect("segment has a tfdt");
    assert_eq!(data[at + 4], 1, "fixture tfdt is version 1");
    data[at + 8..at + 16].copy_from_slice(&decode_time.to_be_bytes());
    data
}

/// `init` as another encoder configuration would produce it: equal in all
/// but its `mdhd` modification time (`seed`), so the merged init differs.
fn changed_init(init: &[u8], seed: u32) -> Vec<u8> {
    let mut data = init.to_vec();
    let at = data
        .windows(4)
        .position(|window| window == b"mdhd")
        .expect("init has an mdhd");
    // Version 0: creation, then modification time, 32 bits each.
    assert_eq!(data[at + 4], 0, "fixture mdhd is version 0");
    data[at + 12..at + 16].copy_from_slice(&seed.to_be_bytes());
    data
}

/// Where the first `fourcc` box's payload starts in `data` (searched by
/// name).
fn box_payload(data: &[u8], fourcc: &[u8; 4]) -> usize {
    data.windows(4)
        .position(|window| window == fourcc)
        .map(|at| at + 4)
        .unwrap_or_else(|| panic!("no {} box", String::from_utf8_lossy(fourcc)))
}

/// The video init at twice its timescale.
fn double_timescale_init(init: &[u8]) -> Vec<u8> {
    let mut data = init.to_vec();
    let mdhd = box_payload(&data, b"mdhd");
    // Version 0: creation and modification time, then the timescale.
    assert_eq!(data[mdhd], 0, "fixture mdhd is version 0");
    let timescale = u32::from_be_bytes(data[mdhd + 12..mdhd + 16].try_into().unwrap());
    assert_eq!(u64::from(timescale), VIDEO_TIMESCALE);
    data[mdhd + 12..mdhd + 16].copy_from_slice(&(2 * timescale).to_be_bytes());
    data
}

/// A video segment for [`double_timescale_init`]: its `sidx` timescale and
/// default sample duration doubled, so it still lasts one second. The
/// origin sets its `tfdt`.
fn double_timescale_segment(segment: &[u8]) -> Vec<u8> {
    let mut data = segment.to_vec();
    let sidx = box_payload(&data, b"sidx");
    let timescale = u32::from_be_bytes(data[sidx + 8..sidx + 12].try_into().unwrap());
    data[sidx + 8..sidx + 12].copy_from_slice(&(2 * timescale).to_be_bytes());
    let tfhd = box_payload(&data, b"tfhd");
    // Flags: default sample duration, size and flags; no base data offset.
    assert_eq!(data[tfhd + 1..tfhd + 4], [0x02, 0x00, 0x38], "fixture tfhd");
    let duration = u32::from_be_bytes(data[tfhd + 8..tfhd + 12].try_into().unwrap());
    data[tfhd + 8..tfhd + 12].copy_from_slice(&(2 * duration).to_be_bytes());
    data
}

// --- MPDs ---

fn ast() -> Timestamp {
    "2024-01-01T00:00:00Z".parse::<jiff::Timestamp>().unwrap()
}

/// A/V `$Number$` templates of one-second segments. `kind` is `dynamic` or
/// `static`; a static MPD lasts `duration_secs`.
fn number_mpd(dynamic: bool, duration_secs: u64, video_id: &str) -> String {
    let presentation = if dynamic {
        r#"type="dynamic" availabilityStartTime="2024-01-01T00:00:00Z" minimumUpdatePeriod="PT0.1S""#.to_string()
    } else {
        format!(
            r#"type="static" availabilityStartTime="2024-01-01T00:00:00Z" mediaPresentationDuration="PT{duration_secs}S""#
        )
    };
    format!(
        r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" {presentation} profiles="urn:mpeg:dash:profile:isoff-live:2011">
  <Period id="p0" start="PT0S">
    <AdaptationSet mimeType="video/mp4" segmentAlignment="true" startWithSAP="1">
      <SegmentTemplate media="v/$Number$.m4s" initialization="v/init.mp4" duration="1" timescale="1" startNumber="1"/>
      <Representation id="{video_id}" bandwidth="40000" width="64" height="64" codecs="avc1.64000a"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4" lang="en">
      <SegmentTemplate media="a/$Number$.m4s" initialization="a/init.mp4" duration="1" timescale="1" startNumber="1"/>
      <Representation id="a" bandwidth="24000" codecs="mp4a.40.2"/>
    </AdaptationSet>
  </Period>
</MPD>"#
    )
}

/// The fixtures exactly, addressed by `$Time$` timelines: two video
/// segments (2.0 s) and three audio segments (2.09 s), so the audio track
/// ends after the video.
fn static_timeline_mpd() -> String {
    r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2.1S">
  <Period>
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="v/t$Time$.m4s" initialization="v/init.mp4" timescale="12288">
        <SegmentTimeline><S t="0" d="12288" r="1"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v" bandwidth="40000" codecs="avc1.64000a"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4">
      <SegmentTemplate media="a/t$Time$.m4s" initialization="a/init.mp4" timescale="48000">
        <SegmentTimeline><S t="0" d="45056"/><S d="51200"/><S d="4096"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="a" bandwidth="24000" codecs="mp4a.40.2"/>
    </AdaptationSet>
  </Period>
</MPD>"#
        .to_string()
}

fn add_timeline_files(origin: &Origin) {
    origin.add_file("v/init.mp4", VIDEO_INIT);
    origin.add_file("a/init.mp4", AUDIO_INIT);
    origin.add_file("v/t0.m4s", VIDEO_1);
    origin.add_file("v/t12288.m4s", VIDEO_2);
    origin.add_file("a/t0.m4s", AUDIO_1);
    origin.add_file("a/t45056.m4s", AUDIO_2);
    origin.add_file("a/t96256.m4s", AUDIO_3);
}

// --- Harness ---

fn config(clock: Option<Arc<ManualClock>>) -> DashConfig {
    let mut config = DashConfig::default();
    // Generous: under a loaded test runner a timed-out request would be
    // retried and change what the tests count.
    config.manifest.fetch_timeout = Duration::from_secs(15);
    config.fetcher.segment_download_timeout = Duration::from_secs(15);
    config.manifest.min_refresh_interval = Duration::from_millis(50);
    config.manifest.max_refresh_retries = 2;
    config.manifest.retry_delay = Duration::from_millis(20);
    config.manifest.sync_clock = false;
    config.fetcher.segment_retry_delay_base = Duration::from_millis(10);
    config.fetcher.max_segment_retry_delay = Duration::from_millis(50);
    config.output.live_max_overall_stall_duration = Some(Duration::from_secs(10));
    config.output.gap_evaluation_interval = Duration::from_millis(20);
    if let Some(clock) = clock {
        config.clock = clock;
    }
    config
}

fn live_clock(elapsed_secs: i64) -> Arc<ManualClock> {
    Arc::new(ManualClock::new(
        ast() + jiff::SignedDuration::from_secs(elapsed_secs),
    ))
}

fn downloader(config: DashConfig) -> MesioDownloader {
    MesioDownloader::new(MesioConfig {
        dash: config,
        ..MesioConfig::default()
    })
}

async fn start(url: &str, config: DashConfig) -> Result<DownloadSession<HlsData>, DownloadError> {
    downloader(config)
        .start_dash(DownloadRequest::from_url(url).expect("valid URL"))
        .await
}

/// Reads items until the stream ends (or `stop` says so), bounded by the
/// test timeout.
async fn read_until(
    items: &mut mesio_engine::BoxMediaStream<HlsData, DownloadError>,
    out: &mut Vec<HlsData>,
    mut stop: impl FnMut(&[HlsData]) -> bool,
) -> Option<DownloadError> {
    loop {
        if stop(out) {
            return None;
        }
        let item = tokio::time::timeout(TEST_TIMEOUT, items.next())
            .await
            .unwrap_or_else(|_| panic!("timed out; items so far: {}", describe(out)));
        match item {
            Some(Ok(item)) => out.push(item),
            Some(Err(error)) => return Some(error),
            None => return None,
        }
    }
}

/// Collects a session's events as they come, so the bounded event channel
/// never drops any.
struct EventLog {
    events: Arc<Mutex<Vec<DownloadEvent>>>,
    changed: tokio::sync::watch::Receiver<()>,
    task: tokio::task::JoinHandle<()>,
}

impl EventLog {
    fn collect(mut stream: mesio_engine::DownloadEventStream) -> Self {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let (changed_tx, changed) = tokio::sync::watch::channel(());
        let task = tokio::spawn(async move {
            while let Some(event) = stream.next().await {
                sink.lock().unwrap().push(event);
                changed_tx.send_replace(());
            }
        });
        Self {
            events,
            changed,
            task,
        }
    }

    fn snapshot(&self) -> Vec<DownloadEvent> {
        self.events.lock().unwrap().clone()
    }

    async fn wait_for(&self, mut ready: impl FnMut(&[DownloadEvent]) -> bool) {
        let mut changed = self.changed.clone();
        tokio::time::timeout(TEST_TIMEOUT, async {
            loop {
                if ready(&self.events.lock().unwrap()) {
                    break;
                }
                changed.changed().await.expect("event stream stays open");
            }
        })
        .await
        .expect("expected session events arrive");
    }

    /// Every event, once the session's event sinks are gone.
    async fn finish(self) -> Vec<DownloadEvent> {
        let _ = tokio::time::timeout(TEST_TIMEOUT, self.task).await;
        self.events.lock().unwrap().clone()
    }
}

/// Successful downloads of `path` (an MPD or a segment) reported by the
/// session. Unlike origin hits, a request retried after a transport error
/// counts once, so this shows how often a resource was planned and fetched.
fn downloads(events: &[DownloadEvent], path: &str) -> usize {
    let path_of = |url: &str| {
        url::Url::parse(url)
            .map(|url| url.path().trim_start_matches('/').to_string())
            .unwrap_or_default()
    };
    events
        .iter()
        .filter(|event| match event {
            DownloadEvent::ResourceFinished { resource, .. } => match resource {
                mesio_engine::ResourceId::DashSegment { key, .. } => path_of(&key.uri) == path,
                mesio_engine::ResourceId::DashManifest { url } => path_of(url) == path,
                _ => false,
            },
            _ => false,
        })
        .count()
}

async fn drain(
    session: DownloadSession<HlsData>,
) -> (
    Vec<HlsData>,
    Option<DownloadError>,
    Vec<DownloadEvent>,
    DownloadTerminal,
) {
    let DownloadSession {
        mut items,
        events,
        handle,
    } = session;
    let log = EventLog::collect(events);
    let mut out = Vec::new();
    let error = read_until(&mut items, &mut out, |_| false).await;
    drop(items);
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .expect("lifecycle finishes")
        .expect("lifecycle joins");
    assert_eq!(handle.dropped_events(), 0, "event counts are complete");
    (out, error, log.finish().await, terminal)
}

fn describe(items: &[HlsData]) -> String {
    items
        .iter()
        .map(|item| match item {
            HlsData::M4sData(M4sData::InitSegment(_)) => "init".to_string(),
            HlsData::M4sData(M4sData::Segment(segment)) => {
                format!("media({})", fragments(&segment.data).len())
            }
            HlsData::EndMarker(reason) => format!("end({reason:?})"),
            HlsData::TsData(_) => "ts".to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn inits(items: &[HlsData]) -> Vec<&Bytes> {
    items
        .iter()
        .filter_map(|item| match item {
            HlsData::M4sData(M4sData::InitSegment(init)) => Some(&init.data),
            _ => None,
        })
        .collect()
}

fn media(items: &[HlsData]) -> Vec<&hls::M4sSegmentData> {
    items
        .iter()
        .filter_map(|item| match item {
            HlsData::M4sData(M4sData::Segment(segment)) => Some(segment),
            _ => None,
        })
        .collect()
}

fn boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= data.len() {
        let size = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        assert!(size >= 8 && at + size <= data.len(), "box size in bounds");
        let fourcc: [u8; 4] = data[at + 4..at + 8].try_into().unwrap();
        out.push((fourcc, &data[at + 8..at + size]));
        at += size;
    }
    out
}

/// `(mfhd sequence, track ID, tfdt)` of every fragment in `data`.
fn fragments(data: &[u8]) -> Vec<(u32, u32, u64)> {
    boxes(data)
        .into_iter()
        .filter(|(fourcc, _)| fourcc == b"moof")
        .map(|(_, moof)| {
            let children = boxes(moof);
            let mfhd = children.iter().find(|(f, _)| f == b"mfhd").unwrap().1;
            let traf = children.iter().find(|(f, _)| f == b"traf").unwrap().1;
            let traf_children = boxes(traf);
            let tfhd = traf_children.iter().find(|(f, _)| f == b"tfhd").unwrap().1;
            let tfdt = traf_children.iter().find(|(f, _)| f == b"tfdt").unwrap().1;
            let decode_time = match tfdt[0] {
                1 => u64::from_be_bytes(tfdt[4..12].try_into().unwrap()),
                _ => u64::from(u32::from_be_bytes(tfdt[4..8].try_into().unwrap())),
            };
            (
                u32::from_be_bytes(mfhd[4..8].try_into().unwrap()),
                u32::from_be_bytes(tfhd[4..8].try_into().unwrap()),
                decode_time,
            )
        })
        .collect()
}

/// Waits until the origin served `path`.
async fn wait_for_hit(origin: &Origin, path: &str) {
    tokio::time::timeout(TEST_TIMEOUT, async {
        while origin.hits(path) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{path} was never requested"));
}

fn count_track(items: &[HlsData], track: u32) -> usize {
    media(items)
        .iter()
        .flat_map(|segment| fragments(&segment.data))
        .filter(|(_, id, _)| *id == track)
        .count()
}

fn ends_with_end_of_stream(items: &[HlsData]) -> bool {
    matches!(
        items.last(),
        Some(HlsData::EndMarker(Some(SplitReason::EndOfStream)))
    )
}

/// The output is one valid two-track fragmented MP4 stream: the init
/// declares H.264 + AAC, every item's fragments name a declared track, and
/// `mfhd` sequence numbers increase strictly across the whole stream.
fn assert_two_track_stream(items: &[HlsData]) {
    let init = inits(items)[0];
    let info = mp4::isobmff::parse_init_segment(init);
    assert_eq!(info.video_codec, Some(mp4::VideoCodec::H264));
    assert_eq!(info.audio_codec, Some("AAC"));
    let check = IndependentFragmentCheck::from_init(init).expect("parsable two-track init");
    let first = media(items)[0];
    assert!(
        check.is_independent(&first.data),
        "the first item starts both tracks"
    );
    let sequences: Vec<u32> = media(items)
        .iter()
        .flat_map(|segment| fragments(&segment.data))
        .map(|(sequence, track, _)| {
            assert!(track == 1 || track == 2, "track {track}");
            sequence
        })
        .collect();
    assert!(
        sequences.windows(2).all(|pair| pair[0] < pair[1]),
        "{sequences:?}"
    );
}

// --- Scenarios ---

#[tokio::test(flavor = "multi_thread")]
async fn static_presentation_merges_separate_tracks_and_ends() {
    let origin = Origin::default();
    origin.set_mpd(static_timeline_mpd());
    add_timeline_files(&origin);
    let base = origin.clone().serve().await;

    // Both tracks have fragments larger than their share of the budget.
    let mut settings = config(None);
    settings.engine.max_inflight_download_bytes = 1024;
    let session = start(&format!("{base}/manifest.mpd"), settings)
        .await
        .expect("session starts");
    let (items, error, events, terminal) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert!(ends_with_end_of_stream(&items), "{}", describe(&items));
    assert_eq!(inits(&items).len(), 1);
    assert_two_track_stream(&items);
    assert_eq!(count_track(&items, 1), 2, "every video fragment");
    assert_eq!(count_track(&items, 2), 3, "every audio fragment");
    // The audio track outlasts the video: its tail is the last item.
    let last = *media(&items).last().unwrap();
    assert!(
        fragments(&last.data)
            .iter()
            .all(|(_, track, _)| *track == 2)
    );
    // Static from the start: one MPD fetch, each segment once.
    assert_eq!(origin.hits("manifest.mpd"), 1);
    assert_eq!(downloads(&events, "a/t96256.m4s"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn live_number_template_follows_the_clock_and_drains_when_static() {
    let origin = Origin::default();
    origin.add_av();
    origin.set_mpd(number_mpd(true, 0, "v"));
    let base = origin.clone().serve().await;
    let clock = live_clock(10);
    let mut config = config(Some(Arc::clone(&clock)));
    config.live_start = LiveStartPolicy::PresentationDelay(Some(Duration::from_secs(3)));

    let session = start(&format!("{base}/manifest.mpd?auth=tok"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        mut items,
        events,
        handle,
    } = session;
    let log = EventLog::collect(events);
    let mut out = Vec::new();
    // Segments 8, 9, 10 cover 7–10 s: three behind the 10 s edge. The fixture
    // audio stops short of each second, so the newest video segment waits
    // for the next audio segment to know its audio is complete.
    let error = read_until(&mut items, &mut out, |out| media(out).len() >= 2).await;
    assert!(error.is_none(), "{error:?}");

    clock.advance(Duration::from_secs(2));
    let error = read_until(&mut items, &mut out, |out| media(out).len() >= 4).await;
    assert!(error.is_none(), "{error:?}");
    origin.set_mpd(number_mpd(false, 12, "v"));
    let error = read_until(&mut items, &mut out, |_| false).await;
    assert!(error.is_none(), "{error:?}");
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert!(ends_with_end_of_stream(&out), "{}", describe(&out));
    assert_two_track_stream(&out);
    let segments = media(&out);
    assert_eq!(segments.len(), 5, "{}", describe(&out));
    for (index, segment) in segments.iter().enumerate() {
        let number = 8 + index as u64;
        let video: Vec<u64> = fragments(&segment.data)
            .iter()
            .filter(|(_, track, _)| *track == 1)
            .map(|(_, _, time)| *time)
            .collect();
        assert_eq!(video, [(number - 1) * VIDEO_TIMESCALE], "segment {number}");
        assert_eq!(
            fragments(&segment.data).len(),
            2,
            "one audio fragment per second"
        );
        assert!((segment.segment.duration - 1.0).abs() < 1e-3);
        let expected = ast() + jiff::SignedDuration::from_secs(number as i64 - 1);
        assert_eq!(segment.segment.program_date_time, Some(expected));
        assert!(!segment.segment.uri.contains("tok"), "URI is redacted");
    }
    let events = log.finish().await;
    for number in 8..=12 {
        assert_eq!(downloads(&events, &format!("v/{number}.m4s")), 1);
    }
    assert_eq!(origin.hits("v/7.m4s"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn duration_template_advances_with_the_clock_without_mpd_updates() {
    let origin = Origin::default();
    origin.add_av();
    // No minimumUpdatePeriod: the MPD never changes and is fetched once.
    origin.set_mpd(number_mpd(true, 0, "v").replace(r#" minimumUpdatePeriod="PT0.1S""#, ""));
    let base = origin.clone().serve().await;
    let clock = live_clock(10);
    let mut config = config(Some(Arc::clone(&clock)));
    config.live_start = LiveStartPolicy::LiveEdge;

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        items,
        events,
        handle,
    } = session;
    let log = EventLog::collect(events);
    wait_for_hit(&origin, "v/10.m4s").await;
    clock.advance(Duration::from_secs(2));
    // Segments 11 and 12 are planned together and may be requested in
    // either order; wait until both have been downloaded.
    tokio::time::timeout(TEST_TIMEOUT, async {
        while ["v/11.m4s", "v/12.m4s", "a/11.m4s", "a/12.m4s"]
            .iter()
            .any(|path| downloads(&log.snapshot(), path) == 0)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the clock alone makes segments 11 and 12 available");
    drop(items);
    tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .unwrap()
        .unwrap();
    let events = log.finish().await;
    assert_eq!(origin.hits("manifest.mpd"), 1, "never refreshed");
    assert_eq!(downloads(&events, "manifest.mpd"), 1);
    assert_eq!(downloads(&events, "v/11.m4s"), 1, "planned once");
    assert_eq!(downloads(&events, "v/12.m4s"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn timeline_generations_are_planned_once_across_mpd_updates() {
    let origin = Origin::default();
    origin.add_file("v/init.mp4", VIDEO_INIT);
    let mpd = |kind: &str, first: u64, count: u64| {
        let repeats = count - 1;
        let t = first * VIDEO_TIMESCALE;
        format!(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" {kind} availabilityStartTime="2024-01-01T00:00:00Z">
  <Period id="p0" start="PT0S">
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="v/t$Time$.m4s" initialization="v/init.mp4" timescale="12288">
        <SegmentTimeline><S t="{t}" d="12288" r="{repeats}"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
  </Period>
</MPD>"#
        )
    };
    for index in 0..16u64 {
        origin.add_file(
            &format!("v/t{}.m4s", index * VIDEO_TIMESCALE),
            with_tfdt(VIDEO_1, index * VIDEO_TIMESCALE),
        );
    }
    let dynamic = r#"type="dynamic" minimumUpdatePeriod="PT0.1S""#;
    origin.set_mpd(mpd(dynamic, 0, 10));
    let base = origin.clone().serve().await;
    let clock = live_clock(10);
    let mut config = config(Some(Arc::clone(&clock)));
    config.live_start = LiveStartPolicy::LiveEdge;
    config.selection.include_audio = false;

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        mut items,
        events,
        handle,
    } = session;
    let log = EventLog::collect(events);
    let mut out = Vec::new();
    assert!(
        read_until(&mut items, &mut out, |out| !media(out).is_empty())
            .await
            .is_none()
    );

    // The window slides: the oldest entries expire, three new ones appear.
    clock.advance(Duration::from_secs(3));
    origin.set_mpd(mpd(dynamic, 3, 10));
    assert!(
        read_until(&mut items, &mut out, |out| media(out).len() >= 4)
            .await
            .is_none()
    );
    origin.set_mpd(mpd(
        r#"type="static" mediaPresentationDuration="PT13S""#,
        0,
        13,
    ));
    assert!(read_until(&mut items, &mut out, |_| false).await.is_none());
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    let times: Vec<u64> = media(&out)
        .iter()
        .flat_map(|segment| fragments(&segment.data))
        .map(|(_, _, time)| time / VIDEO_TIMESCALE)
        .collect();
    assert_eq!(times, [9, 10, 11, 12], "{}", describe(&out));
    let events = log.finish().await;
    for index in 9..13 {
        assert_eq!(
            downloads(&events, &format!("v/t{}.m4s", index * VIDEO_TIMESCALE)),
            1
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_number_timeline_jumping_forward_records_across_the_gap() {
    let origin = Origin::default();
    origin.add_file("v/init.mp4", VIDEO_INIT);
    origin.add_numbered("v", VIDEO_1, VIDEO_TIMESCALE);
    // One-second `$Number$` segments #first..=#last, #n at n − 1 s.
    let mpd = |kind: &str, first: u64, last: u64| {
        let entries: String = (first..=last)
            .map(|number| format!(r#"<S t="{}" d="1"/>"#, number - 1))
            .collect();
        format!(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" {kind} availabilityStartTime="2024-01-01T00:00:00Z">
  <Period id="p0" start="PT0S">
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="v/$Number$.m4s" initialization="v/init.mp4" timescale="1" startNumber="{first}">
        <SegmentTimeline>{entries}</SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
  </Period>
</MPD>"#
        )
    };
    let dynamic = r#"type="dynamic" minimumUpdatePeriod="PT0.1S""#;
    origin.set_mpd(mpd(dynamic, 1, 3));
    let base = origin.clone().serve().await;
    let clock = live_clock(3);
    let mut config = config(Some(Arc::clone(&clock)));
    config.live_start = LiveStartPolicy::LiveEdge;
    config.selection.include_audio = false;

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        mut items,
        events,
        handle,
    } = session;
    let log = EventLog::collect(events);
    let mut out = Vec::new();
    assert!(
        read_until(&mut items, &mut out, |out| !media(out).is_empty())
            .await
            .is_none()
    );
    // #4–#7 leave the MPD before a refresh lists them.
    clock.advance(Duration::from_secs(7));
    origin.set_mpd(mpd(dynamic, 8, 10));
    assert!(
        read_until(&mut items, &mut out, |out| media(out).len() >= 4)
            .await
            .is_none()
    );
    origin.set_mpd(mpd(
        r#"type="static" mediaPresentationDuration="PT10S""#,
        8,
        10,
    ));
    assert!(read_until(&mut items, &mut out, |_| false).await.is_none());
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    // The recording goes on in the same file; the hole shows in its times.
    assert_eq!(inits(&out).len(), 1, "{}", describe(&out));
    let times: Vec<u64> = media(&out)
        .iter()
        .flat_map(|segment| fragments(&segment.data))
        .map(|(_, _, time)| time / VIDEO_TIMESCALE)
        .collect();
    assert_eq!(times, [2, 7, 8, 9], "{}", describe(&out));
    let events = log.finish().await;
    for number in 4..8 {
        assert_eq!(downloads(&events, &format!("v/{number}.m4s")), 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn audio_only_selection_passes_one_normalized_track_through() {
    let origin = Origin::default();
    origin.set_mpd(static_timeline_mpd());
    add_timeline_files(&origin);
    let base = origin.clone().serve().await;
    let mut config = config(None);
    config.selection.include_video = false;

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let (items, error, _, terminal) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    let info = mp4::isobmff::parse_init_segment(inits(&items)[0]);
    assert_eq!((info.video_codec, info.audio_codec), (None, Some("AAC")));
    let segments = media(&items);
    assert_eq!(segments.len(), 3);
    for segment in segments {
        assert_eq!(&segment.data[4..8], b"moof", "styp/sidx are dropped");
        assert!(
            fragments(&segment.data)
                .iter()
                .all(|(_, track, _)| *track == 1)
        );
    }
    assert_eq!(origin.hits("v/t0.m4s"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_segments_are_retried() {
    let origin = Origin::default();
    origin.set_mpd(static_timeline_mpd());
    add_timeline_files(&origin);
    origin.add_file_failing("v/t12288.m4s", VIDEO_2, 404, 2);
    let base = origin.clone().serve().await;

    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, events, _) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(count_track(&items, 1), 2, "the retried segment is recorded");
    // Two 404s, then the download; a transport-level retry may add hits.
    assert!(origin.hits("v/t12288.m4s") >= 3);
    assert_eq!(downloads(&events, "v/t12288.m4s"), 1);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, DownloadEvent::RetryScheduled { .. }))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rate_limited_segments_wait_for_the_server_beyond_the_retry_budget() {
    let origin = Origin::default();
    origin.set_mpd(static_timeline_mpd());
    add_timeline_files(&origin);
    // More rate-limited answers than the retry budget (3) allows for other
    // failures; a 503 with Retry-After is rate limiting too.
    origin.rate_limit_file("v/t12288.m4s", VIDEO_2, 429, Some("1"), 4);
    origin.rate_limit_file("a/t45056.m4s", AUDIO_2, 503, Some("0"), 4);
    let base = origin.clone().serve().await;

    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, events, terminal) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert_two_track_stream(&items);
    assert_eq!(count_track(&items, 1), 2, "every video fragment");
    assert_eq!(count_track(&items, 2), 3, "every audio fragment");
    // One request per cool-down: rate limiting is not retried within an
    // attempt, unlike a plain server error.
    assert_eq!(origin.hits("v/t12288.m4s"), 5);
    assert_eq!(origin.hits("a/t45056.m4s"), 5);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, DownloadEvent::RetryScheduled { .. }))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limited_mpd_keeps_the_live_recording_going() {
    let origin = Origin::default();
    origin.add_av();
    origin.set_mpd(number_mpd(true, 0, "v"));
    // After the initial fetch, more rate-limited refreshes than the refresh
    // retries (2) allow for other failures, without Retry-After.
    origin.rate_limit_mpd(1, 4, None);
    let base = origin.clone().serve().await;
    let clock = live_clock(10);
    let mut config = config(Some(Arc::clone(&clock)));
    config.live_start = LiveStartPolicy::PresentationDelay(Some(Duration::from_secs(3)));

    // Four MPD cooldowns can exceed the harness's 10 s source-stall
    // allowance even after known media has drained. Keep the live gap and
    // audio-lag defaults: segment throttling is handled by the engine.
    config.output.live_max_overall_stall_duration = Some(Duration::from_secs(30));

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        mut items,
        events,
        handle,
    } = session;
    let log = EventLog::collect(events);
    let mut out = Vec::new();
    let error = read_until(&mut items, &mut out, |out| media(out).len() >= 2).await;
    assert!(error.is_none(), "{error:?}");

    // Planning goes on from the last MPD while its refreshes back off.
    clock.advance(Duration::from_secs(2));
    let error = read_until(&mut items, &mut out, |out| media(out).len() >= 4).await;
    assert!(error.is_none(), "{error:?}");
    tokio::time::timeout(TEST_TIMEOUT, async {
        while origin.mpd_serves() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("refreshes resume once the server stops rate limiting");
    origin.set_mpd(number_mpd(false, 12, "v"));
    let error = read_until(&mut items, &mut out, |_| false).await;
    assert!(error.is_none(), "{error:?}");
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert_two_track_stream(&out);
    assert_eq!(media(&out).len(), 5, "{}", describe(&out));
    assert_eq!(count_track(&out, 1), 5, "every video fragment");
    assert_eq!(count_track(&out, 2), 5, "every audio fragment");
    let events = log.finish().await;
    for number in 8..=12 {
        assert_eq!(downloads(&events, &format!("v/{number}.m4s")), 1);
        assert_eq!(downloads(&events, &format!("a/{number}.m4s")), 1);
    }
    // The initial fetch, four rate-limited refreshes, then successful ones.
    assert!(origin.hits("manifest.mpd") >= 6);
}

async fn assert_rate_limited_live_segment_is_retained(track: MediaTrack) {
    let origin = Origin::default();
    origin.add_av();
    origin.set_mpd(number_mpd(true, 0, "v"));
    let (prefix, segment, timescale) = match track {
        MediaTrack::Video => ("v", VIDEO_1, VIDEO_TIMESCALE),
        MediaTrack::Audio => ("a", AUDIO_1, AUDIO_TIMESCALE),
    };
    let held_path = format!("{prefix}/11.m4s");
    origin.rate_limit_file(
        &held_path,
        with_tfdt(segment, 10 * timescale),
        429,
        Some("12"),
        1,
    );
    let mut held = origin.gate(&held_path);
    // Register before starting: only the initial MPD may pass before the
    // later segment is downloaded, whatever the refresh scheduling order.
    let mut refresh = origin.gate_after("manifest.mpd", 1);
    origin.rate_limit_mpd(1, 1, Some("12"));
    let base = origin.clone().serve().await;
    let clock = live_clock(10);
    let mut config = config(Some(Arc::clone(&clock)));
    config.live_start = LiveStartPolicy::PresentationDelay(Some(Duration::from_secs(3)));
    // Keep the production live policies, including the 5 s gap timeout,
    // 10 s audio lag and 60 s overall stall limit.
    config.output = DashConfig::default().output;

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        mut items,
        events,
        handle,
    } = session;
    let log = EventLog::collect(events);
    let mut out = Vec::new();
    let error = read_until(&mut items, &mut out, |out| media(out).len() >= 2).await;
    assert!(error.is_none(), "{track:?}: {error:?}");

    clock.advance(Duration::from_secs(2));
    log.wait_for(|events| downloads(events, "v/12.m4s") == 1 && downloads(events, "a/12.m4s") == 1)
        .await;
    assert_eq!(downloads(&log.snapshot(), &held_path), 0);
    // Wait until both the held segment and the MPD refresh have already passed
    // rate-limiter admission and reached the mock origin before opening the
    // gates, so their two 12 s refusals overlap into one cool-down rather than
    // running back-to-back (24 s > TEST_TIMEOUT).
    held.wait_for_arrivals(1).await;
    refresh.wait_for_arrivals(1).await;
    // Both refusals ask for the same fixed cooldown. Even an answer to an
    // already admitted request extends it, so no choice of probe can let
    // segment 11 return before both default timeouts have elapsed.
    origin.set_mpd(number_mpd(false, 12, "v"));
    held.open();
    refresh.open();

    let error = read_until(&mut items, &mut out, |_| false).await;
    assert!(error.is_none(), "{track:?}: {error:?}");
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .expect("lifecycle finishes")
        .expect("lifecycle joins");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert_eq!(handle.dropped_events(), 0, "event counts are complete");
    assert_two_track_stream(&out);
    for (track_id, timescale) in [(1, VIDEO_TIMESCALE), (2, AUDIO_TIMESCALE)] {
        let actual: Vec<u64> = media(&out)
            .iter()
            .flat_map(|segment| fragments(&segment.data))
            .filter_map(|(_, fragment_track, decode_time)| {
                (fragment_track == track_id).then_some(decode_time)
            })
            .collect();
        let expected: Vec<u64> = (7..=11).map(|number| number * timescale).collect();
        assert_eq!(
            actual, expected,
            "{track:?}: track {track_id} recorded once"
        );
    }
    let events = log.finish().await;
    for number in 8..=12 {
        for prefix in ["v", "a"] {
            let path = format!("{prefix}/{number}.m4s");
            assert_eq!(downloads(&events, &path), 1, "{track:?}: {path}");
        }
    }
    assert!(
        events.iter().all(|event| !matches!(
            event,
            DownloadEvent::GapSkipped { .. } | DownloadEvent::TrackStalled { .. }
        )),
        "{track:?}: held media must not be skipped or dropped: {events:?}"
    );
    assert_eq!(origin.hits(&held_path), 2, "one refusal, then success");
    assert!(origin.hits("manifest.mpd") >= 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn rate_limited_video_is_retained_with_default_live_policies() {
    assert_rate_limited_live_segment_is_retained(MediaTrack::Video).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rate_limited_audio_is_retained_with_default_live_policies() {
    assert_rate_limited_live_segment_is_retained(MediaTrack::Audio).await;
}

fn failed_url(error: &Option<DownloadError>) -> Option<&str> {
    match error {
        Some(DownloadError::HttpStatus { url, .. }) => Some(url),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_init_that_cannot_be_fetched_fails_with_its_status() {
    let origin = Origin::default();
    origin.set_mpd(static_timeline_mpd());
    add_timeline_files(&origin);
    origin.add_file_failing("v/init.mp4", VIDEO_INIT, 404, u32::MAX);
    let base = origin.clone().serve().await;

    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, _, _) = drain(session).await;

    assert!(media(&items).is_empty(), "{}", describe(&items));
    assert!(
        failed_url(&error).is_some_and(|url| url.ends_with("/v/init.mp4")),
        "{error:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_audio_init_that_cannot_be_fetched_drops_only_the_audio() {
    let origin = Origin::default();
    origin.set_mpd(static_timeline_mpd());
    add_timeline_files(&origin);
    origin.add_file_failing("a/init.mp4", AUDIO_INIT, 404, u32::MAX);
    let base = origin.clone().serve().await;

    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, events, _) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(count_track(&items, 1), 2, "every video fragment");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, DownloadEvent::TrackDropped { .. })),
        "{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_stream_whose_init_cannot_be_fetched_fails_without_waiting() {
    let origin = Origin::default();
    origin.add_av();
    origin.add_file_failing("v/init.mp4", VIDEO_INIT, 404, u32::MAX);
    origin.set_mpd(number_mpd(true, 0, "v"));
    let base = origin.clone().serve().await;

    let session = start(
        &format!("{base}/manifest.mpd"),
        config(Some(live_clock(10))),
    )
    .await
    .expect("session starts");
    // The stall watchdog is 10 s; the failure must come from the init.
    let (items, error, _, _) = drain(session).await;

    assert!(media(&items).is_empty(), "{}", describe(&items));
    assert!(
        failed_url(&error).is_some_and(|url| url.ends_with("/v/init.mp4")),
        "{error:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mpd_refresh_failures_end_the_stream_after_the_retry_budget() {
    let origin = Origin::default();
    origin.add_av();
    origin.set_mpd(number_mpd(true, 0, "v"));
    origin.fail_mpd_after(1);
    let base = origin.clone().serve().await;

    let session = start(
        &format!("{base}/manifest.mpd"),
        config(Some(live_clock(10))),
    )
    .await
    .expect("session starts");
    let (_, error, _, terminal) = drain(session).await;

    assert!(
        matches!(error, Some(DownloadError::HttpStatus { status, .. }) if status == 500),
        "{error:?}"
    );
    assert!(matches!(terminal, DownloadTerminal::PipelineError(_)));
    // The initial fetch plus at most one refresh per allowed retry and the
    // last one (a refresh that fails before reaching the origin counts as
    // a failure without a hit).
    let fetches = origin.hits("manifest.mpd");
    assert!((2..=1 + 3).contains(&fetches), "{fetches} MPD fetches");
}

#[tokio::test(flavor = "multi_thread")]
async fn period_change_starts_a_new_file_epoch_without_cross_epoch_merging() {
    let origin = Origin::default();
    origin.add_file("a/init.mp4", AUDIO_INIT);
    // p1's video comes with another configuration.
    origin.add_file("p0/v/init.mp4", VIDEO_INIT);
    origin.add_file("p1/v/init.mp4", changed_init(VIDEO_INIT, 1));
    for period in ["p0", "p1"] {
        origin.add_numbered(&format!("{period}/v"), VIDEO_1, VIDEO_TIMESCALE);
        origin.add_numbered(&format!("{period}/a"), AUDIO_1, AUDIO_TIMESCALE);
    }
    let period = |id: &str, start: u64| {
        format!(
            r#"<Period id="{id}" start="PT{start}S">
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="{id}/v/$Number$.m4s" initialization="{id}/v/init.mp4" duration="1" timescale="1"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4">
      <SegmentTemplate media="{id}/a/$Number$.m4s" initialization="a/init.mp4" duration="1" timescale="1"/>
      <Representation id="a" bandwidth="24000"/>
    </AdaptationSet>
  </Period>"#
        )
    };
    origin.set_mpd(format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT4S">
  {}
  {}
</MPD>"#,
        period("p0", 0),
        period("p1", 2)
    ));
    let base = origin.clone().serve().await;

    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, _, terminal) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    let barrier = items
        .iter()
        .position(|item| {
            matches!(
                item,
                HlsData::EndMarker(Some(SplitReason::StreamStructureChange { .. }))
            )
        })
        .unwrap_or_else(|| panic!("no epoch barrier: {}", describe(&items)));
    assert!(matches!(
        items.get(barrier + 1),
        Some(HlsData::M4sData(M4sData::InitSegment(_)))
    ));
    assert_eq!(inits(&items).len(), 2);
    // Every item before the barrier belongs to the first Period, after it
    // to the second (shifted by its 2 s start).
    for (index, item) in items.iter().enumerate() {
        if let HlsData::M4sData(M4sData::Segment(segment)) = item {
            for (_, track, time) in fragments(&segment.data) {
                let timescale = if track == 1 {
                    VIDEO_TIMESCALE
                } else {
                    AUDIO_TIMESCALE
                };
                let in_second = time >= 2 * timescale;
                assert_eq!(
                    in_second,
                    index > barrier,
                    "fragment at {time} in item {index}"
                );
            }
        }
    }
    assert_two_track_stream(&items[barrier + 1..]);
}

/// A/V Periods of one-second `$Number$` segments sharing their inits:
/// `(id, start, availabilityTimeOffset)`, the last one open unless the MPD
/// is static and ends at `end_secs`.
fn shared_init_periods(periods: &[(&str, u64, u64)], end_secs: Option<u64>) -> String {
    let presentation = match end_secs {
        Some(end) => format!(r#"type="static" mediaPresentationDuration="PT{end}S""#),
        None => r#"type="dynamic" minimumUpdatePeriod="PT0.1S""#.to_owned(),
    };
    let periods: String = periods
        .iter()
        .map(|(id, start, offset)| {
            format!(
                r#"<Period id="{id}" start="PT{start}S">
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="{id}/v/$Number$.m4s" initialization="v/init.mp4" duration="1" timescale="1" availabilityTimeOffset="{offset}"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4">
      <SegmentTemplate media="{id}/a/$Number$.m4s" initialization="a/init.mp4" duration="1" timescale="1" availabilityTimeOffset="{offset}"/>
      <Representation id="a" bandwidth="24000"/>
    </AdaptationSet>
  </Period>"#
            )
        })
        .collect();
    format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" {presentation} availabilityStartTime="2024-01-01T00:00:00Z">
  {periods}
</MPD>"#
    )
}

/// What happens to p0's overhang video segment 12 (11–12 s) in
/// [`record_revealed_overhang`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Overhang {
    /// Written before p1 is revealed.
    Delivered,
    /// Still downloading when p1 is revealed.
    InFlight,
    /// Never produced by the server: it fails.
    Missing,
}

/// Records an open p0 planned through 12 s (its segments 11 and 12 reach
/// past 10 s), then p1 revealed from 10 s with the same inits, then the
/// end at 13 s. Returns the output and the origin.
async fn record_revealed_overhang(overhang: Overhang) -> (Vec<HlsData>, Origin) {
    record_revealed_overhang_with(overhang, false).await
}

/// [`record_revealed_overhang`], with p1's video at twice the timescale
/// under its own init when `rescaled`.
async fn record_revealed_overhang_with(
    overhang: Overhang,
    rescaled: bool,
) -> (Vec<HlsData>, Origin) {
    let origin = Origin::default();
    origin.add_file("v/init.mp4", VIDEO_INIT);
    origin.add_file("a/init.mp4", AUDIO_INIT);
    for period in ["p0", "p1"] {
        origin.add_numbered(&format!("{period}/v"), VIDEO_1, VIDEO_TIMESCALE);
        origin.add_numbered(&format!("{period}/a"), AUDIO_1, AUDIO_TIMESCALE);
    }
    let revealed_mpd = |periods: &[(&str, u64, u64)], end_secs: Option<u64>| {
        let mpd = shared_init_periods(periods, end_secs);
        match rescaled {
            true => mpd.replace(
                r#"media="p1/v/$Number$.m4s" initialization="v/init.mp4""#,
                r#"media="p1/v/$Number$.m4s" initialization="p1/v/init.mp4""#,
            ),
            false => mpd,
        }
    };
    if rescaled {
        origin.add_file("p1/v/init.mp4", double_timescale_init(VIDEO_INIT));
        let segment = double_timescale_segment(VIDEO_1).leak();
        origin.add_numbered("p1/v", segment, 2 * VIDEO_TIMESCALE);
    }
    let gate = match overhang {
        Overhang::InFlight => Some(origin.gate("p0/v/12.m4s")),
        Overhang::Missing => {
            origin.add_file_failing("p0/v/12.m4s", VIDEO_1, 404, u32::MAX);
            None
        }
        Overhang::Delivered => None,
    };
    origin.set_mpd(shared_init_periods(&[("p0", 0, 0)], None));
    let base = origin.clone().serve().await;
    let clock = live_clock(10);
    let mut config = config(Some(Arc::clone(&clock)));
    config.live_start = LiveStartPolicy::LiveEdge;
    // The newest video item waits for the audio after it only briefly.
    config.mux.max_audio_lag = Duration::from_millis(200);

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        mut items, handle, ..
    } = session;
    let mut out = Vec::new();
    wait_for_hit(&origin, "p0/v/10.m4s").await;
    clock.advance(Duration::from_secs(2));
    wait_for_hit(&origin, "p0/v/11.m4s").await;
    wait_for_hit(&origin, "p0/a/12.m4s").await;
    match overhang {
        Overhang::Delivered => {
            let error = read_until(&mut items, &mut out, |out| media(out).len() >= 3).await;
            assert!(error.is_none(), "{error:?}");
        }
        Overhang::Missing => wait_for_hit(&origin, "p0/v/12.m4s").await,
        Overhang::InFlight => {}
    }
    // p1 starts at 10 s and offers its third segment (12–13 s) a second
    // early. The clock stays at 12 s, so only a planner that consumed this
    // MPD can request it.
    origin.set_mpd(revealed_mpd(&[("p0", 0, 0), ("p1", 10, 1)], None));
    wait_for_hit(&origin, "p1/v/3.m4s").await;
    wait_for_hit(&origin, "p1/a/3.m4s").await;
    if let Some(gate) = gate {
        assert_eq!(origin.hits("p0/v/12.m4s"), 0, "still held");
        gate.open();
    }
    origin.set_mpd(revealed_mpd(&[("p0", 0, 0), ("p1", 10, 0)], Some(13)));
    let error = read_until(&mut items, &mut out, |_| false).await;
    assert!(error.is_none(), "{error:?}");
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    (out, origin)
}

/// The output is one file holding each second of video and audio from 9 s
/// to 13 s exactly once.
fn assert_one_file_each_second_once(out: &[HlsData]) {
    assert_eq!(inits(out).len(), 1, "{}", describe(out));
    assert!(
        !out.iter().any(|item| matches!(
            item,
            HlsData::EndMarker(Some(SplitReason::StreamStructureChange { .. }))
        )),
        "{}",
        describe(out)
    );
    assert_two_track_stream(out);
    let video: Vec<u64> = media(out)
        .iter()
        .flat_map(|segment| fragments(&segment.data))
        .filter(|(_, track, _)| *track == 1)
        .map(|(_, _, time)| time / VIDEO_TIMESCALE)
        .collect();
    assert_eq!(video, [9, 10, 11, 12], "{}", describe(out));
    let audio: Vec<u64> = media(out)
        .iter()
        .flat_map(|segment| fragments(&segment.data))
        .filter(|(_, track, _)| *track == 2)
        .map(|(_, _, time)| time / AUDIO_TIMESCALE)
        .collect();
    assert_eq!(audio, [9, 10, 11, 12], "{}", describe(out));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_period_revealed_inside_delivered_media_continues_the_same_file() {
    let (out, origin) = record_revealed_overhang(Overhang::Delivered).await;
    assert_one_file_each_second_once(&out);
    // p1's copy of 11–12 s was fetched in case p0's had failed.
    assert_eq!(origin.hits("p1/v/2.m4s"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn overhang_downloading_when_a_period_is_revealed_is_recorded_once() {
    let (out, origin) = record_revealed_overhang(Overhang::InFlight).await;
    assert_one_file_each_second_once(&out);
    assert_eq!(origin.hits("p0/v/12.m4s"), 1);
    assert_eq!(origin.hits("p1/v/2.m4s"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn overhang_the_server_never_produced_is_recorded_from_the_new_period() {
    let (out, origin) = record_revealed_overhang(Overhang::Missing).await;
    // 11–12 s comes from p1's segment 2.
    assert_one_file_each_second_once(&out);
    assert!(origin.hits("p0/v/12.m4s") >= 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_period_revealed_inside_written_media_under_another_init_drops_the_repeat() {
    let (out, origin) = record_revealed_overhang_with(Overhang::Delivered, true).await;
    // p0's file, then p1's under its own init from 12 s: p1's copies of
    // 10–12 s were written from p0 already.
    assert_eq!(inits(&out).len(), 2, "{}", describe(&out));
    let barrier = out
        .iter()
        .position(|item| {
            matches!(
                item,
                HlsData::EndMarker(Some(SplitReason::StreamStructureChange { .. }))
            )
        })
        .unwrap_or_else(|| panic!("no epoch barrier: {}", describe(&out)));
    let seconds = |items: &[HlsData], track: u32, timescale: u64| -> Vec<u64> {
        media(items)
            .iter()
            .flat_map(|segment| fragments(&segment.data))
            .filter(|(_, id, _)| *id == track)
            .map(|(_, _, time)| time / timescale)
            .collect()
    };
    let (before, after) = out.split_at(barrier);
    assert_eq!(seconds(before, 1, VIDEO_TIMESCALE), [9, 10, 11]);
    assert_eq!(seconds(after, 1, 2 * VIDEO_TIMESCALE), [12]);
    assert_eq!(seconds(before, 2, AUDIO_TIMESCALE), [9, 10, 11]);
    assert_eq!(seconds(after, 2, AUDIO_TIMESCALE), [12]);
    assert_two_track_stream(&after[1..]);
    assert_eq!(origin.hits("p1/v/2.m4s"), 1);
}

/// A/V `$Number$` presentation whose video path names the Representation;
/// `early` makes video segments available a second ahead of the clock.
fn switch_mpd(dynamic: bool, video_id: &str, early: bool) -> String {
    let presentation = if dynamic {
        r#"type="dynamic" minimumUpdatePeriod="PT0.1S""#
    } else {
        r#"type="static" mediaPresentationDuration="PT11S""#
    };
    let offset = if early {
        r#" availabilityTimeOffset="1""#
    } else {
        ""
    };
    format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" {presentation} availabilityStartTime="2024-01-01T00:00:00Z">
  <Period id="p0" start="PT0S">
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="$RepresentationID$/$Number$.m4s" initialization="$RepresentationID$/init.mp4" duration="1" timescale="1"{offset}/>
      <Representation id="{video_id}" bandwidth="40000"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4">
      <SegmentTemplate media="a/$Number$.m4s" initialization="a/init.mp4" duration="1" timescale="1"/>
      <Representation id="a" bandwidth="24000"/>
    </AdaptationSet>
  </Period>
</MPD>"#
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn representation_switch_is_an_epoch_change() {
    let origin = Origin::default();
    origin.add_av();
    origin.add_file("v-hd/init.mp4", VIDEO_INIT);
    origin.add_file("v-sd/init.mp4", changed_init(VIDEO_INIT, 1));
    origin.add_numbered("v-hd", VIDEO_1, VIDEO_TIMESCALE);
    origin.add_numbered("v-sd", VIDEO_1, VIDEO_TIMESCALE);
    origin.set_mpd(switch_mpd(true, "v-hd", false));
    let base = origin.clone().serve().await;
    let clock = live_clock(10);
    let mut config = config(Some(Arc::clone(&clock)));
    config.live_start = LiveStartPolicy::LiveEdge;

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        mut items, handle, ..
    } = session;
    let mut out = Vec::new();
    wait_for_hit(&origin, "v-hd/10.m4s").await;
    wait_for_hit(&origin, "a/10.m4s").await;
    // The replacement offers segment 11 a second early. The clock stays at
    // 10 s, so only a planner that consumed the replacement can request it:
    // the request proves the switch was planned, with no clock race.
    origin.set_mpd(switch_mpd(true, "v-sd", true));
    wait_for_hit(&origin, "v-sd/11.m4s").await;
    // Audio segment 11 completes the audio of video segment 10.
    clock.advance(Duration::from_secs(1));
    assert!(
        read_until(&mut items, &mut out, |out| !media(out).is_empty())
            .await
            .is_none()
    );
    // At 11 s the early offer covers segment 12 too; the final MPD ends at
    // 11 s, so it is only recorded if planned before that MPD is published.
    wait_for_hit(&origin, "v-sd/12.m4s").await;
    origin.set_mpd(switch_mpd(false, "v-sd", false));
    assert!(read_until(&mut items, &mut out, |_| false).await.is_none());
    tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .unwrap()
        .unwrap();

    assert!(
        out.iter().any(|item| matches!(
            item,
            HlsData::EndMarker(Some(SplitReason::StreamStructureChange { description }))
                if description.contains("v-hd") && description.contains("v-sd")
        )),
        "{}",
        describe(&out)
    );
    assert_eq!(inits(&out).len(), 2);
    let video: Vec<u64> = media(&out)
        .iter()
        .flat_map(|segment| fragments(&segment.data))
        .filter(|(_, track, _)| *track == 1)
        .map(|(_, _, time)| time / VIDEO_TIMESCALE)
        .collect();
    // Segment 10 under v-hd; 11 and 12 (offered a second early) under v-sd.
    assert_eq!(video, [9, 10, 11]);
    assert_eq!(origin.hits("v-hd/11.m4s"), 0);
    assert_eq!(origin.hits("v-sd/10.m4s"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn stalled_audio_does_not_hold_back_video() {
    let origin = Origin::default();
    origin.set_mpd(static_timeline_mpd());
    add_timeline_files(&origin);
    // Audio media is held until the video has been written.
    let audio = origin.gate("a/t");
    let base = origin.clone().serve().await;
    let mut config = config(None);
    config.mux.max_audio_lag = Duration::from_millis(200);

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        mut items,
        mut events,
        handle,
    } = session;
    let mut out = Vec::new();
    assert!(
        read_until(&mut items, &mut out, |out| count_track(out, 1) >= 2)
            .await
            .is_none(),
        "video is written while no audio can arrive"
    );
    assert_eq!(count_track(&out, 2), 0);
    audio.open();
    assert!(read_until(&mut items, &mut out, |_| false).await.is_none());
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert!(ends_with_end_of_stream(&out));
    let mut stalled = false;
    while let Ok(Some(event)) =
        tokio::time::timeout(Duration::from_millis(100), events.next()).await
    {
        stalled |= matches!(
            event,
            DownloadEvent::TrackStalled {
                track: MediaTrack::Audio,
                ..
            }
        );
    }
    assert!(stalled, "a stall event was emitted");
}

#[tokio::test(flavor = "multi_thread")]
async fn protected_and_webm_presentations_are_rejected_with_typed_errors() {
    let origin = Origin::default();
    let base = origin.clone().serve().await;
    let url = format!("{base}/manifest.mpd");
    for body in [
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S">
  <Period><AdaptationSet mimeType="video/mp4">
    <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>
    <SegmentTemplate media="$Number$.m4s" initialization="init.mp4" duration="1" timescale="1"/>
    <Representation id="v" bandwidth="1"/>
  </AdaptationSet></Period>
</MPD>"#,
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S">
  <Period><AdaptationSet mimeType="video/webm">
    <SegmentTemplate media="$Number$.webm" initialization="init.webm" duration="1" timescale="1"/>
    <Representation id="v" bandwidth="1"/>
  </AdaptationSet></Period>
</MPD>"#,
    ] {
        origin.set_mpd(body);
        let error = start(&url, config(None))
            .await
            .err()
            .expect("unsupported presentation fails to start");
        assert!(
            matches!(
                error,
                DownloadError::Unsupported {
                    protocol: "dash",
                    ..
                }
            ),
            "{error:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_stream_cancels_the_session() {
    let origin = Origin::default();
    origin.add_av();
    origin.set_mpd(number_mpd(true, 0, "v"));
    let base = origin.clone().serve().await;

    let session = start(
        &format!("{base}/manifest.mpd"),
        config(Some(live_clock(10))),
    )
    .await
    .expect("session starts");
    let DownloadSession {
        mut items, handle, ..
    } = session;
    let mut out = Vec::new();
    assert!(
        read_until(&mut items, &mut out, |out| !media(out).is_empty())
            .await
            .is_none()
    );
    drop(items);

    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .expect("cancellation finishes the session")
        .unwrap();
    assert_eq!(terminal, DownloadTerminal::Cancelled);
    let fetches = origin.hits("manifest.mpd");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        origin.hits("manifest.mpd"),
        fetches,
        "nothing polls after cancel"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sources_fail_over_to_the_next_mpd() {
    let broken = Origin::default();
    broken.mpd_status(404);
    let broken_base = broken.clone().serve().await;

    let origin = Origin::default();
    origin.set_mpd(static_timeline_mpd());
    add_timeline_files(&origin);
    let base = origin.clone().serve().await;

    let downloader = MesioDownloader::new(MesioConfig {
        dash: config(None),
        ..Default::default()
    });
    let request = DownloadRequest::from_url(&format!("{broken_base}/manifest.mpd"))
        .expect("valid URL")
        .add_source(ContentSource::new(format!("{broken_base}/manifest.mpd"), 0))
        .add_source(ContentSource::new(format!("{base}/manifest.mpd"), 1));
    let session = downloader.start(request).await.expect("session starts");
    assert!(matches!(session, DownloaderSession::Dash(_)));
    let session = session.into_dash().unwrap();
    let (items, error, events, terminal) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert_eq!(count_track(&items, 1), 2);
    let selected: Vec<(String, u32)> = events
        .iter()
        .filter_map(|event| match event {
            DownloadEvent::SourceSelected { url, attempt, .. } => Some((url.to_string(), *attempt)),
            _ => None,
        })
        .collect();
    assert_eq!(
        selected,
        [
            (format!("{broken_base}/manifest.mpd"), 1),
            (format!("{base}/manifest.mpd"), 2),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn request_options_override_the_track_selection() {
    let origin = Origin::default();
    origin.set_mpd(static_timeline_mpd());
    add_timeline_files(&origin);
    let base = origin.clone().serve().await;

    let downloader = downloader(config(None));
    let mut selection = config(None).selection;
    selection.include_audio = false;
    let request = DownloadRequest::from_url(&format!("{base}/manifest.mpd"))
        .unwrap()
        .with_protocol(ProtocolSelection::Dash(DashRequestOptions {
            selection: Some(selection),
        }));
    let session = downloader
        .start_dash(request)
        .await
        .expect("session starts");
    let (items, error, _, _) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(count_track(&items, 2), 0);
    let requested: HashSet<&str> = ["a/init.mp4", "a/t0.m4s"].into();
    for path in requested {
        assert_eq!(origin.hits(path), 0, "{path}");
    }
}

/// A static A/V presentation of `count` one-second `$Number$` segments.
fn long_static(origin: &Origin, count: u64) -> String {
    origin.add_av();
    number_mpd(false, count, "v")
}

/// Media segments the origin served under `prefix/`.
fn segment_hits(origin: &Origin, prefix: &str) -> u64 {
    origin
        .0
        .lock()
        .unwrap()
        .hits
        .iter()
        .filter(|(path, _)| path.starts_with(prefix) && path.ends_with(".m4s"))
        .map(|(_, hits)| *hits)
        .sum()
}

/// Waits until downloads stop although segments remain: with nobody
/// reading the items, every buffer between the origin and the consumer is
/// full and the engine's last delivery is blocked.
async fn wait_until_backpressured(origin: &Origin, total: u64) {
    tokio::time::timeout(TEST_TIMEOUT, async {
        let mut last = u64::MAX;
        loop {
            let served = segment_hits(origin, "v/");
            if served == last && served > 0 {
                break;
            }
            last = served;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .expect("downloads stall behind the unread consumer");
    let served = segment_hits(origin, "v/");
    assert!(
        served < total,
        "the presentation must outlast the buffers ({served} of {total} served)"
    );
}

/// One track, minimal buffers: what is downloaded before backpressure stops
/// the pipeline stays far below the presentation length.
fn backpressure_config() -> DashConfig {
    let mut config = config(None);
    config.selection.include_audio = false;
    config.scheduler.download_concurrency = 1;
    config.scheduler.processed_segment_buffer_multiplier = 1;
    config.engine.max_pending_items = 1;
    config
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_session_whose_consumer_stopped_reading_finishes() {
    let origin = Origin::default();
    let mpd = long_static(&origin, 200);
    origin.set_mpd(mpd);
    let base = origin.clone().serve().await;

    let session = start(&format!("{base}/manifest.mpd"), backpressure_config())
        .await
        .expect("session starts");
    // Hold the item stream without reading it until output is saturated.
    let DownloadSession {
        items: _held,
        handle,
        ..
    } = session;
    wait_until_backpressured(&origin, 200).await;
    handle.cancel();
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .expect("a saturated session still finishes on cancel")
        .unwrap();
    assert_eq!(terminal, DownloadTerminal::Cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_failover_session_whose_consumer_stopped_reading_finishes() {
    let origin = Origin::default();
    let mpd = long_static(&origin, 200);
    origin.set_mpd(mpd);
    let base = origin.clone().serve().await;

    let downloader = MesioDownloader::new(MesioConfig {
        dash: backpressure_config(),
        ..Default::default()
    });
    let url = format!("{base}/manifest.mpd");
    let request = DownloadRequest::from_url(&url)
        .unwrap()
        .add_source(ContentSource::new(url.clone(), 0));
    let session = downloader
        .start_dash(request)
        .await
        .expect("session starts");
    let DownloadSession {
        items: _held,
        handle,
        ..
    } = session;
    wait_until_backpressured(&origin, 200).await;
    handle.cancel();
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .expect("the failover task finishes on cancel")
        .unwrap();
    assert_eq!(terminal, DownloadTerminal::Cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn many_short_periods_keep_every_init_until_its_media_is_written() {
    let origin = Origin::default();
    origin.add_file("a/init.mp4", AUDIO_INIT);
    let periods: String = (0..10)
        .map(|index| {
            // Every Period has its own video configuration, so every init
            // is needed for its own media.
            origin.add_file(
                &format!("p{index}/v/init.mp4"),
                changed_init(VIDEO_INIT, index),
            );
            origin.add_numbered(&format!("p{index}/v"), VIDEO_1, VIDEO_TIMESCALE);
            origin.add_numbered(&format!("p{index}/a"), AUDIO_1, AUDIO_TIMESCALE);
            format!(
                r#"<Period id="p{index}" duration="PT1S">
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="p{index}/v/$Number$.m4s" initialization="p{index}/v/init.mp4" duration="1" timescale="1"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4">
      <SegmentTemplate media="p{index}/a/$Number$.m4s" initialization="a/init.mp4" duration="1" timescale="1"/>
      <Representation id="a" bandwidth="24000"/>
    </AdaptationSet>
  </Period>"#
            )
        })
        .collect();
    origin.set_mpd(format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static">{periods}</MPD>"#
    ));
    let base = origin.clone().serve().await;

    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, _, terminal) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert_eq!(inits(&items).len(), 10, "{}", describe(&items));
    assert_eq!(count_track(&items, 1), 10, "no media lost its init");
    assert_eq!(count_track(&items, 2), 10);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_later_protected_period_ends_the_recording_with_a_typed_error() {
    let origin = Origin::default();
    origin.add_av();
    origin.set_mpd(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static">
  <Period id="clear" duration="PT2S">
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="v/$Number$.m4s" initialization="v/init.mp4" duration="1" timescale="1"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
  </Period>
  <Period id="drm" duration="PT2S">
    <AdaptationSet mimeType="video/mp4">
      <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>
      <SegmentTemplate media="d/$Number$.m4s" initialization="d/init.mp4" duration="1" timescale="1"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
  </Period>
</MPD>"#,
    );
    let base = origin.clone().serve().await;

    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, _, terminal) = drain(session).await;

    assert_eq!(count_track(&items, 1), 2, "the clear Period is recorded");
    assert!(
        matches!(
            error,
            Some(DownloadError::Unsupported {
                protocol: "dash",
                ..
            })
        ),
        "{error:?}"
    );
    assert!(matches!(terminal, DownloadTerminal::PipelineError(_)));
    assert_eq!(origin.hits("d/init.mp4"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn engine_output_splits_through_the_hls_pipeline_at_independent_items() {
    use hls_fix::{HlsPipeline, HlsPipelineConfig};
    use pipeline_common::PipelineConfig;
    use pipeline_common::{ManualSplitControl, PipelineError, PipelineProvider, StreamerContext};

    let origin = Origin::default();
    let mpd = long_static(&origin, 6);
    origin.set_mpd(mpd);
    let base = origin.clone().serve().await;
    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, _, _) = drain(session).await;
    assert!(error.is_none(), "{error:?}");

    let control = Arc::new(ManualSplitControl::default());
    control.enable();
    control
        .request(Duration::from_secs(30))
        .expect("manual cut requested");
    let context = Arc::new(
        StreamerContext::new(tokio_util::sync::CancellationToken::new())
            .with_manual_split(Arc::clone(&control)),
    );
    let common = PipelineConfig {
        max_duration: Some(Duration::from_millis(2500)),
        ..PipelineConfig::default()
    };
    let pipeline =
        HlsPipeline::with_config(context, &common, HlsPipelineConfig::default()).build_pipeline();
    let mut output = Vec::new();
    pipeline
        .run(
            items.into_iter().map(Ok::<_, PipelineError>),
            &mut |item: Result<HlsData, PipelineError>| output.push(item.expect("processed")),
        )
        .expect("pipeline runs");

    let mut files: Vec<Vec<&HlsData>> = vec![Vec::new()];
    let mut reasons = Vec::new();
    for item in &output {
        match item {
            HlsData::EndMarker(reason) => {
                reasons.push(reason.clone());
                files.push(Vec::new());
            }
            item => files.last_mut().unwrap().push(item),
        }
    }
    assert!(
        reasons
            .iter()
            .any(|reason| matches!(reason, Some(SplitReason::Manual { .. }))),
        "{reasons:?}"
    );
    assert!(
        reasons
            .iter()
            .any(|reason| matches!(reason, Some(SplitReason::DurationLimit))),
        "{reasons:?}"
    );
    let files: Vec<_> = files.into_iter().filter(|file| !file.is_empty()).collect();
    assert!(files.len() >= 3, "{} files", files.len());
    for file in files {
        // Every file starts with the two-track init, then an item that
        // starts both tracks independently.
        let Some(HlsData::M4sData(M4sData::InitSegment(init))) = file.first() else {
            panic!("a file without its init");
        };
        let check = IndependentFragmentCheck::from_init(&init.data).expect("two-track init");
        let Some(HlsData::M4sData(M4sData::Segment(first))) = file.get(1) else {
            panic!("a file without media");
        };
        assert!(check.is_independent(&first.data));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn presentations_longer_than_the_planning_window_are_recorded_whole() {
    let origin = Origin::default();
    let mpd = long_static(&origin, 300);
    origin.set_mpd(mpd);
    let base = origin.clone().serve().await;
    let mut config = config(None);
    config.selection.include_audio = false;

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let (items, error, events, terminal) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert_eq!(count_track(&items, 1), 300);
    for number in [1, 256, 257, 300] {
        assert_eq!(
            downloads(&events, &format!("v/{number}.m4s")),
            1,
            "segment {number}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_static_segment_outlasting_many_later_ones_is_still_recorded() {
    let origin = Origin::default();
    let mpd = long_static(&origin, 300);
    origin.set_mpd(mpd);
    let held = origin.gate("v/10.m4s");
    let base = origin.clone().serve().await;
    let mut config = config(None);
    config.selection.include_audio = false;

    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    // Segment 10 is answered only once nothing else is downloading: by
    // then, far more later segments than the reorder buffer holds could
    // have completed.
    let release = {
        let origin = origin.clone();
        tokio::spawn(async move {
            wait_until_backpressured(&origin, 300).await;
            held.open();
        })
    };
    let (items, error, _, terminal) = drain(session).await;
    release.await.expect("segment 10 is released");

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    let seconds: Vec<u64> = media(&items)
        .iter()
        .flat_map(|segment| fragments(&segment.data))
        .map(|(_, _, time)| time / VIDEO_TIMESCALE)
        .collect();
    assert_eq!(seconds, (0..300).collect::<Vec<_>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_static_presentation_with_a_protected_first_period_fails_typed() {
    let origin = Origin::default();
    origin.add_av();
    origin.set_mpd(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static">
  <Period id="drm" duration="PT2S">
    <AdaptationSet mimeType="video/mp4">
      <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>
      <SegmentTemplate media="d/$Number$.m4s" initialization="d/init.mp4" duration="1" timescale="1"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
  </Period>
  <Period id="clear" duration="PT2S">
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="v/$Number$.m4s" initialization="v/init.mp4" duration="1" timescale="1"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
  </Period>
</MPD>"#,
    );
    let base = origin.clone().serve().await;

    let error = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .err()
        .expect("the first Period cannot be skipped");
    assert!(
        matches!(
            error,
            DownloadError::Unsupported {
                protocol: "dash",
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(segment_hits(&origin, "v/"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_audio_only_period_between_video_periods_is_recorded_in_order() {
    let origin = Origin::default();
    origin.add_file("v/init.mp4", VIDEO_INIT);
    origin.add_file("a/init.mp4", AUDIO_INIT);
    let video = |id: &str| {
        format!(
            r#"<AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="{id}/v/$Number$.m4s" initialization="v/init.mp4" duration="1" timescale="1"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>"#
        )
    };
    let audio = |id: &str| {
        format!(
            r#"<AdaptationSet mimeType="audio/mp4">
      <SegmentTemplate media="{id}/a/$Number$.m4s" initialization="a/init.mp4" duration="1" timescale="1"/>
      <Representation id="a" bandwidth="24000"/>
    </AdaptationSet>"#
        )
    };
    for id in ["p0", "p1", "p2"] {
        origin.add_numbered(&format!("{id}/v"), VIDEO_1, VIDEO_TIMESCALE);
        origin.add_numbered(&format!("{id}/a"), AUDIO_1, AUDIO_TIMESCALE);
    }
    origin.set_mpd(format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static">
  <Period id="p0" duration="PT2S">{}{}</Period>
  <Period id="p1" duration="PT2S">{}</Period>
  <Period id="p2" duration="PT2S">{}{}</Period>
</MPD>"#,
        video("p0"),
        audio("p0"),
        audio("p1"),
        video("p2"),
        audio("p2"),
    ));
    let base = origin.clone().serve().await;

    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, _, terminal) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert_eq!(origin.hits("p1/v/1.m4s"), 0);
    // Three epochs: A/V, audio only, A/V.
    let mut epochs: Vec<Vec<&HlsData>> = vec![Vec::new()];
    for item in &items {
        match item {
            HlsData::EndMarker(Some(SplitReason::StreamStructureChange { .. })) => {
                epochs.push(Vec::new())
            }
            HlsData::EndMarker(Some(SplitReason::EndOfStream)) => {}
            item => epochs.last_mut().unwrap().push(item),
        }
    }
    assert_eq!(epochs.len(), 3, "{}", describe(&items));
    // (track ID, decode time in seconds) of every fragment of an epoch.
    let content = |epoch: &[&HlsData]| -> (bool, Vec<(u32, f64)>) {
        let Some(HlsData::M4sData(M4sData::InitSegment(init))) = epoch.first() else {
            panic!("an epoch without its init");
        };
        let info = mp4::isobmff::parse_init_segment(&init.data);
        assert_eq!(info.audio_codec, Some("AAC"));
        let mut fragments_seen = Vec::new();
        for item in &epoch[1..] {
            let HlsData::M4sData(M4sData::Segment(segment)) = item else {
                panic!("an init inside an epoch");
            };
            for (_, track, time) in fragments(&segment.data) {
                let timescale = if info.video_codec.is_some() && track == 1 {
                    VIDEO_TIMESCALE
                } else {
                    AUDIO_TIMESCALE
                };
                fragments_seen.push((track, time as f64 / timescale as f64));
            }
        }
        (info.video_codec.is_some(), fragments_seen)
    };
    let (first_video, first) = content(&epochs[0]);
    let (gap_video, gap) = content(&epochs[1]);
    let (last_video, last) = content(&epochs[2]);
    assert!(first_video && !gap_video && last_video);
    assert_eq!(
        first.len(),
        4,
        "two video and two audio fragments: {first:?}"
    );
    assert_eq!(gap, [(1, 2.0), (1, 3.0)], "p1's audio, on its own track");
    assert_eq!(last.len(), 4, "{last:?}");
    assert!(last.iter().all(|&(_, time)| time >= 4.0));
    for segment in media(&items[..]) {
        assert!(segment.segment.duration > 0.0 || fragments(&segment.data).is_empty());
    }
}

fn stalled_or_dropped(events: &[DownloadEvent]) -> Vec<&DownloadEvent> {
    events
        .iter()
        .filter(|event| {
            matches!(
                event,
                DownloadEvent::TrackStalled { .. } | DownloadEvent::TrackDropped { .. }
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn audio_appearing_after_a_video_only_start_is_not_recorded() {
    let origin = Origin::default();
    origin.add_file("v/init.mp4", VIDEO_INIT);
    origin.add_file("a/init.mp4", AUDIO_INIT);
    for id in ["p0", "p1"] {
        origin.add_numbered(&format!("{id}/v"), VIDEO_1, VIDEO_TIMESCALE);
        origin.add_numbered(&format!("{id}/a"), AUDIO_1, AUDIO_TIMESCALE);
    }
    let video = |id: &str| {
        format!(
            r#"<AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="{id}/v/$Number$.m4s" initialization="v/init.mp4" duration="1" timescale="1"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>"#
        )
    };
    origin.set_mpd(format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static">
  <Period id="p0" duration="PT2S">{}</Period>
  <Period id="p1" duration="PT2S">{}
    <AdaptationSet mimeType="audio/mp4">
      <SegmentTemplate media="p1/a/$Number$.m4s" initialization="a/init.mp4" duration="1" timescale="1"/>
      <Representation id="a" bandwidth="24000"/>
    </AdaptationSet>
  </Period>
</MPD>"#,
        video("p0"),
        video("p1"),
    ));
    let base = origin.clone().serve().await;

    // The default selection asks for audio, which only p1 carries.
    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("session starts");
    let (items, error, events, terminal) = drain(session).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert!(ends_with_end_of_stream(&items));
    let stalled = stalled_or_dropped(&events);
    assert!(stalled.is_empty(), "{stalled:?}");
    assert_eq!(count_track(&items, 1), 4, "{}", describe(&items));
    assert!(inits(&items).iter().all(|init| {
        let info = mp4::isobmff::parse_init_segment(init);
        info.video_codec.is_some() && info.audio_codec.is_none()
    }));
    assert_eq!(origin.hits("a/init.mp4"), 0);
    assert_eq!(origin.hits("p1/a/1.m4s"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_subtitles_do_not_count_against_the_media_tracks() {
    let origin = Origin::default();
    origin.add_av();
    origin.set_mpd(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S">
  <Period>
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate media="v/$Number$.m4s" initialization="v/init.mp4" duration="1" timescale="1"/>
      <Representation id="v" bandwidth="40000"/>
    </AdaptationSet>
    <AdaptationSet contentType="text" mimeType="text/vtt" lang="en">
      <Representation id="subtitles" bandwidth="100">
        <BaseURL>subtitles.vtt</BaseURL>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#,
    );
    let base = origin.clone().serve().await;

    // Default selection asks for audio too; the only rejection is text.
    let session = start(&format!("{base}/manifest.mpd"), config(None))
        .await
        .expect("video and rejected subtitles still record");
    let (items, error, _, terminal) = drain(session).await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert_eq!(count_track(&items, 1), 2);
}

/// Consecutive live MPDs from a TikTok origin (sanitised: media paths
/// rewritten for this origin; each carries its response `Date` in a
/// `served` comment). Its edges alternate between describing the newest
/// segment at `t="0"` with `availabilityStartTime` moved to the response
/// time, and describing real media times that lie ~45 minutes past
/// `availabilityStartTime`. Segment numbers agree throughout.
const TIKTOK_LIVE: [&str; 18] = [
    include_str!("fixtures/dash/tiktok-live/01.mpd"),
    include_str!("fixtures/dash/tiktok-live/02.mpd"),
    include_str!("fixtures/dash/tiktok-live/03.mpd"),
    include_str!("fixtures/dash/tiktok-live/04.mpd"),
    include_str!("fixtures/dash/tiktok-live/05.mpd"),
    include_str!("fixtures/dash/tiktok-live/06.mpd"),
    include_str!("fixtures/dash/tiktok-live/07.mpd"),
    include_str!("fixtures/dash/tiktok-live/08.mpd"),
    include_str!("fixtures/dash/tiktok-live/09.mpd"),
    include_str!("fixtures/dash/tiktok-live/10.mpd"),
    include_str!("fixtures/dash/tiktok-live/11.mpd"),
    include_str!("fixtures/dash/tiktok-live/12.mpd"),
    include_str!("fixtures/dash/tiktok-live/13.mpd"),
    include_str!("fixtures/dash/tiktok-live/14.mpd"),
    include_str!("fixtures/dash/tiktok-live/15.mpd"),
    include_str!("fixtures/dash/tiktok-live/16.mpd"),
    include_str!("fixtures/dash/tiktok-live/17.mpd"),
    include_str!("fixtures/dash/tiktok-live/18.mpd"),
];

/// The server time a fixture MPD was served at.
fn served(mpd: &str) -> Timestamp {
    let (_, rest) = mpd.split_once("<!-- served: ").expect("served comment");
    let (time, _) = rest.split_once(" -->").expect("served comment end");
    jiff::fmt::temporal::DateTimeParser::new()
        .parse_timestamp(time)
        .expect("served time")
}

/// The newest segment number a fixture MPD lists (both of its timelines
/// list the same numbers).
fn newest_listed(mpd: &str) -> u64 {
    let (_, rest) = mpd.split_once(r#"startNumber=""#).expect("startNumber");
    let (start, _) = rest.split_once('"').expect("startNumber end");
    let entries = mpd.matches("<S ").count() as u64 / 2;
    start.parse::<u64>().expect("numeric startNumber") + entries - 1
}

#[tokio::test(flavor = "multi_thread")]
async fn alternating_live_mpd_descriptions_record_every_segment_once_in_one_epoch() {
    let origin = Origin::default();
    origin.add_av();
    let clock = Arc::new(ManualClock::new(ast()));
    // Description `d` (1-based) tags its media URLs with `?d={d}` and is
    // refreshed as often as this test steps through them.
    let tagged = |description: u32, mpd: &str| {
        mpd.replace(
            r#"minimumUpdatePeriod="PT1.000S""#,
            r#"minimumUpdatePeriod="PT0.05S""#,
        )
        .replace(
            r#"media="v/$Number$.m4s""#,
            &format!(r#"media="v/$Number$.m4s?d={description}""#),
        )
        .replace(
            r#"media="a/$Number$.m4s""#,
            &format!(r#"media="a/$Number$.m4s?d={description}""#),
        )
    };
    // Half a second into each response's second, as the `Date` header
    // truncates.
    let at = |mpd: &str| served(mpd) + jiff::SignedDuration::from_millis(500);
    let newest: Vec<u64> = TIKTOK_LIVE.iter().map(|mpd| newest_listed(mpd)).collect();
    // Each description must be observably planned (see below): one that
    // offers nothing new is seen through the newest segment held back since
    // the previous one, so two of those may not follow each other.
    assert!(
        newest
            .windows(3)
            .all(|run| !(run[0] == run[1] && run[1] == run[2])),
        "{newest:?}"
    );

    origin.hold(newest[0], 1);
    origin.serve_next_mpd(tagged(1, TIKTOK_LIVE[0]), at(TIKTOK_LIVE[0]), &clock);
    let base = origin.clone().serve().await;
    let mut config = config(Some(Arc::clone(&clock)));
    // A held segment is retried until the next description releases it.
    config.fetcher.max_segment_retries = 10_000;
    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    let DownloadSession {
        mut items,
        events,
        handle,
    } = session;
    let log = EventLog::collect(events);
    let reader = tokio::spawn(async move {
        let mut out = Vec::new();
        let error = read_until(&mut items, &mut out, |_| false).await;
        (out, error)
    });

    // One description per refresh, each confirmed planned by both tracks
    // before the next is served: a request tagged with its `d` comes only
    // from work planned or reissued from it. The newest number is held
    // back (404) until a later description, so a description that adds no
    // number still reissues it under its own tag.
    for (index, mpd) in TIKTOK_LIVE.iter().enumerate() {
        let description = index as u32 + 1;
        if index > 0 {
            if newest[index] > newest[index - 1] {
                origin.hold(newest[index], description);
            }
            origin.serve_next_mpd(tagged(description, mpd), at(mpd), &clock);
        }
        tokio::time::timeout(TEST_TIMEOUT, async {
            while !(origin.saw_description("v", description)
                && origin.saw_description("a", description))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("description {description} was never planned by both tracks"));
    }
    // The stream ends with the last description, now static.
    let last = TIKTOK_LIVE[TIKTOK_LIVE.len() - 1];
    let ended = tagged(TIKTOK_LIVE.len() as u32 + 1, last)
        .replace(r#"type="dynamic""#, r#"type="static""#)
        .replace(r#" minimumUpdatePeriod="PT0.05S""#, "")
        .replace(r#" timeShiftBufferDepth="PT12.000S""#, "");
    origin.serve_next_mpd(ended, at(last), &clock);

    let (out, error) = tokio::time::timeout(TEST_TIMEOUT, reader)
        .await
        .expect("the stream ends")
        .expect("reader joins");
    assert!(error.is_none(), "{error:?}");
    let terminal = tokio::time::timeout(TEST_TIMEOUT, handle.join())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(terminal, DownloadTerminal::AuthoritativeEnd);
    assert!(ends_with_end_of_stream(&out), "{}", describe(&out));
    assert_eq!(inits(&out).len(), 1, "one epoch: {}", describe(&out));
    assert!(
        !out.iter().any(|item| matches!(
            item,
            HlsData::EndMarker(Some(SplitReason::StreamStructureChange { .. }))
        )),
        "{}",
        describe(&out)
    );
    assert_two_track_stream(&out);
    let video: Vec<u64> = media(&out)
        .iter()
        .flat_map(|segment| fragments(&segment.data))
        .filter(|(_, track, _)| *track == 1)
        .map(|(_, _, time)| time / VIDEO_TIMESCALE + 1)
        .collect();
    assert_eq!(video, (1319..=1331).collect::<Vec<_>>());

    let events = log.finish().await;
    for number in 1319..=1331 {
        for track in ["v", "a"] {
            assert_eq!(
                downloads(&events, &format!("{track}/{number}.m4s")),
                1,
                "{track}/{number}"
            );
        }
    }
    assert_eq!(downloads(&events, "v/init.mp4"), 1);
    assert_eq!(downloads(&events, "a/init.mp4"), 1);
    assert_eq!(origin.hits("v/1318.m4s"), 0);
    assert_eq!(origin.hits("v/1332.m4s"), 0);
}

/// A/V `$Number$` timelines of one-second segments from `start_number`,
/// the first at `first_secs`, anchored `ast_secs` after [`ast`].
fn numbered_timeline_mpd(ast_secs: i64, start_number: u64, first_secs: u64) -> String {
    let ast = (ast() + jiff::SignedDuration::from_secs(ast_secs)).to_string();
    let t = first_secs * 1000;
    let template = |track: &str| {
        format!(
            r#"<SegmentTemplate media="{track}/$Number$.m4s" initialization="{track}/init.mp4" timescale="1000" startNumber="{start_number}">
        <SegmentTimeline><S t="{t}" d="1000" r="2"/></SegmentTimeline>
      </SegmentTemplate>"#
        )
    };
    let (video, audio) = (template("v"), template("a"));
    format!(
        r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="dynamic" availabilityStartTime="{ast}" minimumUpdatePeriod="PT0.1S" timeShiftBufferDepth="PT10S">
  <Period id="p0" start="PT0S">
    <AdaptationSet mimeType="video/mp4">
      {video}
      <Representation id="v" bandwidth="40000" codecs="avc1.64000a"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4" lang="en">
      {audio}
      <Representation id="a" bandwidth="24000" codecs="mp4a.40.2"/>
    </AdaptationSet>
  </Period>
</MPD>"#
    )
}

/// A numbering restarted below the newest planned number (an encoder
/// restart under the same ids) cannot be told from a stale MPD: nothing more
/// is planned, and the live stall watchdog ends the session with a typed
/// timeout instead of hanging.
#[tokio::test(flavor = "multi_thread")]
async fn a_numbering_restart_ends_the_session_through_the_stall_watchdog() {
    let origin = Origin::default();
    origin.add_av();
    // #100–#102 cover 99–102 s.
    origin.set_mpd(numbered_timeline_mpd(0, 100, 99));
    let base = origin.clone().serve().await;
    let mut config = config(Some(live_clock(103)));
    config.live_start = LiveStartPolicy::PresentationDelay(Some(Duration::from_secs(10)));
    config.output.live_max_overall_stall_duration = Some(Duration::from_secs(2));
    let session = start(&format!("{base}/manifest.mpd"), config)
        .await
        .expect("session starts");
    wait_for_hit(&origin, "v/102.m4s").await;
    wait_for_hit(&origin, "a/102.m4s").await;
    // The encoder restarts: a new anchor, numbering from 1 again.
    origin.set_mpd(numbered_timeline_mpd(103, 1, 0));

    let (items, error, _, terminal) = drain(session).await;
    assert!(
        matches!(error, Some(DownloadError::Timeout { .. })),
        "{error:?}"
    );
    assert!(
        matches!(terminal, DownloadTerminal::PipelineError(_)),
        "{terminal:?}"
    );
    assert!(!media(&items).is_empty(), "{}", describe(&items));
    assert_eq!(origin.hits("v/1.m4s"), 0, "nothing below the frontier");
    assert_eq!(origin.hits("a/1.m4s"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn request_level_dash_selection_override_is_validated() {
    use mesio_engine::dash::{DashSelectionConfig, VideoSelection};

    let origin = Origin::default();
    origin.add_av();
    origin.set_mpd(static_timeline_mpd());
    let base = origin.clone().serve().await;
    let url = format!("{base}/manifest.mpd");

    let request = DownloadRequest::from_url(&url)
        .unwrap()
        .add_source(ContentSource::new(url.clone(), 0))
        .with_protocol(ProtocolSelection::Dash(DashRequestOptions {
            selection: Some(DashSelectionConfig {
                video: VideoSelection::MaxHeight(0),
                ..DashSelectionConfig::default()
            }),
        }));
    let error = downloader(config(None))
        .start_dash(request)
        .await
        .err()
        .expect("invalid selection override rejected before failover spawns");
    assert!(
        matches!(error, DownloadError::Configuration { .. }),
        "{error:?}"
    );
    assert_eq!(origin.mpd_serves(), 0);
}
