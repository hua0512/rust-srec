use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use rustc_hash::FxHashSet;
use rustls::{ClientConfig, crypto::aws_lc_rs};
use rustls_platform_verifier::BuilderVerifierExt;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::hash::Hash;
use std::io::Read;
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Mutex, OwnedSemaphorePermit, RwLock, Semaphore, mpsc};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderMap;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, client_async_tls_with_config,
    tungstenite::protocol::Message,
};
use tracing::{debug, info, trace, warn};
use url::Url;

use crate::danmaku::error::{DanmakuError, Result};
use crate::danmaku::event::DanmuItem;
use crate::danmaku::provider::{DanmuConnection, DanmuProvider, DanmuStream};
use crate::danmaku::proxy::{self, BoxedTransport, DanmuProxy};
use crate::danmaku::{ConnectionConfig, DanmuHistory};
use crate::extractor::utils::merge_cookie_headers;

const MAX_ACTIVE_CONNECTIONS: usize = 1024;
const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a connection must hold before it counts as established. A server
/// that answers heartbeats must also have sent something by then.
/// Servers that refuse a client often accept the connection and drop it within
/// seconds.
const ESTABLISHED_AFTER: Duration = Duration::from_secs(30);
/// Heartbeats a server may leave unanswered before the connection counts as
/// dead, and the shortest silence that does, for platforms with a fast
/// heartbeat.
const MISSED_HEARTBEATS: u32 = 3;
const MIN_SILENCE_LIMIT: Duration = Duration::from_secs(60);
const MAX_WS_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_WS_FRAME_BYTES: usize = 2 * 1024 * 1024;

/// Maximum decompressed size (4 MiB) accepted for a single compressed danmaku frame.
pub(crate) const MAX_DECOMPRESSED_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Bounded FIFO set of recently seen message IDs for dropping server re-deliveries.
///
/// Allocates lazily so shared protocol factories carry zero buffer overhead.
#[derive(Clone, Debug)]
pub(crate) struct BoundedIdSet<T> {
    order: VecDeque<T>,
    members: FxHashSet<T>,
    capacity: usize,
}

impl<T: Copy + Eq + Hash> BoundedIdSet<T> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            order: VecDeque::new(),
            members: FxHashSet::default(),
            capacity,
        }
    }

    /// Records `id` and returns `true` when it was not already present.
    pub(crate) fn insert(&mut self, id: T) -> bool {
        if self.capacity == 0 {
            return true;
        }
        if !self.members.insert(id) {
            return false;
        }
        self.order.push_back(id);
        while self.order.len() > self.capacity {
            if let Some(old) = self.order.pop_front() {
                self.members.remove(&old);
            }
        }
        true
    }

    pub(crate) fn clear(&mut self) {
        self.order.clear();
        self.members.clear();
    }
}

/// Reads up to `limit` bytes from `reader`, returning a protocol error if the
/// decompressed stream exceeds `limit`.
pub(crate) fn read_bounded<R: Read>(reader: R, limit: usize, label: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    reader
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut out)?;
    if out.len() > limit {
        return Err(DanmakuError::protocol(format!(
            "{label} decompressed frame exceeds maximum size of {limit} bytes"
        )));
    }
    Ok(out)
}

const ENV_NATIVE_TLS_HOSTS: &str = "RUST_SREC_NATIVE_TLS_HOSTS";

#[inline]
pub(crate) fn ws_headers_origin_referer(origin: &'static str, referer: &'static str) -> HeaderMap {
    let mut headers = HeaderMap::with_capacity(2);
    headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
    headers.insert(header::REFERER, HeaderValue::from_static(referer));
    headers
}

#[inline]
pub(crate) fn ws_headers_origin_ua(origin: &'static str, user_agent: &'static str) -> HeaderMap {
    let mut headers = HeaderMap::with_capacity(2);
    headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
    headers.insert(header::USER_AGENT, HeaderValue::from_static(user_agent));
    headers
}

#[inline]
pub(crate) fn ws_headers_origin_referer_ua(
    origin: &'static str,
    referer: &'static str,
    user_agent: &'static str,
) -> HeaderMap {
    let mut headers = HeaderMap::with_capacity(3);
    headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
    headers.insert(header::REFERER, HeaderValue::from_static(referer));
    headers.insert(header::USER_AGENT, HeaderValue::from_static(user_agent));
    headers
}

fn default_native_tls_hosts() -> Vec<String> {
    // Douyu danmu uses legacy TLS configs on some POPs.
    vec!["danmuproxy.douyu.com".to_string()]
}

fn native_tls_hosts_from_env() -> Vec<String> {
    let Ok(raw) = std::env::var(ENV_NATIVE_TLS_HOSTS) else {
        return Vec::new();
    };
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

fn host_matches_entry(host: &str, entry: &str) -> bool {
    let entry = entry.trim();
    if entry.is_empty() {
        return false;
    }

    if host.eq_ignore_ascii_case(entry) {
        return true;
    }

    let normalized = entry.strip_prefix('.').unwrap_or(entry);
    host.len() > normalized.len()
        && host
            .to_ascii_lowercase()
            .ends_with(&format!(".{normalized}").to_ascii_lowercase())
}

fn should_use_native_tls(host: &str) -> bool {
    static HOSTS: OnceLock<Vec<String>> = OnceLock::new();
    let hosts = HOSTS.get_or_init(|| {
        let mut hosts = default_native_tls_hosts();
        hosts.extend(native_tls_hosts_from_env());
        hosts
    });
    hosts.iter().any(|entry| host_matches_entry(host, entry))
}

fn install_rustls_provider() {
    static PROVIDER_INSTALLED: OnceLock<()> = OnceLock::new();
    PROVIDER_INSTALLED.get_or_init(|| {
        if let Err(e) = aws_lc_rs::default_provider().install_default() {
            debug!(existing_provider = ?e, "rustls CryptoProvider already installed");
        }
    });
}

pub(crate) fn rustls_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            install_rustls_provider();

            let provider = Arc::new(aws_lc_rs::default_provider());
            let tls_config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("Failed to configure default TLS protocol versions")
                .with_platform_verifier()
                .expect("Failed to configure platform verifier")
                .with_no_client_auth();

            Arc::new(tls_config)
        })
        .clone()
}

fn rustls_connector() -> Connector {
    Connector::Rustls(rustls_config())
}

#[cfg(feature = "tls-native-fallback")]
fn native_tls_connector() -> Option<Connector> {
    static CONNECTOR: OnceLock<Option<native_tls::TlsConnector>> = OnceLock::new();
    let connector = CONNECTOR
        .get_or_init(|| native_tls::TlsConnector::new().ok())
        .clone()?;
    Some(Connector::NativeTls(connector))
}

fn connector_for_url(url: &str) -> Connector {
    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string));

    if let Some(host) = host.as_deref()
        && should_use_native_tls(host)
    {
        #[cfg(feature = "tls-native-fallback")]
        {
            match native_tls_connector() {
                Some(connector) => {
                    debug!(%host, "Using native-tls for WebSocket connection");
                    return connector;
                }
                None => {
                    warn!(%host, "Failed to create native-tls connector; falling back to rustls")
                }
            }
        }

        #[cfg(not(feature = "tls-native-fallback"))]
        {
            debug!(%host, "native-tls requested for WebSocket but feature tls-native-fallback not enabled; using rustls");
        }
    }

    rustls_connector()
}

type DanmuSocket = WebSocketStream<MaybeTlsStream<BoxedTransport>>;

/// Opens the WebSocket at `url` with `headers` added to the upgrade, through
/// `proxy` when one is set.
async fn open_websocket(
    url: &str,
    headers: &HeaderMap,
    proxy: Option<&DanmuProxy>,
) -> Result<DanmuSocket> {
    let invalid = |error: &dyn std::fmt::Display| {
        DanmakuError::connection(format!("invalid WebSocket URL: {error}"))
    };
    let mut request = url.into_client_request().map_err(|e| invalid(&e))?;
    for (name, value) in headers {
        request.headers_mut().insert(name, value.clone());
    }
    let (host, port) = proxy::endpoint(&Url::parse(url).map_err(|e| invalid(&e))?)?;
    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(MAX_WS_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_WS_FRAME_BYTES));
    let connector = connector_for_url(url);

    let (socket, _) = tokio::time::timeout(WS_CONNECT_TIMEOUT, async {
        let stream = proxy::open_transport(&host, port, proxy).await?;
        client_async_tls_with_config(request, stream, Some(ws_config), Some(connector))
            .await
            .map_err(|error| DanmakuError::connection(error.to_string()))
    })
    .await
    .map_err(|_| DanmakuError::connection("WebSocket handshake timed out"))??;
    Ok(socket)
}

/// Creates isolated protocol state for WebSocket danmaku connections.
///
/// Factories are shared by the provider and must not reuse connection state. Each call to
/// [`create_protocol`](Self::create_protocol) must return a fresh protocol instance that can
/// be moved into one connection task.
pub trait DanmuProtocolFactory: Send + Sync + 'static {
    /// Task-owned protocol created by this factory.
    type Protocol: DanmuProtocol;

    /// Returns the platform identifier used by the provider registry.
    fn platform(&self) -> &str;

    /// Returns whether `url` belongs to this platform.
    fn supports_url(&self, url: &str) -> bool;

    /// Extracts the platform room identifier from `url`.
    fn extract_room_id(&self, url: &str) -> Option<String>;

    /// Creates fresh state for one connection.
    fn create_protocol(&self) -> Self::Protocol;
}

/// Output produced while decoding one WebSocket frame.
///
/// Protocol responses are written to the socket before decoded danmaku items are
/// published, preserving the ordering of acknowledgements and authentication steps.
#[derive(Debug, Default)]
#[must_use]
pub struct DanmuProtocolOutput {
    items: Vec<DanmuItem>,
    outbound: Vec<Message>,
}

impl DanmuProtocolOutput {
    /// Creates output containing decoded `items` and outbound WebSocket frames.
    pub fn new(items: Vec<DanmuItem>, outbound: Vec<Message>) -> Self {
        Self { items, outbound }
    }

    /// Creates output containing only decoded danmaku items.
    pub fn items(items: Vec<DanmuItem>) -> Self {
        Self::new(items, Vec::new())
    }

    /// Creates output containing only outbound WebSocket frames.
    pub fn outbound(outbound: Vec<Message>) -> Self {
        Self::new(Vec::new(), outbound)
    }

    /// Separates decoded items from outbound WebSocket frames.
    pub fn into_parts(self) -> (Vec<DanmuItem>, Vec<Message>) {
        (self.items, self.outbound)
    }
}

impl From<Vec<DanmuItem>> for DanmuProtocolOutput {
    fn from(items: Vec<DanmuItem>) -> Self {
        Self::items(items)
    }
}

/// Task-owned state machine for one WebSocket connection.
///
/// The connection runner calls every method serially from one Tokio task. Implementations
/// can therefore use ordinary mutable fields and do not need locks or atomics for
/// connection-local state.
pub trait DanmuProtocol: Send + 'static {
    /// Resolves the WebSocket URL for `room_id` and updates connection state as needed.
    ///
    /// # Errors
    ///
    /// Returns an error when endpoint discovery or session initialization fails.
    fn websocket_url(&mut self, room_id: &str) -> impl Future<Output = Result<String>> + Send;

    /// Returns custom headers for the WebSocket upgrade.
    fn headers(&self, _room_id: &str) -> HeaderMap {
        HeaderMap::new()
    }

    /// Get cookies for the danmu connection.
    ///
    /// When `send_cookie_header()` is true, these cookies may be sent as the `Cookie`
    /// header during the WebSocket upgrade.
    fn cookies(&self) -> Option<String> {
        None
    }

    /// Whether to send the `Cookie` header during the WebSocket upgrade.
    ///
    /// Defaults to `true` to preserve historical behavior, but platforms that don't
    /// require cookies (or where cookies are sensitive) should override to `false`.
    fn send_cookie_header(&self) -> bool {
        true
    }

    /// Normalize/adjust cookies before sending them.
    ///
    /// This is useful for platforms that require specific cookie keys to exist
    /// or need to alias cookie names.
    fn normalize_cookies(&self, cookies: &str) -> String {
        cookies.to_string()
    }

    /// Hands the protocol the client for its HTTP requests when the connection
    /// goes through a proxy. Protocols that make requests before connecting
    /// must send them with this client, so they leave through the same proxy
    /// as the WebSocket.
    fn use_http_client(&mut self, _client: reqwest::Client) {}

    /// Hands the protocol what earlier connections of the same recording
    /// received, for platforms that send recent messages again after a
    /// reconnect.
    fn use_history(&mut self, _history: DanmuHistory) {}

    /// Configure protocol state based on connection inputs.
    ///
    /// This is useful for passing derived session information (e.g. uid) into
    /// handshake/auth messages.
    fn configure_connection(
        &mut self,
        _cookies: Option<&str>,
        _extras: Option<&HashMap<String, String>>,
    ) {
    }

    /// Generates handshake messages to send after the WebSocket upgrade.
    ///
    /// # Errors
    ///
    /// Returns an error when authentication or room-join messages cannot be built.
    fn handshake_messages(
        &mut self,
        _room_id: &str,
    ) -> impl Future<Output = Result<Vec<Message>>> + Send {
        async { Ok(vec![]) }
    }

    /// Generate heartbeat message (if any)
    fn heartbeat_message(&self) -> Option<Message> {
        None
    }

    /// Heartbeat interval (default: 30 seconds)
    fn heartbeat_interval(&self) -> Duration {
        Duration::from_secs(30)
    }

    /// Whether the server answers each [`heartbeat_message`](Self::heartbeat_message),
    /// even in a room without chat.
    ///
    /// The runner drops a connection whose server leaves several heartbeats
    /// unanswered. Without that, a connection lost without a close frame looks
    /// the same as a quiet room. Return `false` for a server that is not known
    /// to answer, or its quiet rooms lose working connections.
    fn server_answers_heartbeat(&self) -> bool {
        true
    }

    /// Decodes one WebSocket frame and advances the connection state machine.
    ///
    /// The returned [`DanmuProtocolOutput`] may contain danmaku items, protocol responses,
    /// or both. `room_id` is available for protocols whose responses require room context.
    ///
    /// # Errors
    ///
    /// Returns an error when the frame is invalid for the current protocol state or a
    /// required response cannot be constructed. Such an error ends the connection.
    fn decode_message(
        &mut self,
        message: &Message,
        room_id: &str,
    ) -> impl Future<Output = Result<DanmuProtocolOutput>> + Send;
}

/// Internal state for a WebSocket connection
struct WsConnectionState {
    /// Task handles
    tasks: Vec<JoinHandle<()>>,
    /// Shutdown sender
    shutdown_tx: Option<mpsc::Sender<()>>,
}

/// Owned by the spawned connection task so normal exits, task aborts, and panics
/// all release the active-connection semaphore permit and evict the map entry.
struct TaskCleanupGuard {
    connection_id: String,
    connections: Arc<RwLock<HashMap<String, Arc<Mutex<WsConnectionState>>>>>,
    cleanup_state: Arc<Mutex<WsConnectionState>>,
    _connection_permit: OwnedSemaphorePermit,
}

impl Drop for TaskCleanupGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.connections.try_write() {
            if map
                .get(&self.connection_id)
                .is_some_and(|existing| Arc::ptr_eq(existing, &self.cleanup_state))
            {
                map.remove(&self.connection_id);
            }
            return;
        }
        let connections = Arc::clone(&self.connections);
        let connection_id = std::mem::take(&mut self.connection_id);
        let cleanup_state = Arc::clone(&self.cleanup_state);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let mut map = connections.write().await;
                if map
                    .get(&connection_id)
                    .is_some_and(|existing| Arc::ptr_eq(existing, &cleanup_state))
                {
                    map.remove(&connection_id);
                }
            });
        }
    }
}

impl WsConnectionState {
    fn abort_tasks(&mut self) {
        for task in self.tasks.drain(..) {
            task.abort();
        }
    }
}

impl Drop for WsConnectionState {
    fn drop(&mut self) {
        self.abort_tasks();
    }
}

/// WebSocket danmaku provider backed by a shared protocol factory.
pub struct WebSocketDanmuProvider<F: DanmuProtocolFactory> {
    factory: Arc<F>,
    /// Active connections
    connections: Arc<RwLock<HashMap<String, Arc<Mutex<WsConnectionState>>>>>,
    connection_semaphore: Arc<Semaphore>,
}

impl<F: DanmuProtocolFactory> WebSocketDanmuProvider<F> {
    /// Creates a provider that uses `factory` for every connection.
    pub fn with_factory(factory: F) -> Self {
        Self {
            factory: Arc::new(factory),
            connections: Arc::new(RwLock::new(HashMap::new())),
            connection_semaphore: Arc::new(Semaphore::new(MAX_ACTIVE_CONNECTIONS)),
        }
    }

    async fn spawn_connection_task(
        &self,
        connection_id: String,
        room_id: &str,
        config: ConnectionConfig,
        connection_permit: OwnedSemaphorePermit,
    ) -> Result<mpsc::Receiver<DanmuItem>> {
        let http_client = config
            .proxy
            .as_ref()
            .map(DanmuProxy::http_client)
            .transpose()?;

        let (message_tx, message_rx) = mpsc::channel(100);
        let (shutdown_tx, shutdown_rx) = mpsc::channel(1);

        let my_state = Arc::new(Mutex::new(WsConnectionState {
            tasks: Vec::new(),
            shutdown_tx: Some(shutdown_tx),
        }));
        let mut state_guard = my_state.lock().await;
        self.connections
            .write()
            .await
            .insert(connection_id.clone(), Arc::clone(&my_state));

        let mut protocol = self.factory.create_protocol();
        let platform = self.factory.platform().to_string();
        let room_id = room_id.to_string();
        let connections = Arc::clone(&self.connections);
        let cleanup_state = Arc::clone(&my_state);

        let handle = tokio::spawn(async move {
            let _cleanup_guard = TaskCleanupGuard {
                connection_id,
                connections,
                cleanup_state,
                _connection_permit: connection_permit,
            };
            let ended = match open_connection(&mut protocol, &room_id, &config, http_client).await {
                Ok(socket) => relay(protocol, socket, &room_id, &message_tx, shutdown_rx).await,
                Err(error) => Err(error),
            };
            match ended {
                Ok(()) => debug!(platform, room_id, "Danmu connection released"),
                Err(error) => warn!(platform, room_id, %error, "Danmu connection ended"),
            }
        });

        state_guard.tasks.push(handle);
        drop(state_guard);

        Ok(message_rx)
    }
}

/// The upgrade headers for `room_id`, with the `Cookie` header `protocol` wants.
fn upgrade_headers<P: DanmuProtocol>(
    protocol: &P,
    room_id: &str,
    cookies: Option<&str>,
) -> HeaderMap {
    let mut headers = protocol.headers(room_id);
    if !protocol.send_cookie_header() {
        headers.remove(header::COOKIE);
        return headers;
    }
    let Some(cookies) = cookies.map(str::trim).filter(|cookies| !cookies.is_empty()) else {
        return headers;
    };
    let merged = headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|existing| merge_cookie_headers(Some(existing), Some(cookies)))
        .unwrap_or_else(|| cookies.to_string());
    match HeaderValue::from_str(&protocol.normalize_cookies(&merged)) {
        Ok(value) => {
            headers.insert(header::COOKIE, value);
        }
        Err(error) => warn!(%error, "Failed to build Cookie header; skipping"),
    }
    headers
}

/// Connects to `room_id` and sends the protocol's handshake.
async fn open_connection<P: DanmuProtocol>(
    protocol: &mut P,
    room_id: &str,
    config: &ConnectionConfig,
    http_client: Option<reqwest::Client>,
) -> Result<DanmuSocket> {
    if let Some(client) = http_client {
        protocol.use_http_client(client);
    }
    protocol.use_history(config.history.clone());
    let cookies = merge_cookie_headers(protocol.cookies().as_deref(), config.cookies.as_deref())
        .map(|cookies| protocol.normalize_cookies(&cookies));
    protocol.configure_connection(cookies.as_deref(), config.extras.as_ref());

    let url = protocol.websocket_url(room_id).await?;
    info!(
        proxied = config.proxy.is_some(),
        "Connecting to WebSocket: {}",
        crate::proxy::redacted_url(&url)
    );
    let headers = upgrade_headers(protocol, room_id, cookies.as_deref());
    let mut socket = open_websocket(&url, &headers, config.proxy.as_ref()).await?;
    info!("Connected to WebSocket for room {room_id}");
    for message in protocol.handshake_messages(room_id).await? {
        socket.send(message).await.map_err(socket_error)?;
    }
    Ok(socket)
}

fn socket_error(error: tokio_tungstenite::tungstenite::Error) -> DanmakuError {
    DanmakuError::connection(format!("WebSocket error: {error}"))
}

/// Relays an open connection until it is lost, which is an error, or released
/// through `shutdown_rx` or by dropping the item receiver.
async fn relay<P: DanmuProtocol, S: AsyncRead + AsyncWrite + Unpin>(
    mut protocol: P,
    mut socket: WebSocketStream<S>,
    room_id: &str,
    items_tx: &mpsc::Sender<DanmuItem>,
    mut shutdown_rx: mpsc::Receiver<()>,
) -> Result<()> {
    let sends_heartbeat = protocol.heartbeat_message().is_some();
    let heartbeat_interval = protocol.heartbeat_interval().max(Duration::from_millis(1));
    let connected_at = tokio::time::Instant::now();
    let mut heartbeat_timer =
        tokio::time::interval_at(connected_at + heartbeat_interval, heartbeat_interval);
    heartbeat_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let watches_silence = sends_heartbeat && protocol.server_answers_heartbeat();
    let silence_limit = (heartbeat_interval * MISSED_HEARTBEATS).max(MIN_SILENCE_LIMIT);
    let mut last_frame_at = connected_at;
    // Nothing more can be asked of a server that is not known to answer: its
    // quiet rooms may never send a frame.
    let mut answered = !watches_silence;
    let mut established = false;

    loop {
        tokio::select! {
            _ = heartbeat_timer.tick(), if sends_heartbeat => {
                if let Some(message) = protocol.heartbeat_message() {
                    socket.send(message).await.map_err(socket_error)?;
                    trace!("Sent heartbeat for {room_id}");
                }
            }

            frame = socket.next() => {
                let Some(frame) = frame else {
                    return Err(DanmakuError::connection("WebSocket stream closed"));
                };
                let frame = frame.map_err(socket_error)?;
                let (items, outbound) =
                    protocol.decode_message(&frame, room_id).await?.into_parts();
                for response in outbound {
                    socket.send(response).await.map_err(socket_error)?;
                }
                for item in items {
                    if items_tx.send(item).await.is_err() {
                        return Ok(());
                    }
                }
                answered = true;
                // Taken after the items are delivered, so the time a slow
                // consumer needs does not count as the server's silence.
                last_frame_at = tokio::time::Instant::now();
            }

            _ = tokio::time::sleep_until(connected_at + ESTABLISHED_AFTER),
                if answered && !established =>
            {
                established = true;
                if items_tx.send(DanmuItem::Established).await.is_err() {
                    return Ok(());
                }
            }

            _ = tokio::time::sleep_until(last_frame_at + silence_limit), if watches_silence => {
                return Err(DanmakuError::connection(format!(
                    "the server has not answered for {}s",
                    last_frame_at.elapsed().as_secs()
                )));
            }

            _ = items_tx.closed() => {
                if let Err(error) = socket.close(None).await {
                    debug!(%error, "Failed to close WebSocket after stream drop");
                }
                return Ok(());
            }

            _ = shutdown_rx.recv() => {
                if let Err(error) = socket.close(None).await {
                    debug!(%error, "Failed to close WebSocket during shutdown");
                }
                return Ok(());
            }
        }
    }
}

#[async_trait]
impl<F: DanmuProtocolFactory> DanmuProvider for WebSocketDanmuProvider<F> {
    fn platform(&self) -> &str {
        self.factory.platform()
    }

    async fn connect(&self, room_id: &str, config: ConnectionConfig) -> Result<DanmuStream> {
        let connection_permit = self
            .connection_semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                DanmakuError::connection(format!(
                    "Too many active connections (max {})",
                    MAX_ACTIVE_CONNECTIONS
                ))
            })?;

        let connection_id = format!("{}-{}-{}", self.platform(), room_id, uuid::Uuid::new_v4());
        let items = self
            .spawn_connection_task(connection_id.clone(), room_id, config, connection_permit)
            .await?;

        // The upgrade and handshake run in the task spawned by `spawn_connection_task`,
        // so the handle is returned before the socket is live. The caller learns
        // the outcome from `items`.
        let connection = DanmuConnection::new(connection_id, self.platform(), room_id);
        Ok(DanmuStream { connection, items })
    }

    async fn disconnect(&self, connection: &DanmuConnection) -> Result<()> {
        if let Some(state_arc) = self.connections.write().await.remove(&connection.id) {
            let mut state = state_arc.lock().await;
            if let Some(tx) = state.shutdown_tx.take()
                && let Err(error) = tx.try_send(())
            {
                trace!(%error, "WebSocket task already stopping");
            }
            state.abort_tasks();
        }
        Ok(())
    }

    fn supports_url(&self, url: &str) -> bool {
        self.factory.supports_url(url)
    }

    fn extract_room_id(&self, url: &str) -> Option<String> {
        self.factory.extract_room_id(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::danmaku::DanmuMessage;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    /// Connects to `url` and turns each text frame into a chat message.
    struct TextFactory {
        url: String,
        given_client: Arc<AtomicBool>,
    }

    struct TextProtocol {
        url: String,
        given_client: Arc<AtomicBool>,
        history: DanmuHistory,
    }

    impl DanmuProtocolFactory for TextFactory {
        type Protocol = TextProtocol;

        fn platform(&self) -> &str {
            "test"
        }

        fn supports_url(&self, _url: &str) -> bool {
            false
        }

        fn extract_room_id(&self, _url: &str) -> Option<String> {
            None
        }

        fn create_protocol(&self) -> TextProtocol {
            TextProtocol {
                url: self.url.clone(),
                given_client: self.given_client.clone(),
                history: DanmuHistory::default(),
            }
        }
    }

    impl DanmuProtocol for TextProtocol {
        fn use_http_client(&mut self, _client: reqwest::Client) {
            self.given_client.store(true, Ordering::SeqCst);
        }

        fn use_history(&mut self, history: DanmuHistory) {
            self.history = history;
        }

        async fn websocket_url(&mut self, _room_id: &str) -> Result<String> {
            Ok(self.url.clone())
        }

        async fn decode_message(
            &mut self,
            message: &Message,
            _room_id: &str,
        ) -> Result<DanmuProtocolOutput> {
            let Message::Text(text) = message else {
                return Ok(DanmuProtocolOutput::default());
            };
            if let Ok(id) = text.parse()
                && !self.history.insert_message(id)
            {
                return Ok(DanmuProtocolOutput::default());
            }
            let item = DanmuItem::Message(DanmuMessage::chat("1", "u", "u", text.as_str()));
            Ok(vec![item].into())
        }
    }

    /// A WebSocket server that sends one text frame to each client.
    async fn websocket_server() -> TcpListener {
        TcpListener::bind("127.0.0.1:0").await.unwrap()
    }

    async fn serve_one(listener: TcpListener) {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        socket.send(Message::text("hello")).await.unwrap();
        // Hold the socket open until the client goes away.
        while socket.next().await.is_some_and(|frame| frame.is_ok()) {}
    }

    /// An HTTP proxy that forwards one tunnel and reports its CONNECT line.
    async fn forwarding_proxy() -> (u16, tokio::sync::oneshot::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (seen, request) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (client, _) = listener.accept().await.unwrap();
            let mut client = tokio::io::BufReader::new(client);
            let mut connect = String::new();
            client.read_line(&mut connect).await.unwrap();
            loop {
                let mut line = String::new();
                client.read_line(&mut line).await.unwrap();
                if line == "\r\n" {
                    break;
                }
            }
            let target = connect.split_whitespace().nth(1).unwrap().to_owned();
            seen.send(connect).unwrap();
            let mut upstream = TcpStream::connect(target).await.unwrap();
            let mut client = client.into_inner();
            client
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .await
                .unwrap();
            let _copied = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        });
        (port, request)
    }

    #[tokio::test]
    async fn a_proxied_connection_runs_inside_the_tunnel() {
        let server = websocket_server().await;
        let server_port = server.local_addr().unwrap().port();
        tokio::spawn(serve_one(server));
        let (proxy_port, connect) = forwarding_proxy().await;
        let given_client = Arc::new(AtomicBool::new(false));
        let provider = WebSocketDanmuProvider::with_factory(TextFactory {
            url: format!("ws://127.0.0.1:{server_port}/room"),
            given_client: given_client.clone(),
        });
        let proxy = DanmuProxy::parse(&format!("http://127.0.0.1:{proxy_port}")).unwrap();
        let mut stream = provider
            .connect("room", ConnectionConfig::default().with_proxy(Some(proxy)))
            .await
            .unwrap();
        let item = tokio::time::timeout(Duration::from_secs(5), stream.items.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(item, DanmuItem::Message(message) if message.content == "hello"));
        assert_eq!(
            connect.await.unwrap(),
            format!("CONNECT 127.0.0.1:{server_port} HTTP/1.1\r\n")
        );
        assert!(given_client.load(Ordering::SeqCst));
        provider.disconnect(&stream.connection).await.unwrap();
    }

    #[tokio::test]
    async fn an_unreachable_proxy_never_falls_back_to_a_direct_connection() {
        let server = websocket_server().await;
        let server_port = server.local_addr().unwrap().port();
        // Bound then released, so nothing listens on the proxy's port.
        let proxy_port = {
            let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
            closed.local_addr().unwrap().port()
        };
        let provider = WebSocketDanmuProvider::with_factory(TextFactory {
            url: format!("ws://127.0.0.1:{server_port}/room"),
            given_client: Arc::default(),
        });
        let proxy = DanmuProxy::parse(&format!("socks5h://127.0.0.1:{proxy_port}")).unwrap();
        let config = ConnectionConfig::default().with_proxy(Some(proxy));
        let mut stream = provider.connect("room", config).await.unwrap();
        let closed = tokio::time::timeout(Duration::from_secs(5), stream.items.recv())
            .await
            .unwrap();
        assert!(closed.is_none());
        let direct = tokio::time::timeout(Duration::from_millis(100), server.accept()).await;
        assert!(direct.is_err(), "the server was reached directly");
        provider.disconnect(&stream.connection).await.unwrap();
    }

    #[test]
    fn test_merge_cookie_headers_ignores_empty_parts() {
        let base = "a=1; ; b=2; invalid";
        let extra = "b=3; c=4; =nope; d=";
        assert_eq!(
            merge_cookie_headers(Some(base), Some(extra)).as_deref(),
            Some("a=1; b=3; c=4")
        );
    }

    #[tokio::test]
    async fn a_reconnect_with_the_same_config_recognises_messages_sent_again() {
        let listener = websocket_server().await;
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for messages in [["1", "2"], ["2", "3"]] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                for message in messages {
                    socket.send(Message::text(message)).await.unwrap();
                }
                socket.close(None).await.unwrap();
            }
        });
        let provider = WebSocketDanmuProvider::with_factory(TextFactory {
            url: format!("ws://127.0.0.1:{port}/room"),
            given_client: Arc::default(),
        });

        let config = ConnectionConfig::default();
        let mut received = Vec::new();
        for _ in 0..2 {
            let mut stream = provider.connect("room", config.clone()).await.unwrap();
            while let Some(item) = stream.items.recv().await {
                if let DanmuItem::Message(message) = item {
                    received.push(message.content);
                }
            }
        }
        assert_eq!(received, ["1", "2", "3"]);
    }

    #[tokio::test]
    async fn a_dropped_connection_ends_the_stream_and_releases_its_permit() {
        use std::sync::atomic::AtomicUsize;

        let listener = websocket_server().await;
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_srv = accepted.clone();

        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                accepted_srv.fetch_add(1, Ordering::SeqCst);
                if let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await {
                    let _ = ws.close(None).await;
                }
            }
        });

        let provider = WebSocketDanmuProvider::with_factory(TextFactory {
            url: format!("ws://127.0.0.1:{port}/room"),
            given_client: Arc::default(),
        });

        let mut stream = provider
            .connect("room", ConnectionConfig::default())
            .await
            .unwrap();

        let next = tokio::time::timeout(Duration::from_secs(5), stream.items.recv())
            .await
            .expect("the stream must end with its connection");
        assert!(next.is_none());
        assert_eq!(accepted.load(Ordering::SeqCst), 1);

        // Wait briefly for the spawned task's post-loop cleanup to finish, without calling disconnect().
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while provider.connection_semaphore.available_permits() < MAX_ACTIVE_CONNECTIONS
            && tokio::time::Instant::now() < deadline
        {
            tokio::task::yield_now().await;
        }

        assert_eq!(
            provider.connection_semaphore.available_permits(),
            MAX_ACTIVE_CONNECTIONS,
            "connection permit leaked after natural task exit"
        );
        assert!(
            provider.connections.read().await.is_empty(),
            "connections map entry leaked after natural task exit"
        );
    }

    /// Sends a heartbeat every 10 seconds and turns text frames into chat.
    struct HeartbeatProtocol {
        server_answers: bool,
    }

    impl DanmuProtocol for HeartbeatProtocol {
        async fn websocket_url(&mut self, _room_id: &str) -> Result<String> {
            unreachable!("the test connects the socket itself")
        }

        fn heartbeat_message(&self) -> Option<Message> {
            Some(Message::text("heartbeat"))
        }

        fn heartbeat_interval(&self) -> Duration {
            Duration::from_secs(10)
        }

        fn server_answers_heartbeat(&self) -> bool {
            self.server_answers
        }

        async fn decode_message(
            &mut self,
            message: &Message,
            _room_id: &str,
        ) -> Result<DanmuProtocolOutput> {
            Ok(match message {
                Message::Text(text) => vec![DanmuItem::Message(DanmuMessage::chat(
                    "1",
                    "u",
                    "u",
                    text.as_str(),
                ))]
                .into(),
                _ => DanmuProtocolOutput::default(),
            })
        }
    }

    /// Relays a connection whose server answers the first `answers` heartbeats
    /// and never closes it. Returns the items received within ten minutes and
    /// when the connection ended, if it did.
    async fn relay_silent_server(
        server_answers: bool,
        answers: usize,
    ) -> (Vec<DanmuItem>, Option<Duration>) {
        use tokio_tungstenite::tungstenite::protocol::Role;

        let (client, server) = tokio::io::duplex(4096);
        let client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        // Ends with the client's side of the pipe.
        tokio::spawn(async move {
            let mut heartbeats = 0;
            while let Some(Ok(_)) = server.next().await {
                heartbeats += 1;
                if heartbeats <= answers {
                    server.send(Message::binary(vec![0])).await.unwrap();
                }
            }
        });

        let (items_tx, mut items_rx) = mpsc::channel(8);
        let (_shutdown_tx, shutdown_rx) = mpsc::channel(1);
        let started = tokio::time::Instant::now();
        let ended = tokio::time::timeout(
            Duration::from_secs(600),
            relay(
                HeartbeatProtocol { server_answers },
                client,
                "room",
                &items_tx,
                shutdown_rx,
            ),
        )
        .await
        .ok()
        .map(|result| {
            result.expect_err("nothing released the connection");
            started.elapsed()
        });
        let items = std::iter::from_fn(|| items_rx.try_recv().ok()).collect();
        (items, ended)
    }

    /// The server's answers, not chat, show that a connection works: a quiet
    /// room keeps its connection, and one lost without a close frame ends.
    #[tokio::test(start_paused = true)]
    async fn a_connection_ends_when_its_server_stops_answering_heartbeats() {
        let established = |items: &[DanmuItem]| matches!(items, [DanmuItem::Established]);

        let (items, ended) = relay_silent_server(true, usize::MAX).await;
        assert_eq!(ended, None, "a quiet room lost a working connection");
        assert!(established(&items), "{items:?}");

        // Answers at 10, 20, 30 and 40 seconds, then nothing.
        let (items, ended) = relay_silent_server(true, 4).await;
        assert_eq!(ended.map(|at| at.as_secs()), Some(100));
        assert!(established(&items), "{items:?}");

        let (items, ended) = relay_silent_server(true, 0).await;
        assert_eq!(ended.map(|at| at.as_secs()), Some(60));
        assert!(items.is_empty(), "an unanswered connection never worked");

        let (items, ended) = relay_silent_server(false, 0).await;
        assert_eq!(ended, None, "this server is not known to answer");
        assert!(established(&items), "{items:?}");
    }
}
