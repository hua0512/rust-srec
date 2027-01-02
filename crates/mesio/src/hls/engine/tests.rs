//! End-to-end tests against a scripted mock origin (axum) that replays
//! playlist generations and serves segment bodies with per-path fault
//! injection. Engine-level tests drive the `HlsStreamEvent` stream directly
//! (admission, dedup across refreshes, retry pacing, window slides, ENDLIST
//! drain ordering, encryption, watcher failure semantics); session-level
//! tests go through `MesioDownloader`, for HLS and for FLV.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::Response;
use bytes::Bytes;
use flv::FlvData;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::flv::FlvConfig;
use crate::hls::engine::{self, EngineHandles};
use crate::hls::{HlsConfig, HlsSourceRefresh, HlsStreamEvent, RefreshedSource, SourceRefresher};
use crate::{
    ContentSource, DownloadError, DownloadEvent, DownloadRequest, DownloadTerminal, GapSkipReason,
    HlsRequestOptions, IdentityPolicyConfig, MesioConfig, MesioDownloader, ProtocolSelection,
    ResourceId,
};

fn hls_downloader(config: HlsConfig) -> MesioDownloader {
    MesioDownloader::new(MesioConfig {
        hls: config,
        ..MesioConfig::default()
    })
}

fn flv_downloader(config: FlvConfig) -> MesioDownloader {
    MesioDownloader::new(MesioConfig {
        flv: config,
        ..MesioConfig::default()
    })
}

// --- Mock origin ---

#[derive(Default)]
struct FileEntry {
    body: Vec<u8>,
    fail_status: u16,
    fail_times: u32,
    /// `Retry-After` sent with the failures.
    retry_after: Option<&'static str>,
}

#[derive(Default)]
struct OriginState {
    playlists: Vec<String>,
    playlist_idx: usize,
    playlist_serves: u32,
    playlist_failures_remaining: u32,
    /// Status and `Retry-After` of those failures; 500 without one if unset.
    playlist_failure: Option<(u16, Option<&'static str>)>,
    /// Those failures start once this many playlists have been served.
    playlist_failures_after: u32,
    /// After this many successful playlist serves, refreshes fail with 500.
    playlist_fail_after: Option<u32>,
    /// After this many successful playlist serves, refreshes never answer.
    playlist_hang_after: Option<u32>,
    /// Set when a playlist refresh starts hanging; a held file answers only
    /// then.
    refresh_hanging: Option<(String, tokio::sync::watch::Sender<bool>)>,
    files: HashMap<String, FileEntry>,
    chunked: bool,
    hits: HashMap<String, u64>,
    /// Path -> absolute path answered with a 302 before any other routing.
    redirects: HashMap<String, String>,
    /// `name=value` that playlist responses set as a cookie; files are refused
    /// with 401 without it.
    session_cookie: Option<&'static str>,
    /// `Cookie` headers received with file requests.
    file_cookies: Vec<String>,
    /// Path the scripted playlist generations are served at; `live.m3u8` if unset.
    playlist_path: Option<String>,
}

#[derive(Clone, Default)]
struct Origin(Arc<Mutex<OriginState>>);

impl Origin {
    fn new() -> Self {
        Self::default()
    }

    fn push_playlist(&self, body: impl Into<String>) {
        self.0.lock().unwrap().playlists.push(body.into());
    }

    fn add_file(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.0.lock().unwrap().files.insert(
            path.to_string(),
            FileEntry {
                body: body.into(),
                fail_status: 0,
                fail_times: 0,
                retry_after: None,
            },
        );
    }

    fn add_file_failing(&self, path: &str, body: impl Into<Vec<u8>>, status: u16, times: u32) {
        self.0.lock().unwrap().files.insert(
            path.to_string(),
            FileEntry {
                body: body.into(),
                fail_status: status,
                fail_times: times,
                retry_after: None,
            },
        );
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

    fn redirect(&self, path: &str, location: &str) {
        self.0
            .lock()
            .unwrap()
            .redirects
            .insert(path.to_string(), location.to_string());
    }

    fn serve_playlists_at(&self, path: &str) {
        self.0.lock().unwrap().playlist_path = Some(path.to_string());
    }

    fn fail_playlist_after(&self, successful_serves: u32) {
        self.0.lock().unwrap().playlist_fail_after = Some(successful_serves);
    }

    /// After `successful_serves`, playlist refreshes never answer; `held`
    /// answers only once one of them is hanging.
    fn hang_playlist_after(&self, successful_serves: u32, held: &str) {
        let mut state = self.0.lock().unwrap();
        state.playlist_hang_after = Some(successful_serves);
        state.refresh_hanging = Some((held.to_owned(), tokio::sync::watch::channel(false).0));
    }

    fn fail_playlist_times(&self, failures: u32) {
        self.0.lock().unwrap().playlist_failures_remaining = failures;
    }

    /// After `successful_serves`, the next `failures` playlist requests
    /// answer `status` with `Retry-After: retry_after`.
    fn rate_limit_playlist(
        &self,
        successful_serves: u32,
        failures: u32,
        status: u16,
        retry_after: Option<&'static str>,
    ) {
        let mut state = self.0.lock().unwrap();
        state.playlist_failures_after = successful_serves;
        state.playlist_failures_remaining = failures;
        state.playlist_failure = Some((status, retry_after));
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

async fn handler(State(origin): State<Origin>, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().trim_start_matches('/').to_string();
    let (hang, held) = {
        let state = origin.0.lock().unwrap();
        let hang = path == state.playlist_path.as_deref().unwrap_or("live.m3u8")
            && state
                .playlist_hang_after
                .is_some_and(|after| state.playlist_serves >= after);
        let gate = state.refresh_hanging.as_ref();
        if hang && let Some((_, hanging)) = gate {
            hanging.send_replace(true);
        }
        let held = gate
            .filter(|(held, _)| *held == path)
            .map(|(_, hanging)| hanging.subscribe());
        (hang, held)
    };
    if hang {
        std::future::pending::<()>().await;
    }
    if let Some(mut hanging) = held {
        let _ = hanging.wait_for(|hanging| *hanging).await;
    }
    let mut state = origin.0.lock().unwrap();
    *state.hits.entry(path.clone()).or_default() += 1;

    let respond = |status: StatusCode, body: Vec<u8>| {
        Response::builder()
            .status(status)
            .body(Body::from(body))
            .expect("response builds")
    };
    let fail = |status: u16, retry_after: Option<&str>| {
        let mut response = Response::builder()
            .status(StatusCode::from_u16(status).unwrap_or(StatusCode::NOT_FOUND));
        if let Some(retry_after) = retry_after {
            response = response.header("retry-after", retry_after);
        }
        response.body(Body::empty()).expect("response builds")
    };

    if let Some(location) = state.redirects.get(&path) {
        return Response::builder()
            .status(StatusCode::FOUND)
            .header("location", location.as_str())
            .body(Body::empty())
            .expect("response builds");
    }

    if path == state.playlist_path.as_deref().unwrap_or("live.m3u8") {
        if state.playlist_failures_remaining > 0
            && state.playlist_serves >= state.playlist_failures_after
        {
            state.playlist_failures_remaining -= 1;
            let (status, retry_after) = state.playlist_failure.unwrap_or((500, None));
            return fail(status, retry_after);
        }
        if let Some(after) = state.playlist_fail_after
            && state.playlist_serves >= after
        {
            return respond(StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
        }
        state.playlist_serves += 1;
        let idx = state.playlist_idx;
        let body = state.playlists.get(idx).cloned().unwrap_or_default();
        if idx + 1 < state.playlists.len() {
            state.playlist_idx += 1;
        }
        let mut response = respond(StatusCode::OK, body.into_bytes());
        if let Some(cookie) = state.session_cookie {
            let cookie = format!("{cookie}; Path=/; HttpOnly")
                .parse()
                .expect("valid cookie");
            response.headers_mut().insert(header::SET_COOKIE, cookie);
        }
        return response;
    }

    if let Some(required) = state.session_cookie {
        let cookies = headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let admitted = cookies.split("; ").any(|cookie| cookie == required);
        state.file_cookies.push(cookies);
        if !admitted {
            return respond(StatusCode::UNAUTHORIZED, Vec::new());
        }
    }

    match state.files.get_mut(&path) {
        Some(entry) => {
            if entry.fail_times > 0 {
                entry.fail_times -= 1;
                return fail(entry.fail_status, entry.retry_after);
            }
            let body = entry.body.clone();
            if state.chunked {
                let chunks = body
                    .chunks(8)
                    .map(|part| Ok::<_, std::io::Error>(Bytes::copy_from_slice(part)))
                    .collect::<Vec<_>>();
                return Response::new(Body::from_stream(futures::stream::iter(chunks)));
            }
            respond(StatusCode::OK, body)
        }
        None => respond(StatusCode::NOT_FOUND, Vec::new()),
    }
}

// --- Helpers ---

/// TARGETDURATION:0 keeps the watcher's refresh cadence at the configured
/// minimum so live tests stay fast.
fn playlist(seq: u64, segments: &[&str], endlist: bool) -> String {
    let mut s = format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:{seq}\n"
    );
    for seg in segments {
        s.push_str("#EXTINF:0.5,\n");
        s.push_str(seg);
        s.push('\n');
    }
    if endlist {
        s.push_str("#EXT-X-ENDLIST\n");
    }
    s
}

fn minimal_flv_bytes() -> Vec<u8> {
    let mut bytes = vec![
        b'F', b'L', b'V', 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00,
    ];
    bytes.extend_from_slice(&[
        0x09, // video tag
        0x00, 0x00, 0x01, // data size
        0x00, 0x00, 0x00, // timestamp
        0x00, // timestamp extended
        0x00, 0x00, 0x00, // stream id
        0x17, // keyframe AVC header byte
        0x00, 0x00, 0x00, 0x0C, // previous tag size
    ]);
    bytes
}

fn av1_flv_bytes() -> Vec<u8> {
    let mut bytes = vec![
        b'F', b'L', b'V', 0x01, 0x01, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00,
    ];
    bytes.extend_from_slice(&[
        0x09, // video tag
        0x00, 0x00, 0x09, // data size
        0x00, 0x00, 0x00, // timestamp
        0x00, // timestamp extended
        0x00, 0x00, 0x00, // stream id
        0x90, // enhanced keyframe + sequence start
        b'a', b'v', b'0', b'1', // AV1 FourCC
        0x81, 0x0D, 0x0C, 0x00, // minimal av1C configuration record
        0x00, 0x00, 0x00, 0x14, // previous tag size
    ]);
    bytes
}

fn fast_config() -> HlsConfig {
    let mut config = HlsConfig::default();
    config.playlist.live_refresh_interval = Duration::from_millis(20);
    config.playlist.adaptive_refresh_enabled = false;
    config.playlist.live_max_refresh_retries = 2;
    config.playlist.live_refresh_retry_delay = Duration::from_millis(20);
    config.fetcher.segment_retry_delay_base = Duration::from_millis(10);
    config.fetcher.max_segment_retry_delay = Duration::from_millis(50);
    config.decryption.key_retry_delay_base = Duration::from_millis(10);
    config.decryption.max_key_retry_delay = Duration::from_millis(50);
    config.output.live_max_overall_stall_duration = Some(Duration::from_secs(10));
    config
}

async fn run_engine(base: &str, config: HlsConfig) -> Vec<Result<HlsStreamEvent, DownloadError>> {
    let cancel = CancellationToken::new();
    let (mut rx, handles): (_, EngineHandles) =
        engine::start_standalone(format!("{base}/live.m3u8"), config, cancel.clone())
            .await
            .expect("engine starts");

    let mut events = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let event = tokio::select! {
            event = rx.recv() => event,
            _ = tokio::time::sleep_until(deadline) => panic!(
                "timed out waiting for stream end; events so far: {events:?}"
            ),
        };
        match event {
            Some(event) => {
                let stop = matches!(event, Ok(HlsStreamEvent::StreamEnded) | Err(_));
                events.push(event);
                if stop {
                    break;
                }
            }
            None => break,
        }
    }
    cancel.cancel();
    handles.join_all().await;
    events
}

fn data_uris(events: &[Result<HlsStreamEvent, DownloadError>]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            Ok(HlsStreamEvent::Data(data)) => Some(
                data.media_segment()
                    .map(|s| s.uri.clone())
                    .unwrap_or_default(),
            ),
            _ => None,
        })
        .collect()
}

fn ends_with_stream_ended(events: &[Result<HlsStreamEvent, DownloadError>]) -> bool {
    matches!(events.last(), Some(Ok(HlsStreamEvent::StreamEnded)))
}

fn saw_endlist(events: &[Result<HlsStreamEvent, DownloadError>]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, Ok(HlsStreamEvent::EndlistEncountered)))
}

// --- Scenarios ---

/// Some CDNs hand out a session cookie with the playlist and refuse segments
/// without it, whether or not the user configured cookies of their own.
#[tokio::test(flavor = "multi_thread")]
async fn segments_carry_the_cookie_the_playlist_set() {
    for (configured, expected) in [
        (None, "session=fresh"),
        (
            Some("login=secret; session=stale"),
            "login=secret; session=fresh",
        ),
    ] {
        let origin = Origin::new();
        origin.0.lock().unwrap().session_cookie = Some("session=fresh");
        origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts"], true));
        origin.add_file("seg0.ts", b"zero".to_vec());
        origin.add_file("seg1.ts", b"one".to_vec());
        let base = origin.clone().serve().await;

        let mut config = fast_config();
        if let Some(cookies) = configured {
            config
                .base
                .headers
                .insert(header::COOKIE, cookies.parse().unwrap());
        }
        let events = run_engine(&base, config).await;

        assert_eq!(data_uris(&events).len(), 2, "events: {events:?}");
        assert_eq!(origin.0.lock().unwrap().file_cookies, [expected, expected]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn live_stream_emits_ordered_segments_and_drains_on_endlist() {
    let origin = Origin::new();
    // Overlapping windows: seg1/seg2 reappear across refreshes and must be
    // downloaded exactly once.
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts"], false));
    origin.push_playlist(playlist(1, &["seg1.ts", "seg2.ts"], false));
    origin.push_playlist(playlist(2, &["seg2.ts", "seg3.ts"], true));
    for i in 0..4 {
        origin.add_file(&format!("seg{i}.ts"), format!("payload{i}").into_bytes());
    }

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    let uris = data_uris(&events);
    let expected: Vec<String> = (0..4).map(|i| format!("{base}/seg{i}.ts")).collect();
    assert_eq!(uris, expected, "segments must emit in MSN order");
    assert!(saw_endlist(&events), "EndlistEncountered must be emitted");
    assert!(ends_with_stream_ended(&events));
    for i in 0..4 {
        assert_eq!(
            origin.hits(&format!("seg{i}.ts")),
            1,
            "seg{i} must download exactly once across refreshes"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn redirected_playlists_resolve_uris_against_the_served_location() {
    let origin = Origin::new();
    origin.redirect("live.m3u8", "/cdn/master.m3u8");
    origin.add_file(
        "cdn/master.m3u8",
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nv/index.m3u8\n",
    );
    // Every refresh of the variant is redirected again, to the edge that
    // actually hosts its segments.
    origin.redirect("cdn/v/index.m3u8", "/edge/v/index.m3u8");
    origin.serve_playlists_at("edge/v/index.m3u8");
    origin.push_playlist(playlist(0, &["seg0.ts"], false));
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts"], true));
    origin.add_file("edge/v/seg0.ts", b"zero".to_vec());
    origin.add_file("edge/v/seg1.ts", b"one".to_vec());

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    assert_eq!(
        data_uris(&events),
        vec![
            format!("{base}/edge/v/seg0.ts"),
            format!("{base}/edge/v/seg1.ts"),
        ]
    );
    assert!(ends_with_stream_ended(&events));
    assert_eq!(origin.hits("cdn/v/seg0.ts"), 0);
    assert!(
        origin.hits("cdn/v/index.m3u8") >= 2,
        "refreshes use the requested URL"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn first_redirected_twitch_variant_keeps_prefetch_segments() {
    let origin = Origin::new();
    origin.redirect("live.m3u8", "/master.m3u8");
    origin.add_file(
        "master.m3u8",
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nvariant.m3u8\n",
    );
    // Platform detection accepts the CDN marker anywhere in the URL, so a
    // local path exercises redirect-target detection without external DNS.
    origin.redirect("variant.m3u8", "/ttvnw.net/index.m3u8");
    origin.serve_playlists_at("ttvnw.net/index.m3u8");
    origin.push_playlist(
        "#EXTM3U\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:0\n\
         #EXTINF:0.1,\nseg0.ts\n#EXT-X-TWITCH-PREFETCH:seg1.ts\n",
    );
    origin.push_playlist(playlist(2, &["seg2.ts"], true));
    origin.add_file("ttvnw.net/seg0.ts", b"zero".to_vec());
    origin.add_file("ttvnw.net/seg1.ts", b"one".to_vec());
    origin.add_file("ttvnw.net/seg2.ts", b"two".to_vec());
    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    assert_eq!(
        data_uris(&events),
        [
            format!("{base}/ttvnw.net/seg0.ts"),
            format!("{base}/ttvnw.net/seg1.ts"),
            format!("{base}/ttvnw.net/seg2.ts"),
        ]
    );
    assert!(ends_with_stream_ended(&events));
}

/// Ad segments are dropped by design while the source keeps delivering, so
/// an ad break longer than the stall deadline does not end the recording.
#[tokio::test(flavor = "multi_thread")]
async fn a_twitch_ad_break_longer_than_the_stall_deadline_keeps_recording() {
    let origin = Origin::new();
    // The CDN marker in the path makes this a Twitch playlist.
    origin.redirect("live.m3u8", "/ttvnw.net/live.m3u8");
    origin.serve_playlists_at("ttvnw.net/live.m3u8");
    let rolling = |seq: u64, title: &str, uri: &str| {
        format!(
            "#EXTM3U\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:{seq}\n\
             #EXTINF:0.5,{title}\n{uri}\n"
        )
    };
    origin.push_playlist(rolling(0, "live", "seg0.ts"));
    // One new ad segment per refresh: at least 1.4 s of nothing but ads.
    let ads = 70;
    for seq in 1..=ads {
        origin.push_playlist(rolling(seq, "Amazon|ad", "ad.ts"));
    }
    origin.push_playlist(rolling(ads + 1, "live", "seg1.ts") + "#EXT-X-ENDLIST\n");
    origin.add_file("ttvnw.net/seg0.ts", b"zero".to_vec());
    origin.add_file("ttvnw.net/seg1.ts", b"one".to_vec());

    let mut config = fast_config();
    config.output.live_max_overall_stall_duration = Some(Duration::from_secs(1));

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    assert_eq!(
        data_uris(&events),
        [
            format!("{base}/ttvnw.net/seg0.ts"),
            format!("{base}/ttvnw.net/seg1.ts"),
        ],
        "{events:?}"
    );
    assert!(ends_with_stream_ended(&events));
    assert_eq!(origin.hits("ttvnw.net/ad.ts"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn rotated_auth_tokens_download_each_segment_once() {
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts?token=a", "seg1.ts?token=a"], false));
    origin.push_playlist(playlist(
        0,
        &["seg0.ts?token=b", "seg1.ts?token=b", "seg2.ts?token=b"],
        false,
    ));
    origin.push_playlist(playlist(1, &["seg1.ts?token=c", "seg2.ts?token=c"], true));
    for i in 0..3 {
        origin.add_file(&format!("seg{i}.ts"), format!("payload{i}").into_bytes());
    }

    let mut config = fast_config();
    config.engine.identity_policy = IdentityPolicyConfig::StripQueryKeys(vec!["token".to_string()]);

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    assert_eq!(data_uris(&events).len(), 3);
    assert!(ends_with_stream_ended(&events));
    for i in 0..3 {
        assert_eq!(
            origin.hits(&format!("seg{i}.ts")),
            1,
            "rotated token must not re-download seg{i}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn transient_404_is_rescheduled_until_success() {
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts"], false));
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts", "seg2.ts"], true));
    origin.add_file("seg0.ts", b"zero".to_vec());
    // CDN 404s twice for a segment that appears shortly after.
    origin.add_file_failing("seg1.ts", b"one".to_vec(), 404, 2);
    origin.add_file("seg2.ts", b"two".to_vec());

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    let uris = data_uris(&events);
    assert_eq!(
        uris,
        vec![
            format!("{base}/seg0.ts"),
            format!("{base}/seg1.ts"),
            format!("{base}/seg2.ts"),
        ],
        "late success must still emit in order"
    );
    assert_eq!(origin.hits("seg1.ts"), 3, "two 404s then one success");
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vod_segment_retried_while_many_later_ones_complete_is_still_emitted() {
    let origin = Origin::new();
    let names: Vec<String> = (0..120).map(|i| format!("seg{i}.ts")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    origin.push_playlist(playlist(0, &refs, true));
    for (i, name) in names.iter().enumerate() {
        let body = format!("payload{i}").into_bytes();
        if i == 5 {
            origin.add_file_failing(name, body, 404, 1);
        } else {
            origin.add_file(name, body);
        }
    }
    let mut config = fast_config();
    // Long enough for the later segments to be downloadable before the
    // retry, far more than the reorder buffer holds.
    config.fetcher.segment_retry_delay_base = Duration::from_millis(300);
    config.fetcher.max_segment_retry_delay = Duration::from_millis(300);

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    let expected: Vec<String> = names.iter().map(|name| format!("{base}/{name}")).collect();
    assert_eq!(data_uris(&events), expected);
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vod_segment_retried_while_later_ones_fill_the_byte_limit_is_still_emitted() {
    let origin = Origin::new();
    let names: Vec<String> = (0..60).map(|i| format!("seg{i}.ts")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    origin.push_playlist(playlist(0, &refs, true));
    for (i, name) in names.iter().enumerate() {
        let body = vec![i as u8; 1000];
        if i == 5 {
            origin.add_file_failing(name, body, 404, 1);
        } else {
            origin.add_file(name, body);
        }
    }
    let mut config = fast_config();
    config.fetcher.segment_retry_delay_base = Duration::from_millis(300);
    config.fetcher.max_segment_retry_delay = Duration::from_millis(300);
    // Eight segments fill the byte limit, long before the segment limit.
    config.output.buffer_limits.max_segments = 1000;
    config.output.buffer_limits.max_bytes = 8 * 1000;
    config.engine.initial_segment_size_estimate = 1000;

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    let expected: Vec<String> = names.iter().map(|name| format!("{base}/{name}")).collect();
    assert_eq!(data_uris(&events), expected);
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vod_playlist_repeating_a_segment_plays_it_each_time() {
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["a.ts", "b.ts", "a.ts", "c.ts", "a.ts"], true));
    for name in ["a.ts", "b.ts", "c.ts"] {
        origin.add_file(name, name.as_bytes().to_vec());
    }

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    let expected: Vec<String> = ["a", "b", "a", "c", "a"]
        .iter()
        .map(|name| format!("{base}/{name}.ts"))
        .collect();
    assert_eq!(data_uris(&events), expected);
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_failure_skips_segment_instead_of_stalling() {
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts", "seg2.ts"], true));
    origin.add_file("seg0.ts", b"zero".to_vec());
    // seg1.ts is never served: 404 until the lifecycle budget exhausts.
    origin.add_file("seg2.ts", b"two".to_vec());

    let mut config = fast_config();
    config.fetcher.max_segment_retries = 1;

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    let uris = data_uris(&events);
    assert_eq!(
        uris,
        vec![format!("{base}/seg0.ts"), format!("{base}/seg2.ts")],
        "the dead MSN must be skipped, not waited on"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            Ok(HlsStreamEvent::GapSkipped {
                reason: GapSkipReason::Upstream,
                ..
            })
        )),
        "terminal failure must surface as an upstream gap skip"
    );
    assert_eq!(
        origin.hits("seg1.ts"),
        2,
        "initial attempt + one lifecycle retry, then terminal"
    );
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_segment_is_requested_once_per_configured_retry() {
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts"], true));
    origin.add_file_failing("seg0.ts", b"zero".to_vec(), 500, u32::MAX);
    origin.add_file("seg1.ts", b"one".to_vec());

    let mut config = fast_config();
    config.fetcher.max_segment_retries = 3;

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    assert_eq!(data_uris(&events), vec![format!("{base}/seg1.ts")]);
    assert_eq!(origin.hits("seg0.ts"), 4, "one request plus three retries");
}

#[tokio::test(flavor = "multi_thread")]
async fn window_slide_surfaces_explicit_skip() {
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts"], false));
    // The window jumps from MSN 2 to MSN 5: 2..=4 were never observable.
    origin.push_playlist(playlist(5, &["seg5.ts", "seg6.ts"], true));
    for i in [0u64, 1, 5, 6] {
        origin.add_file(&format!("seg{i}.ts"), format!("payload{i}").into_bytes());
    }

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    let uris = data_uris(&events);
    assert_eq!(
        uris,
        vec![
            format!("{base}/seg0.ts"),
            format!("{base}/seg1.ts"),
            format!("{base}/seg5.ts"),
            format!("{base}/seg6.ts"),
        ]
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            Ok(HlsStreamEvent::GapSkipped {
                from_sequence: 2,
                to_sequence: 5,
                reason: GapSkipReason::Upstream,
            })
        )),
        "window slide must surface as an explicit skip, got {events:?}"
    );
    assert!(ends_with_stream_ended(&events));
}

/// An AES-128 stream of three segments whose key is served at `key.bin`
/// failing `key_failures` times with `key_status` first.
fn encrypted_origin(key_status: u16, key_failures: u32) -> Origin {
    use aes::Aes128;
    use cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
    type Aes128CbcEnc = cbc::Encryptor<Aes128>;

    let key = [0x42u8; 16];
    let iv = [0x13u8; 16];
    let encrypt = |plaintext: &[u8]| -> Vec<u8> {
        let cipher = Aes128CbcEnc::new_from_slices(&key, &iv).unwrap();
        let padded_len = ((plaintext.len() / 16) + 1) * 16;
        let mut buffer = vec![0u8; padded_len];
        buffer[..plaintext.len()].copy_from_slice(plaintext);
        cipher
            .encrypt_padded::<Pkcs7>(&mut buffer, plaintext.len())
            .unwrap()
            .to_vec()
    };

    let origin = Origin::new();
    let key_line =
        "#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x13131313131313131313131313131313\n";
    let mut body = format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:0\n{key_line}"
    );
    for i in 0..3 {
        body.push_str(&format!("#EXTINF:0.5,\nseg{i}.ts\n"));
    }
    body.push_str("#EXT-X-ENDLIST\n");
    origin.push_playlist(body);
    origin.add_file_failing("key.bin", key.to_vec(), key_status, key_failures);
    for i in 0..3 {
        origin.add_file(
            &format!("seg{i}.ts"),
            encrypt(format!("clear-payload-{i}").as_bytes()),
        );
    }
    origin
}

fn media_payloads(events: &[Result<HlsStreamEvent, DownloadError>]) -> Vec<Bytes> {
    events
        .iter()
        .filter_map(|e| match e {
            Ok(HlsStreamEvent::Data(data)) => data.data().cloned(),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn encrypted_stream_decrypts_with_single_key_fetch() {
    let origin = encrypted_origin(0, 0);

    let base = origin.clone().serve().await;
    let mut config = fast_config();
    // Two 16-byte ciphertexts can download together. Each needs exclusive
    // use of the smaller processing budget, including its AES padding.
    config.engine.max_inflight_download_bytes = 32;
    config.engine.initial_segment_size_estimate = 16;
    config.engine.max_processing_bytes = 12;
    let events = run_engine(&base, config).await;

    let payloads = media_payloads(&events);
    assert_eq!(payloads.len(), 3);
    for (i, payload) in payloads.iter().enumerate() {
        assert_eq!(
            payload.as_ref(),
            format!("clear-payload-{i}").as_bytes(),
            "segment {i} must decrypt to the original plaintext"
        );
    }
    assert_eq!(
        origin.hits("key.bin"),
        1,
        "concurrent segments must share one key fetch (single-flight + cache)"
    );
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn key_resource_events_describe_the_one_real_fetch() {
    use futures::StreamExt;

    let origin = encrypted_origin(0, 0);
    let base = origin.clone().serve().await;
    let downloader = hls_downloader(fast_config());
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()));
    let session = downloader.start_hls(request).await.expect("session starts");
    let mut items = session.items;
    let mut events = session.events;
    while let Some(item) = tokio::time::timeout(Duration::from_secs(15), items.next())
        .await
        .expect("stream item")
    {
        if item.expect("no stream error").segment_type() == hls::SegmentType::EndMarker {
            break;
        }
    }
    let mut captured = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.next()).await {
        captured.push(event);
    }

    let key_started = captured
        .iter()
        .filter(|event| {
            matches!(
                event,
                DownloadEvent::ResourceStarted {
                    resource: ResourceId::HlsKey { .. },
                    ..
                }
            )
        })
        .count();
    let key_finished = captured
        .iter()
        .filter(|event| {
            matches!(
                event,
                DownloadEvent::ResourceFinished {
                    resource: ResourceId::HlsKey { .. },
                    ..
                }
            )
        })
        .count();
    assert_eq!(origin.hits("key.bin"), 1);
    // Three segments share one fetched key: one start, one finish.
    assert_eq!(key_started, 1);
    assert_eq!(key_finished, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn transient_key_failures_are_retried_within_one_fetch() {
    let origin = encrypted_origin(503, 2);
    let mut config = fast_config();
    // No segment reschedules, so only key retries can absorb the failures.
    config.fetcher.max_segment_retries = 0;
    config.decryption.max_key_retries = 2;

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    assert_eq!(media_payloads(&events).len(), 3);
    assert_eq!(
        origin.hits("key.bin"),
        3,
        "two retries inside one shared fetch"
    );
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn key_client_errors_are_not_retried() {
    let origin = encrypted_origin(404, u32::MAX);
    let mut config = fast_config();
    config.fetcher.max_segment_retries = 0;
    config.decryption.max_key_retries = 3;

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    assert!(media_payloads(&events).is_empty());
    // Failed loads are not cached, so each of the three segments may fetch
    // once; retrying the 404 would add three more fetches per load.
    assert!(
        origin.hits("key.bin") <= 3,
        "hits: {}",
        origin.hits("key.bin")
    );
    // Nothing could be decrypted: the stream fails with the key's error.
    assert!(
        matches!(
            events.last(),
            Some(Err(DownloadError::HttpStatus { status, url, .. }))
                if status.as_u16() == 404 && url.ends_with("key.bin")
        ),
        "{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn byterange_segments_emit_requested_slices_when_origin_ignores_range() {
    let origin = Origin::new();
    let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:0.5,\n#EXT-X-BYTERANGE:4@2\nfile.ts\n#EXTINF:0.5,\n#EXT-X-BYTERANGE:3\nfile.ts\n#EXT-X-ENDLIST\n";
    origin.push_playlist(body);
    origin.add_file("file.ts", b"ABCDEFGHIJ".to_vec());

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    let payloads: Vec<Bytes> = events
        .iter()
        .filter_map(|e| match e {
            Ok(HlsStreamEvent::Data(data)) => data.data().cloned(),
            _ => None,
        })
        .collect();
    assert_eq!(
        payloads,
        vec![Bytes::from_static(b"CDEF"), Bytes::from_static(b"GHI")]
    );
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn chunked_segment_grows_exclusively_but_stops_at_the_hard_limit() {
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["first.ts", "too-big.ts", "tail.ts"], true));
    origin.add_file("first.ts", vec![1; 32]);
    origin.add_file("too-big.ts", vec![2; 33]);
    origin.add_file("tail.ts", vec![3; 16]);
    origin.0.lock().unwrap().chunked = true;
    let base = origin.clone().serve().await;
    let mut config = fast_config();
    config.engine.initial_segment_size_estimate = 4;
    config.engine.max_inflight_download_bytes = 16;
    config.engine.max_segment_size_bytes = 32;
    config.fetcher.max_segment_retries = 0;
    let events = run_engine(&base, config).await;
    assert_eq!(
        media_payloads(&events),
        [Bytes::from(vec![1; 32]), Bytes::from(vec![3; 16])]
    );
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn large_live_fragments_do_not_skip_the_earliest_contended_download() {
    let origin = Origin::new();
    let files = ["a.ts", "b.ts", "c.ts", "d.ts"];
    origin.push_playlist(playlist(0, &files, false));
    origin.push_playlist(playlist(0, &files, true));
    for (i, path) in files.iter().enumerate() {
        origin.add_file(path, vec![i as u8; 32]);
    }
    let base = origin.clone().serve().await;
    let mut config = fast_config();
    config.engine.initial_segment_size_estimate = 4;
    config.engine.max_inflight_download_bytes = 16;
    config.output.buffer_limits.max_bytes = 24;
    let events = run_engine(&base, config).await;
    assert_eq!(
        media_payloads(&events),
        (0..4).map(|i| Bytes::from(vec![i; 32])).collect::<Vec<_>>()
    );
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn ignored_range_is_budgeted_by_the_range_not_the_whole_file() {
    let origin = Origin::new();
    // A 1 MiB single-file stream whose origin ignores Range; each segment is
    // a 1000-byte range of it.
    let file: Vec<u8> = (0..1024 * 1024).map(|i| (i % 251) as u8).collect();
    let mut body = String::from(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:0\n",
    );
    for i in 0..3 {
        body.push_str(&format!(
            "#EXTINF:0.5,\n#EXT-X-BYTERANGE:1000@{}\nfile.ts\n",
            i * 1000
        ));
    }
    body.push_str("#EXT-X-ENDLIST\n");
    origin.push_playlist(body);
    origin.add_file("file.ts", file.clone());

    let mut config = fast_config();
    // A range fits the hard limit exactly but needs the whole download budget.
    config.engine.max_segment_size_bytes = 1000;
    config.engine.max_inflight_download_bytes = 512;
    config.engine.initial_segment_size_estimate = 1000;

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    let payloads: Vec<Bytes> = events
        .iter()
        .filter_map(|e| match e {
            Ok(HlsStreamEvent::Data(data)) => data.data().cloned(),
            _ => None,
        })
        .collect();
    let expected: Vec<Bytes> = (0..3)
        .map(|i| Bytes::copy_from_slice(&file[i * 1000..(i + 1) * 1000]))
        .collect();
    assert_eq!(payloads, expected);
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn rate_limiting_is_ridden_out_beyond_the_retry_budgets() {
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts"], false));
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts", "seg2.ts"], true));
    origin.add_file("seg0.ts", b"zero".to_vec());
    // More rate-limited answers than the segment retry budget (3) and the
    // playlist refresh retries (2) allow for other failures.
    origin.rate_limit_file("seg1.ts", b"one".to_vec(), 429, Some("1"), 4);
    origin.add_file("seg2.ts", b"two".to_vec());
    // The initial load succeeds; the refreshes after it are rate limited.
    origin.rate_limit_playlist(1, 3, 429, Some("1"));
    let base = origin.clone().serve().await;
    // The playlist and the segments share one origin, so its cool-downs
    // add up to about 7 s without new input.
    let mut config = fast_config();
    config.output.live_max_overall_stall_duration = Some(Duration::from_secs(30));

    let events = run_engine(&base, config).await;

    let uris = data_uris(&events);
    assert_eq!(
        uris,
        vec![
            format!("{base}/seg0.ts"),
            format!("{base}/seg1.ts"),
            format!("{base}/seg2.ts"),
        ],
        "every segment is recorded once the server stops rate limiting"
    );
    assert!(ends_with_stream_ended(&events), "{events:?}");
    assert_eq!(
        origin.hits("seg1.ts"),
        5,
        "one request per cool-down, then the success"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn watcher_failure_terminates_with_error_not_clean_end() {
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts"], false));
    origin.add_file("seg0.ts", b"zero".to_vec());
    // Initial load succeeds; every refresh after that fails until the
    // watcher exhausts its retries.
    origin.fail_playlist_after(1);

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    assert!(
        matches!(events.last(), Some(Err(_))),
        "watcher failure must surface as a terminal Err, got {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Ok(HlsStreamEvent::StreamEnded))),
        "a watcher failure must never masquerade as a clean StreamEnded"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn fmp4_init_segment_emits_before_media() {
    let origin = Origin::new();
    let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:0.5,\nseg0.m4s\n#EXTINF:0.5,\nseg1.m4s\n#EXT-X-ENDLIST\n";
    origin.push_playlist(body);
    origin.add_file("init.mp4", b"init-bytes".to_vec());
    origin.add_file("seg0.m4s", b"media0".to_vec());
    origin.add_file("seg1.m4s", b"media1".to_vec());

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    let data: Vec<bool> = events
        .iter()
        .filter_map(|e| match e {
            Ok(HlsStreamEvent::Data(d)) => Some(d.is_init_segment()),
            _ => None,
        })
        .collect();
    assert_eq!(
        data,
        vec![true, false, false],
        "init must be emitted before any fMP4 media"
    );
    assert_eq!(origin.hits("init.mp4"), 1);
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn extensionless_fmp4_uses_map_semantics_not_url_suffix() {
    let origin = Origin::new();
    let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-MAP:URI=\"init\"\n#EXTINF:0.5,\nseg0\n#EXT-X-ENDLIST\n";
    origin.push_playlist(body);
    origin.add_file("init", b"init-bytes".to_vec());
    origin.add_file("seg0", b"media0".to_vec());

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    let segment_types: Vec<hls::SegmentType> = events
        .iter()
        .filter_map(|e| match e {
            Ok(HlsStreamEvent::Data(d)) => Some(d.segment_type()),
            _ => None,
        })
        .collect();
    assert_eq!(
        segment_types,
        vec![hls::SegmentType::M4sInit, hls::SegmentType::M4sMedia],
        "EXT-X-MAP, not filename suffix, determines fMP4 payload shape"
    );
    assert!(ends_with_stream_ended(&events));
}

#[tokio::test(flavor = "multi_thread")]
async fn fmp4_init_terminal_failure_before_any_media_fails_the_stream() {
    let origin = Origin::new();
    let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:0.5,\nseg0.m4s\n#EXTINF:0.5,\nseg1.m4s\n#EXT-X-ENDLIST\n";
    origin.push_playlist(body);
    // init.mp4 is never served (persistent 404) → terminal after the budget.
    origin.add_file_failing("init.mp4", b"x".to_vec(), 404, u32::MAX);
    origin.add_file("seg0.m4s", b"media0".to_vec());
    origin.add_file("seg1.m4s", b"media1".to_vec());

    let mut config = fast_config();
    config.fetcher.max_segment_retries = 1;

    let base = origin.clone().serve().await;
    let events = run_engine(&base, config).await;

    // No media can be decoded without the init; the stream must fail with
    // the init's error rather than hang or end as if it were empty.
    assert!(data_uris(&events).is_empty(), "no media is decodable");
    assert!(
        matches!(
            events.last(),
            Some(Err(DownloadError::HttpStatus { status, .. })) if status.as_u16() == 404
        ),
        "stream must fail with the init's error: {events:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn media_sequence_reset_terminates_with_error() {
    let origin = Origin::new();
    origin.push_playlist(playlist(1000, &["s1000.ts"], false));
    // A drastic backwards jump in MEDIA-SEQUENCE: a stream restart.
    origin.push_playlist(playlist(0, &["r0.ts", "r1.ts"], false));
    origin.add_file("s1000.ts", b"a".to_vec());
    origin.add_file("r0.ts", b"b".to_vec());
    origin.add_file("r1.ts", b"c".to_vec());

    let base = origin.clone().serve().await;
    let events = run_engine(&base, fast_config()).await;

    assert!(
        matches!(events.last(), Some(Err(_))),
        "an unrecoverable MSN reset must surface as a terminal error, got {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Ok(HlsStreamEvent::StreamEnded))),
        "a reset is not a clean end"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn public_downloader_api_streams_data_and_end_marker() {
    use futures::StreamExt;

    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts", "seg1.ts"], true));
    origin.add_file("seg0.ts", b"zero".to_vec());
    origin.add_file("seg1.ts", b"one".to_vec());
    let base = origin.clone().serve().await;

    let downloader = hls_downloader(fast_config());
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()))
        .with_cancel(CancellationToken::new());
    let mut stream = downloader
        .start_hls(request)
        .await
        .expect("download starts")
        .items;

    let mut segment_types = Vec::new();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(15), stream.next())
        .await
        .expect("stream item")
    {
        let data = item.expect("no stream error");
        segment_types.push(data.segment_type());
    }
    assert_eq!(
        segment_types,
        vec![
            hls::SegmentType::Ts,
            hls::SegmentType::Ts,
            hls::SegmentType::EndMarker,
        ],
        "public API EOF marker must be emitted after all media data"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_public_downloader_stream_cancels_live_engine() {
    use futures::StreamExt;

    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts"], false));
    origin.add_file("seg0.ts", b"zero".to_vec());
    let base = origin.clone().serve().await;

    let downloader = hls_downloader(fast_config());
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()))
        .with_cancel(CancellationToken::new());
    let mut stream = downloader
        .start_hls(request)
        .await
        .expect("download starts")
        .items;

    let first = tokio::time::timeout(Duration::from_secs(15), stream.next())
        .await
        .expect("first stream item")
        .expect("stream item")
        .expect("no stream error");
    assert_eq!(first.segment_type(), hls::SegmentType::Ts);

    drop(stream);
    tokio::time::sleep(Duration::from_millis(80)).await;
    let settled_hits = origin.hits("live.m3u8");
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        origin.hits("live.m3u8"),
        settled_hits,
        "dropping the public stream must stop live playlist polling"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn session_events_observe_hls_segment_downloads() {
    use futures::StreamExt;

    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts"], true));
    origin.add_file("seg0.ts", b"segment-session-progress".to_vec());
    let base = origin.clone().serve().await;

    let downloader = hls_downloader(fast_config());
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()));
    let session = downloader.start_hls(request).await.expect("session starts");
    let mut items = session.items;
    let mut events = session.events;

    let mut seen_items = Vec::new();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(15), items.next())
        .await
        .expect("stream item")
    {
        let data = item.expect("no stream error");
        seen_items.push(data.segment_type());
        if data.segment_type() == hls::SegmentType::EndMarker {
            break;
        }
    }

    let mut captured = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.next()).await {
        captured.push(event);
    }

    assert!(
        seen_items.contains(&hls::SegmentType::Ts),
        "session should yield media item before event assertions"
    );
    assert!(
        captured.iter().any(|event| matches!(
            event,
            DownloadEvent::ResourceStarted {
                resource: ResourceId::HlsSegment { .. },
                ..
            }
        )),
        "expected segment resource-start event, got {captured:?}"
    );
    assert!(
        captured.iter().any(|event| matches!(
            event,
            DownloadEvent::Progress {
                resource: ResourceId::HlsSegment { .. },
                bytes_delta,
                ..
            } if *bytes_delta > 0
        )),
        "expected segment progress event, got {captured:?}"
    );
    assert!(
        captured.iter().any(|event| matches!(
            event,
            DownloadEvent::ResourceFinished {
                resource: ResourceId::HlsSegment { .. },
                bytes,
            } if *bytes == b"segment-session-progress".len() as u64
        )),
        "expected segment resource-finished event, got {captured:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mesio_downloader_hls_sources_fail_over_with_discontinuity() {
    use futures::StreamExt;

    let first_origin = Origin::new();
    first_origin.push_playlist(playlist(0, &["first0.ts"], false));
    first_origin.add_file("first0.ts", b"first".to_vec());
    first_origin.fail_playlist_after(1);
    let first_base = first_origin.clone().serve().await;

    let second_origin = Origin::new();
    second_origin.push_playlist(playlist(0, &["second0.ts"], true));
    second_origin.add_file("second0.ts", b"second".to_vec());
    let second_base = second_origin.clone().serve().await;

    let downloader = MesioDownloader::new(MesioConfig {
        hls: fast_config(),
        ..Default::default()
    });
    let request = DownloadRequest::from_url(&format!("{first_base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()))
        .add_source(ContentSource::new(format!("{first_base}/live.m3u8"), 0))
        .add_source(ContentSource::new(format!("{second_base}/live.m3u8"), 1));
    let session = downloader
        .start_hls(request)
        .await
        .expect("source session starts");
    let mut items = session.items;
    let mut events = session.events;

    let mut item_types = Vec::new();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(15), items.next())
        .await
        .expect("stream item")
    {
        let data = item.expect("no stream error");
        item_types.push(data.segment_type());
        if matches!(
            data,
            hls::HlsData::EndMarker(Some(hls::SplitReason::EndOfStream))
        ) {
            break;
        }
    }

    let mut selected = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.next()).await {
        if let DownloadEvent::SourceSelected { url, attempt, .. } = event {
            selected.push((url.to_string(), attempt));
        }
    }

    assert_eq!(
        item_types,
        vec![
            hls::SegmentType::Ts,
            hls::SegmentType::EndMarker,
            hls::SegmentType::Ts,
            hls::SegmentType::EndMarker,
        ],
        "HLS failover should synthesize a discontinuity before the next source"
    );
    assert_eq!(
        selected,
        vec![
            (format!("{first_base}/live.m3u8"), 1),
            (format!("{second_base}/live.m3u8"), 2),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mesio_downloader_hls_retries_sources_after_media_recovery() {
    use futures::StreamExt;

    let first_origin = Origin::new();
    first_origin.push_playlist(playlist(0, &["recovered.ts"], true));
    first_origin.add_file("recovered.ts", b"recovered".to_vec());
    first_origin.fail_playlist_times(1);
    let first_base = first_origin.clone().serve().await;

    let second_origin = Origin::new();
    second_origin.push_playlist(playlist(0, &["second0.ts"], false));
    second_origin.add_file("second0.ts", b"second".to_vec());
    second_origin.fail_playlist_after(1);
    let second_base = second_origin.clone().serve().await;

    let downloader = MesioDownloader::new(MesioConfig {
        hls: fast_config(),
        ..Default::default()
    });
    let request = DownloadRequest::from_url(&format!("{first_base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()))
        .add_source(ContentSource::new(format!("{first_base}/live.m3u8"), 0))
        .add_source(ContentSource::new(format!("{second_base}/live.m3u8"), 1));
    let session = downloader
        .start_hls(request)
        .await
        .expect("source session starts");
    let mut items = session.items;
    let mut events = session.events;

    let mut item_types = Vec::new();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(15), items.next())
        .await
        .expect("stream item")
    {
        let data = item.expect("no stream error");
        item_types.push(data.segment_type());
        if matches!(
            data,
            hls::HlsData::EndMarker(Some(hls::SplitReason::EndOfStream))
        ) {
            break;
        }
    }

    let mut selected = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.next()).await {
        if let DownloadEvent::SourceSelected { url, attempt, .. } = event {
            selected.push((url.to_string(), attempt));
        }
    }

    assert_eq!(
        item_types,
        vec![
            hls::SegmentType::Ts,
            hls::SegmentType::EndMarker,
            hls::SegmentType::Ts,
            hls::SegmentType::EndMarker,
        ]
    );
    assert_eq!(
        selected,
        vec![
            (format!("{first_base}/live.m3u8"), 1),
            (format!("{second_base}/live.m3u8"), 2),
            (format!("{first_base}/live.m3u8"), 3),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mesio_downloader_hls_source_exhaustion_does_not_emit_extra_discontinuity() {
    use futures::StreamExt;

    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts"], false));
    origin.add_file("seg0.ts", b"zero".to_vec());
    origin.fail_playlist_after(1);
    let base = origin.clone().serve().await;

    let downloader = MesioDownloader::new(MesioConfig {
        hls: fast_config(),
        ..Default::default()
    });
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()))
        .add_source(ContentSource::new(format!("{base}/live.m3u8"), 0));
    let session = downloader
        .start_hls(request)
        .await
        .expect("source session starts");
    let mut items = session.items;

    let mut item_types = Vec::new();
    while let Some(item) = tokio::time::timeout(Duration::from_secs(15), items.next())
        .await
        .expect("stream item")
    {
        match item {
            Ok(data) => item_types.push(data.segment_type()),
            Err(_) => break,
        }
    }

    assert_eq!(
        item_types,
        vec![hls::SegmentType::Ts],
        "a discontinuity marker is only valid between two source sessions"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mesio_downloader_hls_sources_report_a_drop_while_waiting_for_media() {
    use futures::StreamExt;

    // One segment, so after it the failover task waits on the engine
    // rather than on the consumer when the items are dropped.
    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts"], false));
    origin.add_file("seg0.ts", b"zero".to_vec());
    let base = origin.clone().serve().await;

    let downloader = MesioDownloader::new(MesioConfig {
        hls: fast_config(),
        ..Default::default()
    });
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()))
        .add_source(ContentSource::new(format!("{base}/live.m3u8"), 0));
    let session = downloader
        .start_hls(request)
        .await
        .expect("source session starts");
    let mut items = session.items;
    tokio::time::timeout(Duration::from_secs(15), items.next())
        .await
        .expect("first item")
        .expect("stream yields")
        .expect("no stream error");
    drop(items);

    let joined = tokio::time::timeout(Duration::from_secs(5), session.handle.join())
        .await
        .expect("failover task finishes after the consumer drops items");
    assert!(
        matches!(joined, Ok(DownloadTerminal::DownstreamClosed)),
        "{joined:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mesio_downloader_hls_sources_finish_when_consumer_drops_items() {
    use futures::StreamExt;

    // More segments than the session's item buffer, so the failover task is
    // blocked forwarding media when the consumer goes away.
    let origin = Origin::new();
    let names: Vec<String> = (0..64).map(|i| format!("seg{i}.ts")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    origin.push_playlist(playlist(0, &refs, false));
    for name in &names {
        origin.add_file(name, name.as_bytes().to_vec());
    }
    let base = origin.clone().serve().await;

    let downloader = MesioDownloader::new(MesioConfig {
        hls: fast_config(),
        ..Default::default()
    });
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()))
        .add_source(ContentSource::new(format!("{base}/live.m3u8"), 0));
    let session = downloader
        .start_hls(request)
        .await
        .expect("source session starts");
    let mut items = session.items;
    let mut events = session.events;

    tokio::time::timeout(Duration::from_secs(15), items.next())
        .await
        .expect("first item")
        .expect("stream yields")
        .expect("no stream error");
    // Wait until every segment was fetched, so more media is pending than the
    // item buffer holds and the drop lands while the task is forwarding.
    tokio::time::timeout(Duration::from_secs(10), async {
        while names.iter().map(|name| origin.hits(name)).sum::<u64>() < names.len() as u64 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("origin serves every segment");
    drop(items);

    let joined = tokio::time::timeout(Duration::from_secs(5), session.handle.join())
        .await
        .expect("failover task finishes after the consumer drops items");
    assert!(
        matches!(joined, Ok(DownloadTerminal::DownstreamClosed)),
        "{joined:?}"
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while events.next().await.is_some() {}
    })
    .await
    .expect("event stream ends after the consumer drops items");
}

#[tokio::test(flavor = "multi_thread")]
async fn mesio_downloader_flv_source_selection_emits_event() {
    use futures::StreamExt;

    let origin = Origin::new();
    origin.add_file(
        "stream.flv",
        vec![
            b'F', b'L', b'V', 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00,
        ],
    );
    let base = origin.clone().serve().await;

    let downloader = MesioDownloader::new(MesioConfig::default());
    let request = DownloadRequest::from_url(&format!("{base}/ignored.flv"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Flv)
        .add_source(ContentSource::new(format!("{base}/stream.flv"), 7));
    let session = downloader
        .start_flv(request)
        .await
        .expect("FLV session starts from selected source");
    let mut events = session.events;

    let mut selected = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.next()).await {
        if let DownloadEvent::SourceSelected {
            url,
            priority,
            attempt,
        } = event
        {
            selected = Some((url.to_string(), priority, attempt));
            break;
        }
    }

    assert_eq!(selected, Some((format!("{base}/stream.flv"), 7, 1)));

    // Startup failure on priority-0 source (403) fails over to priority-1 source.
    origin.add_file_failing("forbidden.flv", Vec::new(), 403, 5);
    let failover_request = DownloadRequest::from_url(&format!("{base}/forbidden.flv"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Flv)
        .add_source(ContentSource::new(format!("{base}/forbidden.flv"), 0))
        .add_source(ContentSource::new(format!("{base}/stream.flv"), 1));
    let session = downloader
        .start_flv(failover_request)
        .await
        .expect("FLV session fails over after 403");
    let mut events = session.events;
    let mut failover_selected = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.next()).await {
        if let DownloadEvent::SourceSelected {
            url,
            priority,
            attempt,
        } = event
        {
            failover_selected = Some((url.to_string(), priority, attempt));
            break;
        }
    }
    assert_eq!(
        failover_selected,
        Some((format!("{base}/stream.flv"), 1, 2))
    );
    assert_eq!(origin.hits("forbidden.flv"), 1);

    // Exhausting all sources surfaces the final source's error.
    let exhausted = DownloadRequest::from_url(&format!("{base}/forbidden.flv"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Flv)
        .add_source(ContentSource::new(format!("{base}/forbidden.flv"), 0))
        .add_source(ContentSource::new(format!("{base}/missing.flv"), 1));
    let err = downloader
        .start_flv(exhausted)
        .await
        .err()
        .expect("all sources should fail");
    assert!(
        matches!(
            err,
            DownloadError::HttpStatus {
                status: reqwest::StatusCode::NOT_FOUND,
                ..
            }
        ),
        "expected final source 404 error, got {err:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn flv_session_cancelled_while_its_items_are_not_read_still_finishes() {
    let origin = Origin::new();
    // More body than the reader can hand over while nothing reads the items.
    let mut body = vec![
        b'F', b'L', b'V', 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00,
    ];
    body.resize(8 * 1024 * 1024, 0);
    origin.add_file("stream.flv", body);
    let base = origin.clone().serve().await;

    let downloader = MesioDownloader::new(MesioConfig::default());
    let request = DownloadRequest::from_url(&format!("{base}/stream.flv"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Flv);
    let session = downloader
        .start_flv(request)
        .await
        .expect("FLV session starts");

    // Let the reader fill its channel and wait on the unread items.
    tokio::time::sleep(Duration::from_millis(200)).await;
    session.handle.cancel();
    let joined = tokio::time::timeout(Duration::from_secs(5), session.handle.join())
        .await
        .expect("the reader ends once cancelled");
    assert!(
        matches!(joined, Ok(DownloadTerminal::Cancelled)),
        "{joined:?}"
    );
    drop(session.items);
}

#[tokio::test(flavor = "multi_thread")]
async fn flv_downloader_streams_enhanced_av1_tags() {
    use flv::video::{VideoCodec, VideoFourCC};
    use futures::StreamExt;

    let origin = Origin::new();
    origin.add_file("stream.flv", av1_flv_bytes());
    let base = origin.clone().serve().await;

    let downloader = flv_downloader(FlvConfig::default());
    let request = DownloadRequest::from_url(&format!("{base}/stream.flv"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Flv);
    let session = downloader
        .start_flv(request)
        .await
        .expect("download starts");
    let mut items = session.items;
    let mut saw_av1 = false;

    while let Some(item) = tokio::time::timeout(Duration::from_secs(1), items.next())
        .await
        .expect("stream item")
    {
        if let FlvData::Tag(tag) = item.expect("no stream error")
            && tag.is_video_sequence_header()
        {
            assert_eq!(
                tag.get_video_codec(),
                Some(VideoCodec::Enhanced(VideoFourCC::Av01))
            );
            saw_av1 = true;
        }
    }

    assert!(saw_av1, "expected an AV1 video tag");
    let terminal = tokio::time::timeout(Duration::from_secs(5), session.handle.join())
        .await
        .expect("FLV reader settles on EOF");
    assert!(
        matches!(terminal, Ok(DownloadTerminal::EndOfInput)),
        "{terminal:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hls_progress_zero_threshold_emits_for_segment_chunk() {
    use futures::StreamExt;

    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts"], true));
    origin.add_file("seg0.ts", b"chunk-progress".to_vec());
    let base = origin.clone().serve().await;

    let mut config = fast_config();
    config.fetcher.progress_emit_min_bytes = 0;
    config.fetcher.progress_emit_min_interval = Duration::ZERO;
    let downloader = hls_downloader(config);
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()));
    let session = downloader
        .start_hls(request)
        .await
        .expect("download starts");
    let mut items = session.items;
    let mut events = session.events;

    while let Some(item) = tokio::time::timeout(Duration::from_secs(15), items.next())
        .await
        .expect("stream item")
    {
        if matches!(
            item.expect("no stream error"),
            hls::HlsData::EndMarker(Some(hls::SplitReason::EndOfStream))
        ) {
            break;
        }
    }

    let mut saw_progress = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.next()).await {
        if let DownloadEvent::Progress {
            resource: ResourceId::HlsSegment { key },
            bytes_delta,
            bytes_total,
        } = event
        {
            let key: crate::SegmentKey = key;
            let byte_range: Option<crate::ByteRangeKey> = key.byte_range;
            assert_eq!(key.kind, crate::SegmentKind::Media);
            assert!(byte_range.is_none());
            saw_progress = bytes_delta == b"chunk-progress".len() as u64
                && bytes_total == b"chunk-progress".len() as u64;
            if saw_progress {
                break;
            }
        }
    }

    assert!(saw_progress, "expected per-chunk HLS progress event");
}

#[tokio::test(flavor = "multi_thread")]
async fn flv_progress_zero_threshold_emits_for_stream_chunk() {
    use futures::StreamExt;

    let origin = Origin::new();
    let body = minimal_flv_bytes();
    let body_len = body.len() as u64;
    origin.add_file("stream.flv", body);
    let base = origin.clone().serve().await;

    let config = FlvConfig {
        progress_emit_min_bytes: 0,
        progress_emit_min_interval: Duration::ZERO,
        ..Default::default()
    };
    let downloader = flv_downloader(config);
    let request = DownloadRequest::from_url(&format!("{base}/stream.flv"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Flv);
    let session = downloader
        .start_flv(request)
        .await
        .expect("download starts");
    let mut items = session.items;
    let mut events = session.events;

    while let Some(item) = tokio::time::timeout(Duration::from_secs(15), items.next())
        .await
        .expect("stream item")
    {
        if matches!(item.expect("no stream error"), FlvData::Tag(_)) {
            break;
        }
    }

    let mut saw_progress = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.next()).await {
        if let DownloadEvent::Progress {
            resource: ResourceId::FlvStream { .. },
            bytes_delta,
            bytes_total,
        } = event
        {
            saw_progress = bytes_delta == body_len && bytes_total == body_len;
            if saw_progress {
                break;
            }
        }
    }

    assert!(saw_progress, "expected per-chunk FLV progress event");
}

#[tokio::test(flavor = "multi_thread")]
async fn hls_download_handle_join_reports_authoritative_end() {
    use futures::StreamExt;

    let origin = Origin::new();
    origin.push_playlist(playlist(0, &["seg0.ts"], true));
    origin.add_file("seg0.ts", b"zero".to_vec());
    let base = origin.clone().serve().await;

    let downloader = hls_downloader(fast_config());
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()));
    let session = downloader
        .start_hls(request)
        .await
        .expect("download starts");
    let handle = session.handle.clone();
    let mut stream = session.items;

    while let Some(item) = tokio::time::timeout(Duration::from_secs(15), stream.next())
        .await
        .expect("stream item")
    {
        if matches!(
            item.expect("no stream error"),
            hls::HlsData::EndMarker(Some(hls::SplitReason::EndOfStream))
        ) {
            break;
        }
    }

    assert_eq!(
        handle.join().await.expect("join ok"),
        DownloadTerminal::AuthoritativeEnd
    );
}

/// Reads a session's items to their end without dropping the stream, then
/// joins it: the session must settle on its own.
async fn read_then_join(base: &str) -> (Option<DownloadError>, DownloadTerminal) {
    use futures::StreamExt;

    let downloader = hls_downloader(fast_config());
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()));
    let session = downloader
        .start_hls(request)
        .await
        .expect("download starts");
    let handle = session.handle.clone();
    let mut stream = session.items;
    let mut error = None;
    while let Some(item) = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .expect("stream item")
    {
        if let Err(failure) = item {
            error = Some(failure);
        }
    }
    let terminal = tokio::time::timeout(Duration::from_secs(5), handle.join())
        .await
        .expect("the session settles")
        .expect("join ok");
    (error, terminal)
}

fn fmp4_playlist(endlist: bool) -> String {
    let mut body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:0.5,\nseg0.m4s\n#EXTINF:0.5,\nseg1.m4s\n".to_owned();
    if endlist {
        body.push_str("#EXT-X-ENDLIST\n");
    }
    body
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_session_whose_map_fails_settles_with_the_failure() {
    let origin = Origin::new();
    origin.push_playlist(fmp4_playlist(false));
    origin.add_file_failing("init.mp4", b"x".to_vec(), 404, u32::MAX);
    origin.add_file("seg0.m4s", b"media0".to_vec());
    origin.add_file("seg1.m4s", b"media1".to_vec());
    let base = origin.clone().serve().await;

    let (error, terminal) = read_then_join(&base).await;

    assert!(
        matches!(&error, Some(DownloadError::HttpStatus { url, .. }) if url.ends_with("/init.mp4")),
        "{error:?}"
    );
    assert!(
        matches!(terminal, DownloadTerminal::PipelineError(_)),
        "{terminal:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_live_session_settles_during_a_hanging_playlist_refresh() {
    let origin = Origin::new();
    origin.push_playlist(fmp4_playlist(false));
    // The init fails only once a refresh is in flight.
    origin.hang_playlist_after(1, "init.mp4");
    origin.add_file_failing("init.mp4", b"x".to_vec(), 404, u32::MAX);
    origin.add_file("seg0.m4s", b"media0".to_vec());
    origin.add_file("seg1.m4s", b"media1".to_vec());
    let base = origin.clone().serve().await;

    // The playlist request timeout is far above `read_then_join`'s bound.
    let (error, terminal) = read_then_join(&base).await;

    assert!(
        matches!(&error, Some(DownloadError::HttpStatus { url, .. }) if url.ends_with("/init.mp4")),
        "{error:?}"
    );
    assert!(
        matches!(terminal, DownloadTerminal::PipelineError(_)),
        "{terminal:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_session_that_delivered_nothing_settles_with_the_failure() {
    let origin = Origin::new();
    origin.push_playlist(fmp4_playlist(true));
    origin.add_file_failing("init.mp4", b"x".to_vec(), 404, u32::MAX);
    origin.add_file("seg0.m4s", b"media0".to_vec());
    origin.add_file("seg1.m4s", b"media1".to_vec());
    let base = origin.clone().serve().await;

    let (error, terminal) = read_then_join(&base).await;

    assert!(
        matches!(&error, Some(DownloadError::HttpStatus { url, .. }) if url.ends_with("/init.mp4")),
        "{error:?}"
    );
    assert!(
        matches!(terminal, DownloadTerminal::PipelineError(_)),
        "{terminal:?}"
    );
}

// --- FLV open and body edge cases ---

/// Serve `body` at `/stream.flv` with no Content-Type.
async fn serve_flv_body(body: impl Fn() -> Body + Clone + Send + Sync + 'static) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock origin");
    let addr = listener.local_addr().expect("local addr");
    let app = Router::new().route(
        "/stream.flv",
        axum::routing::get(move || {
            let body = body.clone();
            async move { Response::new(body()) }
        }),
    );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}/stream.flv")
}

fn flv_request(url: &str) -> DownloadRequest {
    DownloadRequest::from_url(url)
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Flv)
}

#[tokio::test(flavor = "multi_thread")]
async fn flv_cancel_is_honoured_while_waiting_for_the_first_body_bytes() {
    // Headers arrive, then the body stalls.
    let url = serve_flv_body(|| {
        Body::from_stream(futures::stream::pending::<Result<Bytes, std::io::Error>>())
    })
    .await;
    let cancel = CancellationToken::new();
    let downloader = flv_downloader(FlvConfig::default());
    let start = tokio::spawn({
        let request = flv_request(&url).with_cancel(cancel.clone());
        async move { downloader.start_flv(request).await.map(|_| ()) }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    cancel.cancel();

    // Well before the 30 s default read timeout.
    let result = tokio::time::timeout(Duration::from_secs(2), start)
        .await
        .expect("cancel ends the stalled open")
        .expect("task completes");
    assert!(
        matches!(result, Err(crate::DownloadError::Cancelled)),
        "{result:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn flv_text_error_body_without_content_type_is_rejected() {
    // 'I' carries tag type 9 in its low bits.
    let url = serve_flv_body(|| Body::from("Invalid token: signature expired")).await;
    let downloader = flv_downloader(FlvConfig::default());

    let result = downloader.start_flv(flv_request(&url)).await;

    assert!(
        matches!(result, Err(crate::DownloadError::InvalidContent { .. })),
        "{:?}",
        result.map(|_| ())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn flv_signature_split_across_tiny_first_chunks_is_accepted() {
    use futures::StreamExt;

    let url = serve_flv_body(|| {
        let bytes = minimal_flv_bytes();
        let chunks = vec![
            Bytes::copy_from_slice(&bytes[..1]),
            Bytes::copy_from_slice(&bytes[1..2]),
            Bytes::copy_from_slice(&bytes[2..]),
        ];
        Body::from_stream(futures::stream::iter(chunks).then(|chunk| async move {
            // Separate writes, so the client sees separate chunks.
            tokio::time::sleep(Duration::from_millis(30)).await;
            Ok::<_, std::io::Error>(chunk)
        }))
    })
    .await;
    let downloader = flv_downloader(FlvConfig::default());
    let mut items = downloader
        .start_flv(flv_request(&url))
        .await
        .expect("a split FLV signature is still FLV")
        .items;

    let mut saw_tag = false;
    while let Some(item) = tokio::time::timeout(Duration::from_secs(5), items.next())
        .await
        .expect("stream item")
    {
        saw_tag |= matches!(item.expect("no stream error"), FlvData::Tag(_));
    }
    assert!(saw_tag);
}

#[tokio::test(flavor = "multi_thread")]
async fn flv_body_error_is_not_reported_as_a_finished_resource() {
    use futures::StreamExt;

    let url = serve_flv_body(|| {
        // The reset comes after the headers and the first bytes were sent.
        let reset = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            Err(std::io::Error::other("connection reset"))
        };
        Body::from_stream(
            futures::stream::once(async { Ok(Bytes::from(minimal_flv_bytes())) })
                .chain(futures::stream::once(reset)),
        )
    })
    .await;
    let downloader = flv_downloader(FlvConfig::default());
    let session = downloader
        .start_flv(flv_request(&url))
        .await
        .expect("download starts");
    let mut items = session.items;
    let mut events = session.events;

    let mut saw_error = false;
    while let Some(item) = tokio::time::timeout(Duration::from_secs(5), items.next())
        .await
        .expect("stream item")
    {
        saw_error |= item.is_err();
    }
    assert!(saw_error, "the broken body surfaces as an error");

    let collected: Vec<DownloadEvent> = tokio::time::timeout(Duration::from_secs(5), async {
        let mut collected = Vec::new();
        while let Some(event) = events.next().await {
            collected.push(event);
        }
        collected
    })
    .await
    .expect("event stream ends");
    assert!(
        !collected
            .iter()
            .any(|event| matches!(event, DownloadEvent::ResourceFinished { .. })),
        "{collected:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn flv_http_errors_do_not_echo_signed_url_tokens() {
    let origin = Origin::new();
    origin.add_file_failing("stream.flv", minimal_flv_bytes(), 403, u32::MAX);
    let base = origin.clone().serve().await;
    let downloader = flv_downloader(FlvConfig::default());

    let error = downloader
        .start_flv(flv_request(&format!(
            "{base}/stream.flv?wsSecret=topsecret&wsTime=1"
        )))
        .await
        .map(|_| ())
        .expect_err("403");

    let message = error.to_string();
    assert!(!message.contains("topsecret"), "{message}");
    assert!(message.contains("wsSecret=***"), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn hls_playlist_errors_do_not_echo_signed_url_tokens() {
    // No playlist is scripted, so the playlist path 404s.
    let origin = Origin::new();
    origin.serve_playlists_at("never-served.m3u8");
    let base = origin.clone().serve().await;
    let downloader = hls_downloader(fast_config());
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8?token=topsecret"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(Default::default()));

    let error = downloader
        .start_hls(request)
        .await
        .map(|_| ())
        .expect_err("404");

    let message = error.to_string();
    assert!(!message.contains("topsecret"), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn flv_read_timeout_surfaces_as_a_stream_timeout() {
    use futures::StreamExt;

    // The header arrives, then the body stalls past the read timeout.
    let url = serve_flv_body(|| {
        Body::from_stream(
            futures::stream::once(async { Ok(Bytes::from(minimal_flv_bytes())) })
                .chain(futures::stream::pending::<Result<Bytes, std::io::Error>>()),
        )
    })
    .await;
    let mut config = FlvConfig::default();
    config.base.read_timeout = Duration::from_millis(200);
    let downloader = flv_downloader(config);
    let mut items = downloader
        .start_flv(flv_request(&url))
        .await
        .expect("download starts")
        .items;

    let error = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match items.next().await {
                Some(Err(error)) => return error,
                Some(Ok(_)) => {}
                None => panic!("stream ended without the timeout error"),
            }
        }
    })
    .await
    .expect("the read timeout fires");
    assert!(
        matches!(
            &error,
            crate::DownloadError::StreamNetwork { reason } if reason.starts_with("stream read timed out")
        ),
        "{error:?}"
    );
}

// --- Source refresh ---

/// Hands out `url`, after failing `failures` times. Each call first waits
/// until `recorded` has been requested from the source being replaced.
struct ScriptedRefresher {
    url: Url,
    recorded: Option<(Origin, &'static str)>,
    failures: AtomicU32,
    calls: AtomicU32,
}

impl ScriptedRefresher {
    fn new(base: &str) -> Self {
        Self {
            url: Url::parse(&format!("{base}/live.m3u8?sign=new")).expect("valid URL"),
            recorded: None,
            failures: AtomicU32::new(0),
            calls: AtomicU32::new(0),
        }
    }

    fn calls(&self) -> u32 {
        self.calls.load(Ordering::SeqCst)
    }
}

impl std::fmt::Debug for ScriptedRefresher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScriptedRefresher")
    }
}

impl SourceRefresher for ScriptedRefresher {
    fn refresh<'a>(
        &'a self,
        _current: &'a Url,
    ) -> futures::future::BoxFuture<'a, Result<RefreshedSource, DownloadError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some((origin, path)) = &self.recorded {
                while origin.hits(path) == 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
            let failing = self
                .failures
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok();
            if failing {
                return Err(DownloadError::Internal {
                    reason: "no fresh URL".to_owned(),
                });
            }
            Ok(RefreshedSource {
                url: self.url.clone(),
                expires_at: None,
            })
        })
    }
}

fn expiry_in(millis: i64) -> Option<jiff::Timestamp> {
    Some(jiff::Timestamp::now() + jiff::SignedDuration::from_millis(millis))
}

/// Records `{base}/live.m3u8?sign=old` with `refresher` until the session ends.
/// Returns the file names of the delivered resources in order, and the error
/// that ended the session, if any.
async fn record_refreshing(
    base: &str,
    refresher: &Arc<ScriptedRefresher>,
    expires_at: Option<jiff::Timestamp>,
) -> (Vec<String>, Option<DownloadError>) {
    let source_refresh = HlsSourceRefresh {
        refresher: Arc::clone(refresher) as Arc<dyn SourceRefresher>,
        expires_at,
    };
    record_signed(base, Some(source_refresh)).await
}

async fn record_signed(
    base: &str,
    source_refresh: Option<HlsSourceRefresh>,
) -> (Vec<String>, Option<DownloadError>) {
    use futures::StreamExt;

    let mut config = fast_config();
    config.playlist.source_refresh_retry_interval = Duration::from_millis(50);
    let request = DownloadRequest::from_url(&format!("{base}/live.m3u8?sign=old"))
        .expect("valid URL")
        .with_protocol(ProtocolSelection::Hls(HlsRequestOptions {
            source_refresh,
            ..Default::default()
        }));
    let session = match hls_downloader(config).start_hls(request).await {
        Ok(session) => session,
        Err(e) => return (Vec::new(), Some(e)),
    };
    let mut items = session.items;
    let mut names = Vec::new();
    let error = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(item) = items.next().await {
            match item {
                Ok(item) => names.extend(item.media_segment().map(|segment| {
                    let uri = segment.uri.split('?').next().unwrap_or_default();
                    uri.rsplit('/').next().unwrap_or_default().to_owned()
                })),
                Err(e) => return Some(e),
            }
        }
        None
    })
    .await
    .expect("the session ends");
    (names, error)
}

/// An fMP4 window whose URIs carry `sign`.
fn signed_window(seq: u64, segments: &[&str], sign: &str, endlist: bool) -> String {
    let mut body = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:{seq}\n#EXT-X-MAP:URI=\"init.mp4?sign={sign}\"\n"
    );
    for segment in segments {
        body.push_str(&format!("#EXTINF:0.5,\n{segment}?sign={sign}\n"));
    }
    if endlist {
        body.push_str("#EXT-X-ENDLIST\n");
    }
    body
}

fn serving(playlist: String, files: &[&str]) -> Origin {
    let origin = Origin::new();
    origin.push_playlist(playlist);
    for file in files {
        origin.add_file(file, file.as_bytes().to_vec());
    }
    origin
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_replaced_before_its_expiry_continues_without_repeating_media() {
    let old = serving(
        signed_window(0, &["seg0.m4s", "seg1.m4s"], "old", false),
        &["init.mp4", "seg0.m4s", "seg1.m4s"],
    );
    let new = serving(
        signed_window(1, &["seg1.m4s", "seg2.m4s"], "new", true),
        &["init.mp4", "seg1.m4s", "seg2.m4s"],
    );
    let old_base = old.clone().serve().await;
    let mut refresher = ScriptedRefresher::new(&new.clone().serve().await);
    refresher.recorded = Some((old.clone(), "seg1.m4s"));
    // The first attempt fails; the retry still lands before the expiry.
    refresher.failures = AtomicU32::new(1);
    let refresher = Arc::new(refresher);

    let (names, error) = record_refreshing(&old_base, &refresher, expiry_in(1_000)).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(names, ["init.mp4", "seg0.m4s", "seg1.m4s", "seg2.m4s"]);
    assert_eq!(new.hits("init.mp4") + new.hits("seg1.m4s"), 0);
    assert_eq!(refresher.calls(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_source_is_replaced_without_waiting_for_its_expiry() {
    let old = serving(
        signed_window(0, &["seg0.m4s", "seg1.m4s"], "old", false),
        &["init.mp4", "seg0.m4s", "seg1.m4s"],
    );
    old.rate_limit_playlist(1, u32::MAX, 403, None);
    let new = serving(
        signed_window(0, &["seg0.m4s", "seg1.m4s", "seg2.m4s"], "new", true),
        &["init.mp4", "seg0.m4s", "seg1.m4s", "seg2.m4s"],
    );
    let old_base = old.serve().await;
    let refresher = Arc::new(ScriptedRefresher::new(&new.serve().await));

    let (names, error) = record_refreshing(&old_base, &refresher, None).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(names, ["init.mp4", "seg0.m4s", "seg1.m4s", "seg2.m4s"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refreshed_source_with_other_numbering_is_not_recorded() {
    let old = serving(
        signed_window(0, &["seg0.m4s", "seg1.m4s"], "old", false),
        &["init.mp4", "seg0.m4s", "seg1.m4s"],
    );
    old.rate_limit_playlist(1, u32::MAX, 403, None);
    let new = serving(
        signed_window(1, &["seg0.m4s", "seg1.m4s", "seg2.m4s"], "new", true),
        &["init.mp4", "seg0.m4s", "seg1.m4s", "seg2.m4s"],
    );
    let old_base = old.serve().await;
    let refresher = Arc::new(ScriptedRefresher::new(&new.clone().serve().await));

    let (_, error) = record_refreshing(&old_base, &refresher, None).await;

    assert!(
        matches!(&error, Some(DownloadError::HttpStatus { status, .. }) if *status == StatusCode::FORBIDDEN),
        "{error:?}"
    );
    assert_eq!(new.hits("seg2.m4s"), 0);
    assert_eq!(refresher.calls(), 2, "refusals trigger a bounded number");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_source_is_replaced_at_startup() {
    let old = Origin::new();
    old.rate_limit_playlist(0, u32::MAX, 403, None);
    let new = serving(
        signed_window(0, &["seg0.m4s"], "new", true),
        &["init.mp4", "seg0.m4s"],
    );
    let old_base = old.serve().await;
    let new_base = new.serve().await;

    let refresher = Arc::new(ScriptedRefresher::new(&new_base));
    let (names, error) = record_refreshing(&old_base, &refresher, expiry_in(-1)).await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(names, ["init.mp4", "seg0.m4s"]);

    // A fresh URL that is refused has another cause, which the caller handles.
    let refresher = Arc::new(ScriptedRefresher::new(&new_base));
    let (_, error) = record_refreshing(&old_base, &refresher, expiry_in(60_000)).await;
    assert!(
        matches!(error, Some(DownloadError::HttpStatus { .. })),
        "{error:?}"
    );
    assert_eq!(refresher.calls(), 0);
}

// --- Media playlists that move ---

/// An fMP4 window whose segments inherit the query of the playlist URL.
fn unsigned_window(seq: u64, segments: &[&str], endlist: bool) -> String {
    playlist(seq, segments, endlist).replacen("#EXTINF", "#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF", 1)
}

/// A master playlist whose only variant is `{base}/live.m3u8`.
fn moved_to(base: &str) -> String {
    format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\n{base}/live.m3u8?sign=new\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_media_playlist_is_followed_without_repeating_media() {
    let files = ["init.mp4", "seg0.m4s", "seg1.m4s", "seg2.m4s", "seg3.m4s"];
    let new = serving(
        unsigned_window(0, &["seg0.m4s", "seg1.m4s", "seg2.m4s"], false),
        &files,
    );
    new.push_playlist(unsigned_window(2, &["seg2.m4s", "seg3.m4s"], true));
    let old = serving(unsigned_window(0, &["seg0.m4s", "seg1.m4s"], false), &files);
    old.push_playlist(moved_to(&new.clone().serve().await));
    let old_base = old.clone().serve().await;

    let (names, error) = record_signed(&old_base, None).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(names, files);
    for file in files {
        assert_eq!(old.hits(file) + new.hits(file), 1, "{file}");
    }
    assert_eq!(old.hits("live.m3u8"), 2, "later refreshes use the new URL");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_media_playlist_that_fails_is_looked_up_again() {
    let files = ["init.mp4", "seg0.m4s", "seg1.m4s", "seg2.m4s"];
    let new = serving(unsigned_window(0, &["seg0.m4s", "seg1.m4s"], false), &files);
    new.fail_playlist_after(1);
    let old = serving(unsigned_window(0, &["seg0.m4s"], false), &files);
    old.push_playlist(moved_to(&new.clone().serve().await));
    old.push_playlist(unsigned_window(1, &["seg1.m4s", "seg2.m4s"], true));
    let old_base = old.serve().await;

    let (names, error) = record_signed(&old_base, None).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(names, files);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_master_playlist_that_may_lead_elsewhere_is_not_recorded() {
    let other_numbering = unsigned_window(1, &["seg0.m4s", "seg1.m4s", "seg2.m4s"], true);
    let same_numbering = unsigned_window(0, &["seg0.m4s", "seg1.m4s", "seg2.m4s"], true);
    let second_variant = "#EXT-X-STREAM-INF:BANDWIDTH=500\nlow.m3u8\n";
    for (window, more_variants) in [(other_numbering, ""), (same_numbering, second_variant)] {
        let files = ["init.mp4", "seg0.m4s", "seg1.m4s", "seg2.m4s"];
        let new = serving(window, &files);
        let old = serving(unsigned_window(0, &["seg0.m4s", "seg1.m4s"], false), &files);
        old.push_playlist(moved_to(&new.clone().serve().await) + more_variants);
        let old_base = old.serve().await;

        let (_, error) = record_signed(&old_base, None).await;

        assert!(
            matches!(error, Some(DownloadError::Playlist { .. })),
            "{error:?}"
        );
        assert_eq!(new.hits("seg2.m4s"), 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_variant_that_has_moved_is_followed_at_startup() {
    let files = ["init.mp4", "seg0.m4s"];
    let new = serving(unsigned_window(0, &["seg0.m4s"], true), &files);
    let old = serving(moved_to(&new.serve().await), &[]);
    let master = serving(moved_to(&old.serve().await), &[]);

    let (names, error) = record_signed(&master.serve().await, None).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(names, files);
}

/// Records from `old` until its playlist has been served, then from `new`, to
/// which `old` redirects.
async fn record_redirected(old: &Origin, new: &Origin) -> (Vec<String>, Option<DownloadError>) {
    let new_url = format!("{}/live.m3u8", new.clone().serve().await);
    let old_base = old.clone().serve().await;
    let redirect = async {
        while old.hits("live.m3u8") == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        old.redirect("live.m3u8", &new_url);
    };
    tokio::join!(record_signed(&old_base, None), redirect).0
}

#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_to_another_server_does_not_repeat_media() {
    let files = ["init.mp4", "seg0.m4s", "seg1.m4s", "seg2.m4s"];
    let old = serving(unsigned_window(0, &["seg0.m4s", "seg1.m4s"], false), &files);
    let new = serving(
        unsigned_window(0, &["seg0.m4s", "seg1.m4s", "seg2.m4s"], true),
        &files,
    );

    let (names, error) = record_redirected(&old, &new).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(names, files);
    for file in files {
        assert_eq!(old.hits(file) + new.hits(file), 1, "{file}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_to_other_media_with_the_same_names_records_it() {
    let files = ["init.mp4", "seg0.m4s", "seg1.m4s"];
    let old = serving(unsigned_window(0, &["seg0.m4s", "seg1.m4s"], false), &files);
    // The server names its segments from zero again: its `seg1` is new media.
    let new = serving(unsigned_window(1, &["seg0.m4s", "seg1.m4s"], true), &files);

    let (names, error) = record_redirected(&old, &new).await;

    assert!(error.is_none(), "{error:?}");
    assert_eq!(new.hits("seg1.m4s"), 1);
    assert_eq!(names.last().map(String::as_str), Some("seg1.m4s"));
}
