//! An offline streaming platform: a control server on 127.0.0.1 that tests
//! script, and an extractor registered with the platform factory that reads
//! it.
//!
//! A room's page URL is `http://127.0.0.1:<port>/__srec_fake__/<room>`. The
//! extractor fetches `<page>/status` with the client the backend hands it, so
//! the request carries the platform's headers and cookies and follows the
//! platform's route; [`FakePlatform::requests`] shows what arrived. The status
//! answer becomes the `MediaInfo`, and an error answer becomes the
//! `ExtractorError` its `kind` names (the variant's
//! [`ExtractorError::category`]).
//!
//! Media is served at `<page>/live.flv` as a chunked body the test feeds with
//! [`FakeRoom::push`] and closes with [`FakeRoom::end`] or [`FakeRoom::reset`].
//!
//! The platform also has a batch status probe. Its key for a room is
//! `127.0.0.1:<port>/<room>`, so the static registration reaches whichever
//! server a test started, and it asks `/__srec_batch__?rooms=<a>,<b>` for every
//! room at once. A room answering an error is left out of the batch answer;
//! [`FakePlatform::fail_batch_calls`] makes the endpoint fail.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};

use axum::body::Body;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures::channel::mpsc;
use platforms_parser::extractor::batch_status::{BatchPresence, BatchStatusProbe};
use platforms_parser::extractor::error::ExtractorError;
use platforms_parser::extractor::factory::register_platform;
use platforms_parser::extractor::platform_extractor::{Extractor, PlatformExtractor};
use platforms_parser::media::{MediaFormat, MediaInfo, StreamFormat, StreamInfo};
use serde_json::{Map, Value, json};

use super::http::ReceivedRequest;
use super::media::FlvLoop;
use super::{WAIT, eventually};

/// The name the platform registers under; `platform_config.platform_name`
/// matches it ignoring case.
pub const FAKE_PLATFORM_NAME: &str = "Fake";
/// The `platform_config` row [`super::Seed`] adds for the fake platform.
pub const FAKE_PLATFORM_ID: &str = "platform-fake";
/// The extra of a stream without a URL that says what it resolves to: a `url`,
/// and the `cdn` that serves it when that is not the one the stream names; or
/// an `error` like that of a status answer. Without it, the room's `resolve`
/// endpoint answers.
const RESOLVES_TO: &str = "resolves_to";
const PATH_PREFIX: &str = "/__srec_fake__/";
const BATCH_PATH: &str = "/__srec_batch__";
const URL_PATTERN: &str = r"^http://127\.0\.0\.1:\d{1,5}/__srec_fake__/[A-Za-z0-9_-]+$";

/// Every `kind` [`FakeRoom::set_error`] accepts: the categories of the
/// extractor errors, one per variant.
const ERROR_KINDS: [&str; 17] = [
    "authentication",
    "rate_limited",
    "invalid_url",
    "http",
    "unsupported_extractor",
    "json",
    "live_stream_not_supported",
    "age_restricted",
    "private",
    "region_locked",
    "not_found",
    "banned",
    "no_streams",
    "validation",
    "javascript",
    "hls_playlist",
    "other",
];

/// Register the platform in this process. Its rooms may be served by another.
pub(super) fn register() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        let regex = regex::Regex::new(URL_PATTERN).expect("valid fake platform URL pattern");
        register_platform(
            FAKE_PLATFORM_NAME,
            regex,
            |url, client, cookies, _extras| {
                let mut extractor = Extractor::new(FAKE_PLATFORM_NAME, url, client);
                if let Some(cookies) = cookies {
                    extractor.set_cookies_from_string(&cookies);
                }
                Box::new(FakeExtractor { extractor })
            },
            Some(&FakeBatchProbe),
        )
        .expect("register the fake platform");
    });
}

struct FakeBatchProbe;

#[async_trait::async_trait]
impl BatchStatusProbe for FakeBatchProbe {
    fn max_keys(&self) -> usize {
        100
    }

    fn key_for_url(
        &self,
        url: &str,
        metadata: Option<&platforms_parser::media::PlatformMetadata>,
    ) -> Option<String> {
        let (origin, room) = url.strip_prefix("http://")?.split_once(PATH_PREFIX)?;
        if room.starts_with("identity-") {
            let metadata = metadata?;
            if metadata.platform != "fake"
                || metadata.schema_version != 1
                || metadata.data.get("url").and_then(Value::as_str) != Some(url)
            {
                return None;
            }
        }
        Some(format!("{origin}/{room}"))
    }

    async fn probe(
        &self,
        client: &reqwest::Client,
        keys: &[String],
    ) -> Result<HashMap<String, BatchPresence>, ExtractorError> {
        let mut rooms_by_origin = BTreeMap::<&str, Vec<&str>>::new();
        for key in keys {
            let (origin, room) = key
                .split_once('/')
                .ok_or_else(|| ExtractorError::ValidationError(format!("bad key {key:?}")))?;
            rooms_by_origin.entry(origin).or_default().push(room);
        }
        let mut presence = HashMap::new();
        for (origin, rooms) in rooms_by_origin {
            let url = format!("http://{origin}{BATCH_PATH}?rooms={}", rooms.join(","));
            let response = client.get(url).send().await?;
            let text = ExtractorError::check_response(response)?.text().await?;
            let answers: HashMap<String, bool> = serde_json::from_str(&text)?;
            presence.extend(answers.into_iter().map(|(room, live)| {
                let state = if live {
                    BatchPresence::Live
                } else {
                    BatchPresence::Offline
                };
                (format!("{origin}/{room}"), state)
            }));
        }
        Ok(presence)
    }
}

struct FakeExtractor {
    extractor: Extractor,
}

#[async_trait::async_trait]
impl PlatformExtractor for FakeExtractor {
    fn get_extractor(&self) -> &Extractor {
        &self.extractor
    }

    async fn extract(&self) -> Result<MediaInfo, ExtractorError> {
        let response = self
            .extractor
            .get(&format!("{}/status", self.extractor.url))
            .send()
            .await?;
        let text = ExtractorError::check_response(response)?.text().await?;
        let status: Value = serde_json::from_str(&text)?;
        if let Some(error) = status.get("error") {
            return Err(extractor_error(error));
        }
        let mut info = media_info(&self.extractor.url, &status);
        if self
            .extractor
            .url
            .rsplit('/')
            .next()
            .is_some_and(|room| room.starts_with("identity-"))
        {
            info.platform_metadata = Some(platforms_parser::media::PlatformMetadata {
                platform: "fake".into(),
                schema_version: 1,
                data: json!({"url": self.extractor.url}),
            });
        }
        Ok(info)
    }

    async fn get_url(&self, stream_info: &mut StreamInfo) -> Result<(), ExtractorError> {
        if !stream_info.url.is_empty() {
            return Ok(());
        }
        if let Some(extras) = &mut stream_info.extras
            && let Some(answer) = extras.get(RESOLVES_TO).cloned()
        {
            if let Some(error) = answer.get("error") {
                return Err(extractor_error(error));
            }
            stream_info.url = text(&answer, "url").unwrap_or_default();
            if let Some(served) = text(&answer, "cdn") {
                extras["cdn"] = json!(served);
            }
            return Ok(());
        }
        let response = self
            .extractor
            .get(&format!("{}/resolve", self.extractor.url))
            .send()
            .await?;
        let fresh_url = ExtractorError::check_response(response)?.text().await?;
        stream_info.url = if fresh_url.is_empty() {
            format!("{}/live.flv", self.extractor.url)
        } else {
            fresh_url
        };
        Ok(())
    }

    fn set_platform_metadata(
        &mut self,
        metadata: Option<platforms_parser::media::PlatformMetadata>,
    ) {
        if let Some(metadata) = metadata
            && let Ok(encoded) = serde_json::to_string(&metadata)
        {
            self.extractor
                .add_header_str("x-platform-metadata", encoded);
        }
    }
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// A JSON object's string values, as the map type the caller needs.
fn string_map<M: FromIterator<(String, String)>>(value: Option<&Value>) -> Option<M> {
    let object = value?.as_object()?;
    Some(
        object
            .iter()
            .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
            .collect(),
    )
}

fn media_info(page_url: &str, status: &Value) -> MediaInfo {
    let live = status.get("live").and_then(Value::as_bool).unwrap_or(false);
    let streams = status
        .get("streams")
        .and_then(Value::as_array)
        .map(|streams| streams.iter().map(stream_info).collect())
        .unwrap_or_default();
    let started_at = text(status, "started_at").and_then(|at| at.parse().ok());
    let unrecordable = status.get("unrecordable").cloned().and_then(|value| {
        serde_json::from_value::<platforms_parser::media::UnrecordableInfo>(value).ok()
    });
    MediaInfo::builder(
        page_url,
        text(status, "title").unwrap_or_default(),
        text(status, "artist")
            .unwrap_or_else(|| page_url.rsplit('/').next().unwrap_or_default().to_owned()),
    )
    .category_one_opt(text(status, "category"))
    .artist_url_opt(text(status, "avatar"))
    .cover_url_opt(text(status, "cover"))
    .live_start_time_opt(started_at)
    .viewer_count_opt(status.get("viewers").and_then(Value::as_u64))
    .is_live(live)
    .streams(streams)
    .headers_opt(string_map(status.get("headers")))
    .extras_opt(string_map(status.get("extras")))
    .unrecordable_opt(unrecordable)
    .build()
}

fn stream_info(stream: &Value) -> StreamInfo {
    let format = text(stream, "format")
        .and_then(|format| format.parse().ok())
        .unwrap_or(StreamFormat::Flv);
    let media = text(stream, "media")
        .and_then(|media| media.parse().ok())
        .unwrap_or(MediaFormat::Flv);
    let mut builder = StreamInfo::builder(text(stream, "url").unwrap_or_default(), format, media)
        .quality(text(stream, "quality").unwrap_or_else(|| "origin".to_owned()))
        .bitrate(stream.get("bitrate").and_then(Value::as_u64).unwrap_or(0))
        .priority(
            stream
                .get("priority")
                .and_then(Value::as_u64)
                .and_then(|priority| u32::try_from(priority).ok())
                .unwrap_or(0),
        );
    if let Some(extras) = stream.get("extras") {
        builder = builder.extras(extras.clone());
    }
    if let Some(expires_at) = text(stream, "expires_at") {
        builder = builder.expires_at(expires_at.parse().ok());
    }
    builder.build()
}

fn extractor_error(error: &Value) -> ExtractorError {
    let message = text(error, "message").unwrap_or_default();
    match error
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "authentication" => ExtractorError::Authentication { code: message },
        "rate_limited" => ExtractorError::RateLimited {
            code: None,
            retry_after: None,
        },
        "invalid_url" => ExtractorError::InvalidUrl(message),
        "unsupported_extractor" => ExtractorError::UnsupportedExtractor,
        "live_stream_not_supported" => ExtractorError::LiveStreamNotSupported,
        "age_restricted" => ExtractorError::AgeRestrictedContent,
        "private" => ExtractorError::PrivateContent,
        "region_locked" => ExtractorError::RegionLockedContent,
        "not_found" => ExtractorError::StreamerNotFound,
        "banned" => ExtractorError::StreamerBanned,
        "no_streams" => ExtractorError::NoStreamsFound,
        "validation" => ExtractorError::ValidationError(message),
        "javascript" => ExtractorError::JsError(message),
        "hls_playlist" => ExtractorError::HlsPlaylistError(message),
        "other" => ExtractorError::Other(message),
        // `http` and `json` are served as a failing response instead, since
        // their variants wrap a client or parser error.
        kind => ExtractorError::Other(format!("the fake platform has no error kind {kind:?}")),
    }
}

/// The fake platform's control server.
pub struct FakePlatform {
    origin: String,
    shared: Arc<Shared>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
struct Shared {
    rooms: Mutex<HashMap<String, Arc<Room>>>,
    requests: Mutex<Vec<ReceivedRequest>>,
    batch_failing: AtomicBool,
}

impl Shared {
    fn room(&self, name: &str) -> Arc<Room> {
        self.rooms
            .lock()
            .expect("room table lock")
            .entry(name.to_owned())
            .or_default()
            .clone()
    }
}

#[derive(Default)]
struct Room {
    status: Mutex<Status>,
    /// What [`FakeRoom::set_fresh_url`] set, or empty.
    fresh_url: Mutex<String>,
    media: Mutex<Media>,
}

#[derive(Default)]
enum Status {
    #[default]
    Offline,
    Live(Value),
    Error {
        kind: String,
        message: String,
    },
}

type MediaSender = mpsc::UnboundedSender<Result<Bytes, std::io::Error>>;

#[derive(Default)]
struct Media {
    /// The body of the newest media request, while it is open.
    body: Option<MediaSender>,
    connections: usize,
}

impl FakePlatform {
    /// Bind the control server on an ephemeral loopback port and make sure the
    /// platform is registered in this process.
    pub async fn start() -> Self {
        register();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind the fake platform");
        let address = listener.local_addr().expect("fake platform address");
        let shared = Arc::new(Shared::default());
        let state = shared.clone();
        let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
            let shared = state.clone();
            async move { serve(&shared, request).await }
        });
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .expect("serve the fake platform");
        });
        Self {
            origin: format!("http://{address}"),
            shared,
            task,
        }
    }

    /// A room, created offline on first use.
    pub fn room(&self, name: &str) -> FakeRoom {
        let path = format!("{PATH_PREFIX}{name}");
        FakeRoom {
            page_url: format!("{}{path}", self.origin),
            path,
            room: self.shared.room(name),
        }
    }

    /// Every request received so far, in arrival order.
    pub fn requests(&self) -> Vec<ReceivedRequest> {
        self.shared
            .requests
            .lock()
            .expect("request log lock")
            .clone()
    }

    /// How many batch status requests have arrived.
    pub fn batch_calls(&self) -> usize {
        self.requests()
            .iter()
            .filter(|request| request.path.split('?').next() == Some(BATCH_PATH))
            .count()
    }

    /// Answer batch status requests with 503 from now on.
    pub fn fail_batch_calls(&self) {
        self.shared.batch_failing.store(true, Ordering::SeqCst);
    }

    /// The requests for `room`'s `resource` (`status`, `resolve`, or `live.flv`).
    pub fn requests_to(&self, room: &FakeRoom, resource: &str) -> Vec<ReceivedRequest> {
        let path = format!("{}/{resource}", room.path);
        self.requests()
            .into_iter()
            .filter(|request| request.path.split('?').next() == Some(path.as_str()))
            .collect()
    }
}

impl Drop for FakePlatform {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(shared: &Shared, request: axum::extract::Request) -> Response {
    let request = ReceivedRequest::from_axum(request).await;
    if let Some(query) = request.path.strip_prefix(BATCH_PATH) {
        let response = batch_response(shared, query);
        shared
            .requests
            .lock()
            .expect("request log lock")
            .push(request);
        return response;
    }
    let resource = request
        .path
        .split('?')
        .next()
        .and_then(|path| path.strip_prefix(PATH_PREFIX))
        .and_then(|rest| rest.split_once('/'))
        .map(|(room, resource)| (shared.room(room), resource.to_owned()));
    shared
        .requests
        .lock()
        .expect("request log lock")
        .push(request);
    match resource {
        Some((room, resource)) if resource == "status" => room.status_response(),
        Some((room, resource)) if resource == "resolve" => room
            .fresh_url
            .lock()
            .expect("room URL lock")
            .clone()
            .into_response(),
        Some((room, resource)) if resource == "live.flv" => room.open_media(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Live (`true`) or offline (`false`) for each room `?rooms=a,b` names that
/// is not answering an error.
fn batch_response(shared: &Shared, query: &str) -> Response {
    if shared.batch_failing.load(Ordering::SeqCst) {
        return (StatusCode::SERVICE_UNAVAILABLE, "batch unavailable").into_response();
    }
    let rooms = query
        .strip_prefix("?rooms=")
        .map(|rooms| rooms.split(',').filter(|room| !room.is_empty()))
        .into_iter()
        .flatten();
    let answers: Map<String, Value> = rooms
        .filter_map(|name| {
            let room = shared.room(name);
            let live = match &*room.status.lock().expect("room status lock") {
                Status::Offline => false,
                Status::Live(live) => live.get("live").and_then(Value::as_bool).unwrap_or(false),
                Status::Error { .. } => return None,
            };
            Some((name.to_owned(), json!(live)))
        })
        .collect();
    axum::Json(Value::Object(answers)).into_response()
}

impl Room {
    fn status_response(&self) -> Response {
        let status = self.status.lock().expect("room status lock");
        let body = match &*status {
            Status::Offline => json!({ "live": false }),
            Status::Live(live) => live.clone(),
            // These two variants wrap a client or parser error, so the
            // extractor has to meet a failing response to produce them.
            Status::Error { kind, message } if kind == "http" => {
                return (StatusCode::SERVICE_UNAVAILABLE, message.clone()).into_response();
            }
            Status::Error { kind, .. } if kind == "json" => {
                return ([(header::CONTENT_TYPE, "application/json")], "{not json").into_response();
            }
            Status::Error { kind, message } => {
                json!({ "error": { "kind": kind, "message": message } })
            }
        };
        axum::Json(body).into_response()
    }

    fn open_media(&self) -> Response {
        let (sender, receiver) = mpsc::unbounded();
        {
            let mut media = self.media.lock().expect("room media lock");
            media.body = Some(sender);
            media.connections += 1;
        }
        (
            [(header::CONTENT_TYPE, "video/x-flv")],
            Body::from_stream(receiver),
        )
            .into_response()
    }
}

/// One room on the [`FakePlatform`]. Clones share the room.
#[derive(Clone)]
pub struct FakeRoom {
    page_url: String,
    /// `page_url` without the origin, as requests for the room arrive.
    path: String,
    room: Arc<Room>,
}

impl FakeRoom {
    /// The room page, the URL a streamer is created with.
    pub fn url(&self) -> &str {
        &self.page_url
    }

    /// The room's FLV endpoint.
    pub fn flv_url(&self) -> String {
        format!("{}/live.flv", self.page_url)
    }

    /// A live answer titled `title` offering the room's FLV endpoint.
    pub fn live(&self, title: &str) -> Live {
        Live::new(title).stream(json!({
            "url": self.flv_url(),
            "format": "flv",
            "media": "flv",
            "quality": "origin",
            "bitrate": 16_000,
        }))
    }

    pub fn set_live(&self, live: Live) {
        *self.room.status.lock().expect("room status lock") = Status::Live(Value::Object(live.0));
    }

    /// Resolve a stream without a URL to `url` instead of the room's FLV
    /// endpoint.
    pub fn set_fresh_url(&self, url: &str) {
        *self.room.fresh_url.lock().expect("room URL lock") = url.to_owned();
    }

    pub fn set_offline(&self) {
        *self.room.status.lock().expect("room status lock") = Status::Offline;
    }

    /// Answer status requests with a non-fatal unrecordable room diagnostic.
    pub fn set_unrecordable(&self, live: bool, reason: &str, until_ms: Option<i64>) {
        let mut unrecordable = json!({ "reason": reason });
        if let Some(ms) = until_ms {
            let until = jiff::Timestamp::from_millisecond(ms)
                .expect("valid unrecordable timestamp")
                .to_string();
            unrecordable["until"] = json!(until);
        }
        *self.room.status.lock().expect("room status lock") = Status::Live(json!({
            "live": live,
            "streams": [],
            "unrecordable": unrecordable,
        }));
    }

    /// Answer status requests with the extractor error whose category is
    /// `kind` (one of [`ERROR_KINDS`]).
    pub fn set_error(&self, kind: &str, message: &str) {
        assert!(ERROR_KINDS.contains(&kind), "unknown error kind {kind:?}");
        *self.room.status.lock().expect("room status lock") = Status::Error {
            kind: kind.to_owned(),
            message: message.to_owned(),
        };
    }

    fn media_connections(&self) -> usize {
        self.room.media.lock().expect("room media lock").connections
    }

    /// Wait until the room has received `count` media requests.
    pub async fn wait_for_media_connection(&self, count: usize) {
        eventually(
            WAIT,
            &format!("media request {count} to {}", self.page_url),
            || async { (self.media_connections() >= count).then_some(()) },
        )
        .await;
    }

    /// Whether the backend has hung up the newest media request.
    pub fn media_closed(&self) -> bool {
        self.room
            .media
            .lock()
            .expect("room media lock")
            .body
            .as_ref()
            .is_none_or(MediaSender::is_closed)
    }

    /// Send `bytes` on the open media body.
    #[track_caller]
    pub fn push(&self, bytes: Bytes) {
        let media = self.room.media.lock().expect("room media lock");
        let body = media.body.as_ref().expect("no media request is open");
        body.unbounded_send(Ok(bytes))
            .expect("the backend closed the media request");
    }

    /// End the open media body cleanly.
    #[track_caller]
    pub fn end(&self) {
        let body = self.room.media.lock().expect("room media lock").body.take();
        assert!(body.is_some(), "no media request is open");
    }

    /// Send `loops` repetitions of [`FlvLoop::tiny`] on the open media body,
    /// then go offline and end the body.
    #[track_caller]
    pub fn broadcast_ends(&self, loops: u32) {
        self.push(FlvLoop::tiny().stream(loops));
        self.set_offline();
        self.end();
    }

    /// Abort the open media body, as a dropped connection would.
    #[track_caller]
    pub fn reset(&self) {
        let body = self.room.media.lock().expect("room media lock").body.take();
        let body = body.expect("no media request is open");
        // The backend may have hung up already; then there is nothing to abort.
        let _ = body.unbounded_send(Err(std::io::Error::other("fake platform reset")));
    }
}

/// A live status answer.
pub struct Live(Map<String, Value>);

impl Live {
    fn new(title: &str) -> Self {
        let mut answer = Map::new();
        answer.insert("live".to_owned(), json!(true));
        answer.insert("title".to_owned(), json!(title));
        answer.insert("streams".to_owned(), json!([]));
        Self(answer)
    }

    pub fn category(mut self, category: &str) -> Self {
        self.0.insert("category".to_owned(), json!(category));
        self
    }

    pub fn artist(mut self, artist: &str) -> Self {
        self.0.insert("artist".to_owned(), json!(artist));
        self
    }

    pub fn avatar(mut self, avatar: &str) -> Self {
        self.0.insert("avatar".to_owned(), json!(avatar));
        self
    }

    pub fn cover(mut self, cover: &str) -> Self {
        self.0.insert("cover".to_owned(), json!(cover));
        self
    }

    pub fn viewers(mut self, viewers: u64) -> Self {
        self.0.insert("viewers".to_owned(), json!(viewers));
        self
    }

    /// When the platform says the broadcast started (RFC 3339).
    pub fn started_at(mut self, started_at: &str) -> Self {
        self.0.insert("started_at".to_owned(), json!(started_at));
        self
    }

    /// `MediaInfo.extras`.
    pub fn extras(mut self, extras: Value) -> Self {
        self.0.insert("extras".to_owned(), extras);
        self
    }

    /// A header of `MediaInfo.headers`, which the media request carries too.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.0
            .entry("headers")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("headers object")
            .insert(name.to_owned(), json!(value));
        self
    }

    /// Add a stream candidate (`url`, `format`, `media`, `quality`, `bitrate`,
    /// `priority`, `extras`, `expires_at`).
    pub fn stream(mut self, stream: Value) -> Self {
        self.0
            .get_mut("streams")
            .and_then(Value::as_array_mut)
            .expect("streams array")
            .push(stream);
        self
    }
}
