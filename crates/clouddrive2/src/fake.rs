//! A scripted CloudDrive2 server for tests (feature `fake-server`).
//!
//! [`FakeServer`] listens on an ephemeral loopback port and answers the
//! RPCs [`Client`] calls over gRPC-Web, the way CloudDrive2 does as far as
//! its documentation and observed behaviour go:
//!
//! - Every call is recorded ([`FakeServer::calls`]); any RPC can be made to
//!   fail ([`FakeServer::fail`]), to take effect and still answer with an
//!   error ([`FakeServer::fail_replies`]), or to be handled late
//!   ([`FakeServer::delay`]). Calls other than `GetSystemInfo` and
//!   `GetApiTokenInfo` need `authorization: Bearer <token>` with the
//!   server's token ([`FakeServer::TOKEN`] unless changed), else they fail
//!   with `UNAUTHENTICATED`. The two public calls fail the same way when
//!   they carry a wrong token: whether CloudDrive2 checks a token it does
//!   not need is unknown, so the fake assumes the stricter answer.
//! - A folder tree ([`FakeServer::add_folder`], [`FakeServer::add_file`])
//!   answers `GetSubFiles` (in replies of two entries each) and
//!   `CreateFolder`. A finished upload adds its file to it.
//! - An upload task list answers `GetUploadFileList` (paged, filtered by
//!   operator and status; the text filter is ignored) and
//!   `CancelUploadFiles`. Every upload is listed while it runs; uploads that
//!   end in `Error` or `FatalError` stay listed, as CloudDrive2 keeps them.
//!   A listing can come back empty ([`FakeServer::hide_tasks`]).
//!   While any remote upload task is listed at a path, a new upload to that
//!   path ends at once in `FatalError` "Upload session not found", which is
//!   how CloudDrive2 treats a path held by an abandoned task.
//! - One upload channel at a time. A new `RemoteUploadChannel` call replaces
//!   the old channel, which ends with `ABORTED`, and the server repeats every
//!   unanswered read and hash request on the new one. Status messages sent
//!   while no channel is open are lost. A channel can be dropped
//!   ([`FakeServer::drop_channel`]) or stalled
//!   ([`FakeServer::stall_channel`]: open, but silent).
//! - Each upload follows an [`UploadPlan`] queued for its path
//!   ([`FakeServer::plan_upload`]): read and hash requests, status messages,
//!   channel drops. Answers are checked against the plan's expected content;
//!   a mismatch is recorded ([`FakeServer::problems`]) and fails the upload
//!   with `Error`. Without a plan, an upload is read in 64 KiB requests and
//!   then finishes.
//!
//! Plans and checks run inside the server, so tests drive only the client
//! under test and then assert on calls, tasks, folders and problems. Waits
//! for a state go through [`FakeServer::wait_until`], which takes a bound.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State as AxumState};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::{BufMut, Bytes, BytesMut};
use futures::Stream;
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use prost::Message;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tracing::warn;

use crate::grpc_web::{FLAG_TRAILERS, GRPC_WEB_PROTO, MAX_FRAME_LEN, encode_frame};
use crate::hash::hash_reader;
use crate::proto;
use crate::proto::remote_upload_channel_reply::Request as WireRequest;
use crate::proto::remote_upload_control_request::Control as WireControl;
use crate::{
    Client, Code, HashAlgorithm, HashProgress, HashRequest, HashType, RemoteEntry, ServerUrl,
    SystemInfo, TokenInfo, TokenPermissions, UploadControl, UploadOperator, UploadStatus,
    UploadTask,
};

#[cfg(test)]
mod tests;

/// The `authorization` value of the fake's default token.
const TOKEN_HEADER: &str = "Bearer fake-api-token";
/// The status message CloudDrive2 sends for an upload to a path that an
/// earlier task still holds.
pub const BLOCKED_UPLOAD_MESSAGE: &str = "Upload session not found";
const DEFAULT_READ_CHUNK: u64 = 64 * 1024;
/// Entries per `GetSubFiles` reply, small so that a client which stops after
/// the first reply misses entries.
const LISTING_BATCH: usize = 2;
const MAX_REQUEST_BODY: usize = MAX_FRAME_LEN + 1024;
/// `grpc-message` is percent-encoded outside printable ASCII, and `%`.
const GRPC_MESSAGE: &AsciiSet = &CONTROLS.add(b'%');

/// The RPCs the fake answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rpc {
    GetSystemInfo,
    GetApiTokenInfo,
    GetSubFiles,
    CreateFolder,
    GetUploadFileList,
    CancelUploadFiles,
    StartRemoteUpload,
    RemoteUploadChannel,
    RemoteReadData,
    RemoteHashProgress,
    RemoteUploadControl,
}

impl Rpc {
    const ALL: [Rpc; 11] = [
        Rpc::GetSystemInfo,
        Rpc::GetApiTokenInfo,
        Rpc::GetSubFiles,
        Rpc::CreateFolder,
        Rpc::GetUploadFileList,
        Rpc::CancelUploadFiles,
        Rpc::StartRemoteUpload,
        Rpc::RemoteUploadChannel,
        Rpc::RemoteReadData,
        Rpc::RemoteHashProgress,
        Rpc::RemoteUploadControl,
    ];

    /// The method name on the wire, such as `StartRemoteUpload`.
    pub fn name(self) -> &'static str {
        match self {
            Rpc::GetSystemInfo => "GetSystemInfo",
            Rpc::GetApiTokenInfo => "GetApiTokenInfo",
            Rpc::GetSubFiles => "GetSubFiles",
            Rpc::CreateFolder => "CreateFolder",
            Rpc::GetUploadFileList => "GetUploadFileList",
            Rpc::CancelUploadFiles => "CancelUploadFiles",
            Rpc::StartRemoteUpload => "StartRemoteUpload",
            Rpc::RemoteUploadChannel => "RemoteUploadChannel",
            Rpc::RemoteReadData => "RemoteReadData",
            Rpc::RemoteHashProgress => "RemoteHashProgress",
            Rpc::RemoteUploadControl => "RemoteUploadControl",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|rpc| rpc.name() == name)
    }

    fn is_public(self) -> bool {
        matches!(self, Rpc::GetSystemInfo | Rpc::GetApiTokenInfo)
    }
}

/// A call the fake received, with the request fields tests assert on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    GetSystemInfo,
    GetApiTokenInfo {
        token: String,
    },
    GetSubFiles {
        path: String,
        force_refresh: bool,
    },
    CreateFolder {
        parent: String,
        name: String,
    },
    GetUploadFileList {
        page_number: u32,
        items_per_page: u32,
        filter: String,
        operator: Option<UploadOperator>,
        status: Option<UploadStatus>,
    },
    CancelUploadFiles {
        keys: Vec<String>,
    },
    StartRemoteUpload {
        path: String,
        size: u64,
        client_can_calculate_hashes: bool,
    },
    RemoteUploadChannel {
        device_id: String,
    },
    RemoteReadData {
        upload_id: String,
        offset: u64,
        /// The length field of the message.
        length: u64,
        /// The bytes actually carried.
        data_len: u64,
        lazy_read: bool,
        is_last_chunk: bool,
    },
    RemoteHashProgress(HashProgress),
    RemoteUploadControl {
        upload_id: String,
        /// `None` for a message without a command.
        control: Option<UploadControl>,
    },
}

impl Call {
    pub fn rpc(&self) -> Rpc {
        match self {
            Call::GetSystemInfo => Rpc::GetSystemInfo,
            Call::GetApiTokenInfo { .. } => Rpc::GetApiTokenInfo,
            Call::GetSubFiles { .. } => Rpc::GetSubFiles,
            Call::CreateFolder { .. } => Rpc::CreateFolder,
            Call::GetUploadFileList { .. } => Rpc::GetUploadFileList,
            Call::CancelUploadFiles { .. } => Rpc::CancelUploadFiles,
            Call::StartRemoteUpload { .. } => Rpc::StartRemoteUpload,
            Call::RemoteUploadChannel { .. } => Rpc::RemoteUploadChannel,
            Call::RemoteReadData { .. } => Rpc::RemoteReadData,
            Call::RemoteHashProgress(_) => Rpc::RemoteHashProgress,
            Call::RemoteUploadControl { .. } => Rpc::RemoteUploadControl,
        }
    }
}

/// A point in an [`UploadPlan`] that waits until the test opens it.
#[derive(Clone, Debug)]
pub struct Gate(Arc<watch::Sender<bool>>);

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

impl Gate {
    pub fn new() -> Self {
        Self(Arc::new(watch::Sender::new(false)))
    }

    /// Lets every plan waiting at this gate, now or later, continue.
    pub fn open(&self) {
        self.0.send_replace(true);
    }

    async fn wait(&self) {
        let mut opened = self.0.subscribe();
        // The sender lives in `self`, so the wait ends only when opened.
        let _ = opened.wait_for(|open| *open).await;
    }
}

/// What the server does with one upload, step by step.
///
/// A read or hash step sends its request and waits for the answer before
/// the next step runs. A request sent while no channel is open reaches the
/// client once one opens, because every new channel gets the unanswered
/// requests again; a status message sent while no channel is open is lost.
/// When the steps run out without ending the upload, it stays as it is until
/// `RemoteUploadControl` or `CancelUploadFiles` cancels it, which sends
/// `Cancelled`.
#[derive(Clone, Debug, Default)]
pub struct UploadPlan {
    content: Option<Bytes>,
    steps: Vec<Step>,
}

#[derive(Clone, Debug)]
enum Step {
    Read {
        offset: u64,
        length: u64,
    },
    ReadAll {
        chunk: u64,
        window: usize,
    },
    Hash {
        hash_type: HashType,
        block_size: Option<u32>,
    },
    Status {
        status: UploadStatus,
        message: String,
    },
    Finish {
        notify: bool,
    },
    Fail {
        status: UploadStatus,
        message: String,
    },
    Skip,
    Vanish,
    DropChannel,
    StallChannel,
    Wait(Gate),
}

impl UploadPlan {
    pub fn new() -> Self {
        Self::default()
    }

    /// The file the client is expected to upload. `StartRemoteUpload` must
    /// declare its size, read answers must carry its bytes, and final hashes
    /// must match it.
    pub fn content(mut self, content: impl Into<Bytes>) -> Self {
        self.content = Some(content.into());
        self
    }

    /// Asks for `length` bytes at `offset` and waits until they have all
    /// arrived, in one answer or several consecutive ones. A range past the
    /// end of the file expects only the bytes up to the end.
    pub fn read(mut self, offset: u64, length: u64) -> Self {
        self.steps.push(Step::Read { offset, length });
        self
    }

    /// Asks for the whole file in requests of `chunk` bytes, one at a time.
    pub fn read_all(self, chunk: u64) -> Self {
        self.read_all_parallel(chunk, 1)
    }

    /// Asks for the whole file in requests of `chunk` bytes, keeping up to
    /// `window` requests unanswered at once.
    pub fn read_all_parallel(mut self, chunk: u64, window: usize) -> Self {
        self.steps.push(Step::ReadAll {
            chunk: chunk.max(1),
            window: window.max(1),
        });
        self
    }

    /// Asks for a hash and waits for its final progress message: one with a
    /// value for MD5, SHA-1 and `PikPakSha1`, any message for other types.
    /// Asking again for a hash already answered expects the answer again.
    pub fn hash(mut self, hash_type: HashType, block_size: Option<u32>) -> Self {
        self.steps.push(Step::Hash {
            hash_type,
            block_size,
        });
        self
    }

    /// Sends a status message and lists the task with that status, without
    /// touching the folder tree. A terminal status ends the upload here;
    /// prefer [`finish`](Self::finish), [`fail`](Self::fail) and
    /// [`skip`](Self::skip), which also update the task list and folders.
    pub fn status(mut self, status: UploadStatus, message: &str) -> Self {
        self.steps.push(Step::Status {
            status,
            message: message.to_owned(),
        });
        self
    }

    /// The upload succeeds: the task leaves the list, the file appears in
    /// its folder, and `Finish` is sent.
    pub fn finish(mut self) -> Self {
        self.steps.push(Step::Finish { notify: true });
        self
    }

    /// Like [`finish`](Self::finish), but the `Finish` message is never
    /// sent, as when CloudDrive2's status is lost with a channel.
    pub fn finish_silently(mut self) -> Self {
        self.steps.push(Step::Finish { notify: false });
        self
    }

    /// The upload fails with `status` (`Error` or `FatalError`) and
    /// `message`; the task stays listed with that status.
    pub fn fail(mut self, status: UploadStatus, message: &str) -> Self {
        self.steps.push(Step::Fail {
            status,
            message: message.to_owned(),
        });
        self
    }

    /// The upload ends `Skipped`: the task leaves the list, the folder tree
    /// does not change.
    pub fn skip(mut self) -> Self {
        self.steps.push(Step::Skip);
        self
    }

    /// The upload ends without a trace: the task leaves the list, no file
    /// appears and no status is sent.
    pub fn vanish(mut self) -> Self {
        self.steps.push(Step::Vanish);
        self
    }

    /// Breaks the open channel's connection, as a network failure would.
    pub fn drop_channel(mut self) -> Self {
        self.steps.push(Step::DropChannel);
        self
    }

    /// Stalls the open channel: it stays open but delivers nothing more,
    /// as a dead connection that was never closed would.
    pub fn stall_channel(mut self) -> Self {
        self.steps.push(Step::StallChannel);
        self
    }

    /// Waits until `gate` is opened.
    pub fn wait(mut self, gate: &Gate) -> Self {
        self.steps.push(Step::Wait(gate.clone()));
        self
    }
}

/// An upload the fake has seen, as [`FakeServer::uploads`] reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeUpload {
    pub upload_id: String,
    pub path: String,
    pub size: u64,
    /// The latest status the server gave the upload, whether or not a
    /// message reached the client.
    pub status: UploadStatus,
    /// No more requests or status changes will come for it.
    pub ended: bool,
}

/// A scripted CloudDrive2 server on `127.0.0.1`. Dropping it stops the
/// server and every plan it runs.
pub struct FakeServer {
    shared: Arc<Shared>,
    addr: SocketAddr,
    server: JoinHandle<()>,
}

impl std::fmt::Debug for FakeServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeServer")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.server.abort();
        let runners = self.shared.update(|state| {
            state.break_channel();
            std::mem::take(&mut state.runners)
        });
        for runner in runners {
            runner.abort();
        }
    }
}

impl FakeServer {
    /// The API token the server accepts until [`set_token`](Self::set_token).
    pub const TOKEN: &'static str = TOKEN_HEADER.split_at("Bearer ".len()).1;

    /// Starts a server with no folders, no tasks and no plans. Must run
    /// inside a Tokio runtime.
    pub async fn start() -> io::Result<Self> {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared::new());
        let app = Router::new()
            .fallback(handle)
            .with_state(Arc::clone(&shared));
        let server = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, app).await {
                warn!(%error, "fake CloudDrive2 server stopped");
            }
        });
        Ok(Self {
            shared,
            addr,
            server,
        })
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn server_url(&self) -> ServerUrl {
        ServerUrl::from_normalized(self.url())
    }

    /// A client for this server with [`FakeServer::TOKEN`] and a new HTTP
    /// client.
    pub fn client(&self) -> Client {
        let mut authorization = HeaderValue::from_static(TOKEN_HEADER);
        authorization.set_sensitive(true);
        Client::with_authorization(reqwest::Client::new(), self.server_url(), authorization)
    }

    /// Changes the token the server accepts.
    pub fn set_token(&self, token: &str) {
        self.shared.update(|state| state.token = token.to_owned());
    }

    /// Changes the `GetSystemInfo` answer.
    pub fn set_system_info(&self, info: SystemInfo) {
        self.shared.update(|state| state.system_info = info);
    }

    /// Changes the `GetApiTokenInfo` answer for the accepted token. `None`
    /// makes the server treat the token as unknown (`NOT_FOUND`), as it does
    /// for a value that is not one of its API tokens.
    pub fn set_token_info(&self, info: Option<TokenInfo>) {
        self.shared.update(|state| state.token_info = info);
    }

    /// Adds a folder, and its missing parents, to the folder tree. A
    /// top-level folder stands for a mounted drive.
    pub fn add_folder(&self, path: &str) {
        self.shared.update(|state| state.add_entry(path, None));
    }

    /// Adds a file of `size` bytes, and its missing parent folders.
    pub fn add_file(&self, path: &str, size: u64) {
        self.shared
            .update(|state| state.add_entry(path, Some(size)));
    }

    /// Marks an entry read-only, as CloudDrive2 marks a drive that accepts
    /// no writes. Folders inside a read-only folder refuse new folders too.
    pub fn set_read_only(&self, path: &str, read_only: bool) {
        self.shared.update(|state| {
            if let Some(entry) = state.entries.get_mut(&normalize(path)) {
                entry.read_only = read_only;
            }
        });
    }

    pub fn remove_entry(&self, path: &str) {
        self.shared
            .update(|state| state.entries.remove(&normalize(path)));
    }

    /// The entry at `path`, as a listing would report it.
    pub fn entry(&self, path: &str) -> Option<RemoteEntry> {
        let path = normalize(path);
        let state = self.shared.lock();
        state.entries.get(&path).map(|entry| entry.to_remote(&path))
    }

    /// Lists a task with no upload behind it, such as one left by an
    /// earlier run. A remote upload task blocks new uploads to its path
    /// until it is cancelled.
    pub fn add_task(&self, task: UploadTask) {
        self.shared.update(|state| state.tasks.push(task));
    }

    /// The task list, in order.
    pub fn tasks(&self) -> Vec<UploadTask> {
        self.shared.lock().tasks.clone()
    }

    /// Queues `plan` for the next upload to `path`. Plans for one path run in
    /// the order queued, one per `StartRemoteUpload` that is not blocked.
    pub fn plan_upload(&self, path: &str, plan: UploadPlan) {
        self.shared.update(|state| {
            state
                .plans
                .entry(normalize(path))
                .or_default()
                .push_back(plan);
        });
    }

    /// Makes every call to `rpc` fail with `code` and `message` until
    /// [`clear_failure`](Self::clear_failure). The call is still recorded.
    pub fn fail(&self, rpc: Rpc, code: Code, message: &str) {
        self.set_failure(rpc, code, message, None, false);
    }

    /// Makes the next `times` calls to `rpc` fail.
    pub fn fail_times(&self, rpc: Rpc, code: Code, message: &str, times: u32) {
        if times > 0 {
            self.set_failure(rpc, code, message, Some(times), false);
        }
    }

    /// Makes the next `times` calls to `rpc` take effect and then answer
    /// with `code` and `message`, as when a reply is lost after the server
    /// acted on the call.
    pub fn fail_replies(&self, rpc: Rpc, code: Code, message: &str, times: u32) {
        if times > 0 {
            self.set_failure(rpc, code, message, Some(times), true);
        }
    }

    pub fn clear_failure(&self, rpc: Rpc) {
        self.shared.update(|state| state.failures.remove(&rpc));
    }

    fn set_failure(
        &self,
        rpc: Rpc,
        code: Code,
        message: &str,
        remaining: Option<u32>,
        after_handling: bool,
    ) {
        self.shared.update(|state| {
            state.failures.insert(
                rpc,
                Failure {
                    code,
                    message: message.to_owned(),
                    remaining,
                    after_handling,
                },
            )
        });
    }

    /// Makes every call to `rpc` wait `delay` before the server records and
    /// handles it, as a slow network or a busy server would.
    pub fn delay(&self, rpc: Rpc, delay: Duration) {
        self.shared.update(|state| state.delays.insert(rpc, delay));
    }

    /// Makes the next `times` task listings answer with no tasks, as a
    /// server whose list briefly misses its entries would.
    pub fn hide_tasks(&self, times: u32) {
        self.shared.update(|state| state.hidden_listings = times);
    }

    /// Breaks the open channel's connection now.
    pub fn drop_channel(&self) {
        self.shared.update(State::break_channel);
    }

    /// Stalls the open channel now: it stays open but delivers nothing more
    /// until a new channel replaces it.
    pub fn stall_channel(&self) {
        self.shared.update(State::stall_channel);
    }

    /// Whether a channel is open. A client that goes away is noticed when
    /// the server next writes to its channel or reads its closed connection.
    pub fn channel_open(&self) -> bool {
        self.shared.lock().channel.is_some()
    }

    /// Every call received, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.shared.lock().calls.clone()
    }

    /// The calls received for `rpc`, in order.
    pub fn calls_to(&self, rpc: Rpc) -> Vec<Call> {
        self.shared
            .lock()
            .calls
            .iter()
            .filter(|call| call.rpc() == rpc)
            .cloned()
            .collect()
    }

    /// Every upload started, in order, including blocked ones.
    pub fn uploads(&self) -> Vec<FakeUpload> {
        self.shared
            .lock()
            .uploads
            .iter()
            .map(|upload| FakeUpload {
                upload_id: upload.id.clone(),
                path: upload.path.clone(),
                size: upload.size,
                status: upload.status,
                ended: upload.ended,
            })
            .collect()
    }

    /// Protocol violations the fake detected: answers that do not match a
    /// request or the expected content, unexpected sizes. Empty for a client
    /// that followed the protocol.
    pub fn problems(&self) -> Vec<String> {
        self.shared.lock().problems.clone()
    }

    /// Waits until `condition` holds, checking it after every change to the
    /// server's state, for at most `timeout`. Returns whether it held.
    pub async fn wait_until(
        &self,
        timeout: Duration,
        mut condition: impl FnMut(&Self) -> bool,
    ) -> bool {
        let mut changes = self.shared.changes.subscribe();
        let wait = async {
            loop {
                changes.borrow_and_update();
                if condition(self) {
                    return;
                }
                if changes.changed().await.is_err() {
                    return;
                }
            }
        };
        tokio::time::timeout(timeout, wait).await.is_ok() || condition(self)
    }
}

struct Shared {
    state: Mutex<State>,
    /// Bumped after every change, for waits on the state.
    changes: watch::Sender<u64>,
}

impl Shared {
    fn new() -> Self {
        Self {
            state: Mutex::new(State::new()),
            changes: watch::Sender::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock leaves the state usable for the
        // assertions that follow.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update<R>(&self, change: impl FnOnce(&mut State) -> R) -> R {
        let result = change(&mut self.lock());
        self.changes
            .send_modify(|version| *version = version.wrapping_add(1));
        result
    }

    async fn wait_for(&self, mut ready: impl FnMut(&State) -> bool) {
        let mut changes = self.changes.subscribe();
        loop {
            changes.borrow_and_update();
            if ready(&self.lock()) {
                return;
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }
}

struct State {
    token: String,
    system_info: SystemInfo,
    token_info: Option<TokenInfo>,
    entries: BTreeMap<String, Entry>,
    tasks: Vec<UploadTask>,
    plans: HashMap<String, VecDeque<UploadPlan>>,
    uploads: Vec<Upload>,
    failures: HashMap<Rpc, Failure>,
    delays: HashMap<Rpc, Duration>,
    /// Task listings still to answer with no tasks.
    hidden_listings: u32,
    calls: Vec<Call>,
    problems: Vec<String>,
    channel: Option<Channel>,
    runners: Vec<JoinHandle<()>>,
    next_id: u64,
}

struct Entry {
    id: String,
    /// `None` for a folder.
    file_size: Option<u64>,
    read_only: bool,
}

impl Entry {
    fn to_remote(&self, path: &str) -> RemoteEntry {
        RemoteEntry {
            id: self.id.clone(),
            name: file_name(path).to_owned(),
            full_path: path.to_owned(),
            size: self.file_size.unwrap_or(0),
            is_directory: self.file_size.is_none(),
            read_only: self.read_only,
        }
    }
}

struct Failure {
    code: Code,
    message: String,
    remaining: Option<u32>,
    /// The call is handled first, and only its reply is replaced.
    after_handling: bool,
}

struct Channel {
    id: u64,
    sender: mpsc::UnboundedSender<ChannelOut>,
    /// Messages are dropped instead of sent.
    stalled: bool,
}

enum ChannelOut {
    Frame(Bytes),
    /// The trailer frame that ends the channel.
    Close(Bytes),
    /// Abort the connection.
    Break,
}

struct Upload {
    id: String,
    path: String,
    size: u64,
    content: Option<Bytes>,
    status: UploadStatus,
    ended: bool,
    /// Read and hash requests sent and not yet answered, oldest first.
    pending: Vec<Pending>,
    /// `(offset, length)` of every read answer accepted.
    answered: Vec<(u64, u64)>,
}

struct Pending {
    id: u64,
    request: PendingRequest,
}

enum PendingRequest {
    Read {
        offset: u64,
        length: u64,
        received: u64,
    },
    Hash {
        hash_type: HashType,
        block_size: Option<u32>,
    },
}

/// What happens to the task and the folder tree when an upload ends.
struct Ending {
    status: UploadStatus,
    message: String,
    keep_task: bool,
    add_file: bool,
    notify: bool,
}

impl State {
    fn new() -> Self {
        Self {
            token: FakeServer::TOKEN.to_owned(),
            system_info: SystemInfo {
                is_login: true,
                user_name: "fake***@example.com".to_owned(),
                system_ready: true,
                system_message: None,
                has_error: false,
            },
            token_info: Some(TokenInfo {
                friendly_name: "fake token".to_owned(),
                root_dir: "/".to_owned(),
                expires_in: None,
                permissions: Some(TokenPermissions {
                    allow_list: true,
                    allow_create_folder: true,
                    allow_write: true,
                    allow_get_transfer_tasks: true,
                    allow_modify_transfer_tasks: true,
                    allow_push_message: true,
                }),
            }),
            entries: BTreeMap::new(),
            tasks: Vec::new(),
            plans: HashMap::new(),
            uploads: Vec::new(),
            failures: HashMap::new(),
            delays: HashMap::new(),
            hidden_listings: 0,
            calls: Vec::new(),
            problems: Vec::new(),
            channel: None,
            runners: Vec::new(),
            next_id: 0,
        }
    }

    fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn add_entry(&mut self, path: &str, file_size: Option<u64>) {
        let path = normalize(path);
        let mut parent = parent(&path);
        while parent != "/" {
            if !self.entries.contains_key(parent) {
                let id = format!("entry-{}", self.next_id());
                self.entries.insert(
                    parent.to_owned(),
                    Entry {
                        id,
                        file_size: None,
                        read_only: false,
                    },
                );
            }
            parent = self::parent(parent);
        }
        let id = format!("entry-{}", self.next_id());
        self.entries.insert(
            path,
            Entry {
                id,
                file_size,
                read_only: false,
            },
        );
    }

    fn is_folder(&self, path: &str) -> bool {
        path == "/"
            || self
                .entries
                .get(path)
                .is_some_and(|entry| entry.file_size.is_none())
    }

    /// The failure an RPC answers with before it is handled, if any.
    fn refusal(&mut self, rpc: Rpc, authorization: Option<&str>) -> Option<(Code, String)> {
        let expected = format!("Bearer {}", self.token);
        let accepted = match authorization {
            Some(authorization) => authorization == expected,
            None => rpc.is_public(),
        };
        if !accepted {
            return Some((Code::Unauthenticated, "invalid or missing token".to_owned()));
        }
        self.take_failure(rpc, false)
    }

    /// The configured failure of `rpc` of the given kind, counted as used.
    fn take_failure(&mut self, rpc: Rpc, after_handling: bool) -> Option<(Code, String)> {
        let failure = self
            .failures
            .get_mut(&rpc)
            .filter(|failure| failure.after_handling == after_handling)?;
        let refusal = (failure.code, failure.message.clone());
        if let Some(remaining) = &mut failure.remaining {
            *remaining -= 1;
            if *remaining == 0 {
                self.failures.remove(&rpc);
            }
        }
        Some(refusal)
    }

    /// The error that replaces `answer`, set by [`FakeServer::fail_replies`].
    /// Refusals are not replaced, so a call that did not take effect does
    /// not use one up.
    fn lost_reply(&mut self, rpc: Rpc, answer: &Answer) -> Option<(Code, String)> {
        if matches!(answer, Answer::Error(..)) {
            return None;
        }
        self.take_failure(rpc, true)
    }

    fn problem(&mut self, problem: String) {
        warn!(%problem, "fake CloudDrive2 detected a protocol problem");
        self.problems.push(problem);
    }

    fn upload_mut(&mut self, upload_id: &str) -> Option<&mut Upload> {
        self.uploads
            .iter_mut()
            .find(|upload| upload.id == upload_id)
    }

    fn upload_ended(&self, upload_id: &str) -> bool {
        self.uploads
            .iter()
            .find(|upload| upload.id == upload_id)
            .is_none_or(|upload| upload.ended)
    }

    /// Whether request `request_id` of the upload no longer waits for an
    /// answer, including because the upload ended.
    fn settled(&self, upload_id: &str, request_id: u64) -> bool {
        self.uploads
            .iter()
            .find(|upload| upload.id == upload_id)
            .is_none_or(|upload| {
                upload.ended
                    || upload
                        .pending
                        .iter()
                        .all(|pending| pending.id != request_id)
            })
    }

    fn send(&mut self, reply: &proto::RemoteUploadChannelReply) {
        let Some(channel) = self.channel.as_ref().filter(|channel| !channel.stalled) else {
            return;
        };
        let Ok(frame) = encode_frame(reply) else {
            return;
        };
        if channel
            .sender
            .send(ChannelOut::Frame(Bytes::from(frame)))
            .is_err()
        {
            self.channel = None;
        }
    }

    fn stall_channel(&mut self) {
        if let Some(channel) = &mut self.channel {
            channel.stalled = true;
        }
    }

    fn break_channel(&mut self) {
        if let Some(channel) = self.channel.take() {
            // The body may already be gone with its connection.
            let _ = channel.sender.send(ChannelOut::Break);
        }
    }

    /// Sends a read or hash request for the upload and returns its id.
    fn request(&mut self, upload_id: &str, request: PendingRequest) -> u64 {
        let id = self.next_id();
        let Some(upload) = self.upload_mut(upload_id) else {
            return id;
        };
        if upload.ended {
            return id;
        }
        if matches!(request, PendingRequest::Hash { .. }) {
            upload.status = UploadStatus::Preprocessing;
        }
        let message = pending_message(upload_id, &request);
        upload.pending.push(Pending { id, request });
        let status = upload.status;
        self.set_task_status(upload_id, status, "");
        self.send(&message);
        id
    }

    fn set_task_status(&mut self, upload_id: &str, status: UploadStatus, message: &str) {
        let key = task_key(upload_id);
        if let Some(task) = self.tasks.iter_mut().find(|task| task.key == key) {
            task.status = status;
            task.error_message = message.to_owned();
        }
    }

    fn notify_status(&mut self, upload_id: &str, status: UploadStatus, message: &str) {
        self.send(&proto::RemoteUploadChannelReply {
            upload_id: upload_id.to_owned(),
            request: Some(WireRequest::StatusChanged(
                proto::RemoteUploadStatusChanged {
                    status: status.wire(),
                    error_message: message.to_owned(),
                },
            )),
        });
    }

    fn end(&mut self, upload_id: &str, ending: Ending) {
        let Some(upload) = self.upload_mut(upload_id) else {
            return;
        };
        if upload.ended {
            return;
        }
        upload.ended = true;
        upload.status = ending.status;
        upload.pending.clear();
        let (path, size) = (upload.path.clone(), upload.size);
        if ending.keep_task {
            self.set_task_status(upload_id, ending.status, &ending.message);
        } else {
            let key = task_key(upload_id);
            self.tasks.retain(|task| task.key != key);
        }
        if ending.add_file {
            self.add_entry(&path, Some(size));
        }
        if ending.notify {
            self.notify_status(upload_id, ending.status, &ending.message);
        }
    }

    fn cancel(&mut self, upload_id: &str) {
        self.end(
            upload_id,
            Ending {
                status: UploadStatus::Cancelled,
                message: String::new(),
                keep_task: false,
                add_file: false,
                notify: true,
            },
        );
    }

    /// Records a protocol violation and fails the upload with `Error`.
    fn reject(&mut self, upload_id: &str, problem: String) {
        self.problem(format!("{upload_id}: {problem}"));
        self.end(
            upload_id,
            Ending {
                status: UploadStatus::Error,
                message: format!("fake server: {problem}"),
                keep_task: true,
                add_file: false,
                notify: true,
            },
        );
    }

    fn get_sub_files(&mut self, request: proto::ListSubFileRequest) -> Answer {
        let path = normalize(&request.path);
        if !self.is_folder(&path) {
            return Answer::Error(Code::NotFound, format!("{path} is not a folder"));
        }
        let files: Vec<proto::CloudDriveFile> = self
            .entries
            .iter()
            .filter(|(entry_path, _)| entry_path.as_str() != "/" && parent(entry_path) == path)
            .map(|(entry_path, entry)| wire_file(&entry.to_remote(entry_path)))
            .collect();
        Answer::Stream(
            files
                .chunks(LISTING_BATCH)
                .map(|batch| {
                    message_bytes(&proto::SubFilesReply {
                        sub_files: batch.to_vec(),
                    })
                })
                .collect(),
        )
    }

    fn create_folder(&mut self, request: proto::CreateFolderRequest) -> Answer {
        let parent = normalize(&request.parent_path);
        let name = request.folder_name;
        if name.is_empty() || name.contains('/') {
            return Answer::Error(
                Code::InvalidArgument,
                format!("invalid folder name {name:?}"),
            );
        }
        if !self.is_folder(&parent) {
            return Answer::Error(Code::NotFound, format!("{parent} is not a folder"));
        }
        let path = join(&parent, &name);
        let refusal = if parent == "/" {
            Some("cannot create a folder in the root".to_owned())
        } else if self
            .entries
            .get(&parent)
            .is_some_and(|entry| entry.read_only)
        {
            Some(format!("{parent} is read-only"))
        } else if self.entries.contains_key(&path) {
            Some(format!("{path} already exists"))
        } else {
            None
        };
        let reply = match refusal {
            Some(message) => proto::CreateFolderResult {
                folder_created: None,
                result: Some(proto::FileOperationResult {
                    success: false,
                    error_message: message,
                    result_file_paths: Vec::new(),
                }),
            },
            None => {
                self.add_entry(&path, None);
                let created = self
                    .entries
                    .get(&path)
                    .map(|entry| wire_file(&entry.to_remote(&path)));
                proto::CreateFolderResult {
                    folder_created: created,
                    result: Some(proto::FileOperationResult {
                        success: true,
                        error_message: String::new(),
                        result_file_paths: vec![path],
                    }),
                }
            }
        };
        Answer::unary(&reply)
    }

    fn get_upload_file_list(&mut self, request: proto::GetUploadFileListRequest) -> Answer {
        if request.items_per_page == 0 {
            return Answer::Error(
                Code::InvalidArgument,
                "itemsPerPage must be positive".to_owned(),
            );
        }
        let hidden = self.hidden_listings > 0;
        self.hidden_listings = self.hidden_listings.saturating_sub(1);
        let matching: Vec<&UploadTask> = self
            .tasks
            .iter()
            .filter(|_| !hidden)
            .filter(|task| {
                request
                    .operator_type_filter
                    .is_none_or(|operator| task.operator.wire() == operator)
            })
            .filter(|task| {
                request
                    .status_filter
                    .is_none_or(|status| task.status.wire() == status)
            })
            .collect();
        let start =
            usize::try_from(u64::from(request.page_number) * u64::from(request.items_per_page))
                .unwrap_or(usize::MAX);
        let page = matching
            .iter()
            .skip(start)
            .take(request.items_per_page as usize)
            .map(|task| wire_task(task))
            .collect();
        Answer::unary(&proto::GetUploadFileListResult {
            total_count: u32::try_from(self.tasks.len()).unwrap_or(u32::MAX),
            upload_files: page,
            global_bytes_per_second: 0.0,
            total_bytes: 0,
            finished_bytes: 0,
            total_count_filtered: u32::try_from(matching.len()).unwrap_or(u32::MAX),
        })
    }

    fn cancel_upload_files(&mut self, request: proto::MultpleUploadFileKeyRequest) -> Answer {
        for key in &request.keys {
            let upload_id = self
                .uploads
                .iter()
                .find(|upload| task_key(&upload.id) == *key)
                .map(|upload| upload.id.clone());
            if let Some(upload_id) = upload_id {
                self.cancel(&upload_id);
            }
            self.tasks.retain(|task| task.key != *key);
        }
        Answer::unary(&())
    }

    /// Registers the upload and returns the plan steps to run for it.
    fn start_remote_upload(
        &mut self,
        request: proto::StartRemoteUploadRequest,
    ) -> (Answer, String, Vec<Step>) {
        let path = normalize(&request.file_path);
        let upload_id = format!("upload-{}", self.next_id());
        let blocked = self.tasks.iter().any(|task| {
            task.operator == UploadOperator::RemoteUpload && normalize(&task.dest_path) == path
        });
        let (content, steps) = if blocked {
            let steps = vec![Step::Fail {
                status: UploadStatus::FatalError,
                message: BLOCKED_UPLOAD_MESSAGE.to_owned(),
            }];
            (None, steps)
        } else {
            let plan = self
                .plans
                .get_mut(&path)
                .and_then(VecDeque::pop_front)
                .unwrap_or_else(|| UploadPlan::new().read_all(DEFAULT_READ_CHUNK).finish());
            (plan.content, plan.steps)
        };
        if let Some(content) = &content
            && content.len() as u64 != request.file_size
        {
            self.problem(format!(
                "{upload_id}: StartRemoteUpload declared {} bytes for {path}, the expected content has {}",
                request.file_size,
                content.len()
            ));
        }
        self.tasks.push(UploadTask {
            key: task_key(&upload_id),
            dest_path: path.clone(),
            size: request.file_size,
            transferred_bytes: 0,
            status: UploadStatus::WaitforPreprocessing,
            error_message: String::new(),
            operator: UploadOperator::RemoteUpload,
        });
        self.uploads.push(Upload {
            id: upload_id.clone(),
            path,
            size: request.file_size,
            content,
            status: UploadStatus::WaitforPreprocessing,
            ended: false,
            pending: Vec::new(),
            answered: Vec::new(),
        });
        let answer = Answer::unary(&proto::RemoteUploadStarted {
            upload_id: upload_id.clone(),
        });
        (answer, upload_id, steps)
    }

    fn open_channel(&mut self, shared: &Arc<Shared>) -> Answer {
        if let Some(old) = self.channel.take() {
            // The old body may already be gone with its connection.
            let _ = old.sender.send(ChannelOut::Close(trailer_frame(
                Some(Code::Aborted),
                "channel replaced",
            )));
        }
        let (sender, receiver) = mpsc::unbounded_channel();
        let id = self.next_id();
        self.channel = Some(Channel {
            id,
            sender,
            stalled: false,
        });
        let replay: Vec<proto::RemoteUploadChannelReply> = self
            .uploads
            .iter()
            .filter(|upload| !upload.ended)
            .flat_map(|upload| {
                upload
                    .pending
                    .iter()
                    .map(|pending| pending_message(&upload.id, &pending.request))
            })
            .collect();
        for message in &replay {
            self.send(message);
        }
        Answer::Channel(ChannelBody {
            receiver,
            shared: Arc::clone(shared),
            id,
            done: false,
        })
    }

    fn remote_read_data(&mut self, request: proto::RemoteReadDataUpload) -> Answer {
        let upload_id = request.upload_id.as_str();
        let Some(upload) = self.uploads.iter().find(|upload| upload.id == upload_id) else {
            return Answer::Error(Code::NotFound, BLOCKED_UPLOAD_MESSAGE.to_owned());
        };
        if upload.ended {
            return read_reply(false, "the upload has ended", 0, request.is_last_chunk);
        }
        let len = request.data.len() as u64;
        let end = request.offset + len;
        let target = upload
            .pending
            .iter()
            .enumerate()
            .find_map(|(index, pending)| match pending.request {
                PendingRequest::Read {
                    offset,
                    length,
                    received,
                } if offset + received == request.offset => Some((index, offset, length)),
                _ => None,
            });
        let matches_content = upload.content.as_ref().is_none_or(|content| {
            content.get(request.offset as usize..end as usize) == Some(&request.data[..])
        });
        // A request repeated on a new channel while its answer was on the
        // way gets answered twice; the repeat is harmless.
        if target.is_none() && matches_content && upload.answered.contains(&(request.offset, len)) {
            return read_reply(true, "", len, request.is_last_chunk);
        }
        let problem = match target {
            None => Some(format!(
                "read data at offset {} ({len} bytes) answers no open read request",
                request.offset
            )),
            Some((_, offset, length)) => {
                let wanted_end = (offset + length).min(upload.size);
                if request.length != len {
                    Some(format!(
                        "read data at offset {} declares {} bytes and carries {len}",
                        request.offset, request.length
                    ))
                } else if end > wanted_end {
                    Some(format!(
                        "read data at offset {} runs to {end}, past the requested end {wanted_end}",
                        request.offset
                    ))
                } else if request.is_last_chunk != (end >= upload.size) {
                    Some(format!(
                        "read data at offset {} ending at {end} of {} has is_last_chunk = {}",
                        request.offset, upload.size, request.is_last_chunk
                    ))
                } else if !matches_content {
                    Some(format!(
                        "read data at offset {} ({len} bytes) differs from the expected content",
                        request.offset
                    ))
                } else {
                    None
                }
            }
        };
        if let Some(problem) = problem {
            self.reject(upload_id, problem.clone());
            return read_reply(false, &problem, 0, request.is_last_chunk);
        }
        let Some(upload) = self.upload_mut(upload_id) else {
            return Answer::Error(Code::NotFound, BLOCKED_UPLOAD_MESSAGE.to_owned());
        };
        if let Some((index, ..)) = target
            && let PendingRequest::Read {
                offset,
                length,
                received,
            } = &mut upload.pending[index].request
        {
            *received += len;
            if *offset + *received >= (*offset + *length).min(upload.size) {
                upload.pending.remove(index);
            }
        }
        upload.answered.push((request.offset, len));
        upload.status = UploadStatus::Transfer;
        let key = task_key(upload_id);
        if let Some(task) = self.tasks.iter_mut().find(|task| task.key == key) {
            task.status = UploadStatus::Transfer;
            task.transferred_bytes += len;
        }
        read_reply(true, "", len, request.is_last_chunk)
    }

    fn remote_hash_progress(&mut self, request: proto::RemoteHashProgressUpload) -> Answer {
        let upload_id = request.upload_id.as_str();
        let Some(upload) = self.uploads.iter().find(|upload| upload.id == upload_id) else {
            return Answer::Error(Code::NotFound, BLOCKED_UPLOAD_MESSAGE.to_owned());
        };
        let hash_type = HashType::from_wire(u32::try_from(request.hash_type).unwrap_or(0));
        let value = request
            .hash_value
            .as_deref()
            .filter(|value| !value.is_empty());
        let computable = !matches!(hash_type, HashType::Other(_));
        let mut problems = Vec::new();
        if request.total_bytes != upload.size {
            problems.push(format!(
                "hash progress for {hash_type:?} reports {} total bytes, the upload has {}",
                request.total_bytes, upload.size
            ));
        }
        if request.bytes_hashed > request.total_bytes {
            problems.push(format!(
                "hash progress for {hash_type:?} reports {} of {} bytes",
                request.bytes_hashed, request.total_bytes
            ));
        }
        let target = upload.pending.iter().position(|pending| {
            matches!(pending.request, PendingRequest::Hash { hash_type: wanted, .. } if wanted == hash_type)
        });
        let finished = target.filter(|_| value.is_some() || !computable);
        if let (Some(index), Some(value)) = (finished, value)
            && let PendingRequest::Hash { block_size, .. } = upload.pending[index].request
            && let Some(content) = &upload.content
        {
            let request_kind = HashRequest {
                hash_type,
                block_size,
            };
            let expected = HashAlgorithm::for_request(&request_kind, upload.size)
                .and_then(|algorithm| hash_reader(&content[..], algorithm, |_| {}, || false).ok())
                .flatten();
            if let Some(expected) = expected {
                if value != expected.value {
                    problems.push(format!(
                        "{hash_type:?} hash {value} differs from the expected {}",
                        expected.value
                    ));
                }
                if request.block_hashes != expected.block_hashes {
                    problems.push(format!(
                        "{hash_type:?} block hashes {:?} differ from the expected {:?}",
                        request.block_hashes, expected.block_hashes
                    ));
                }
                if request.bytes_hashed != upload.size {
                    problems.push(format!(
                        "the final {hash_type:?} progress reports {} of {} bytes",
                        request.bytes_hashed, upload.size
                    ));
                }
            }
        }
        if !problems.is_empty() {
            self.reject(upload_id, problems.join("; "));
            return Answer::unary(&proto::RemoteHashProgressReply {});
        }
        if let Some(index) = finished
            && let Some(upload) = self.upload_mut(upload_id)
        {
            upload.pending.remove(index);
        }
        Answer::unary(&proto::RemoteHashProgressReply {})
    }

    fn remote_upload_control(&mut self, request: proto::RemoteUploadControlRequest) -> Answer {
        let upload_id = request.upload_id.as_str();
        let Some(upload) = self.uploads.iter().find(|upload| upload.id == upload_id) else {
            return Answer::Error(Code::NotFound, BLOCKED_UPLOAD_MESSAGE.to_owned());
        };
        let ended = upload.ended;
        match request.control {
            None => return Answer::Error(Code::InvalidArgument, "no control command".to_owned()),
            Some(WireControl::Cancel(_)) => self.cancel(upload_id),
            Some(WireControl::Pause(_)) if !ended => {
                self.set_task_status(upload_id, UploadStatus::Pause, "");
                self.notify_status(upload_id, UploadStatus::Pause, "");
            }
            Some(WireControl::Resume(_)) if !ended => {
                self.set_task_status(upload_id, UploadStatus::Transfer, "");
                self.notify_status(upload_id, UploadStatus::Transfer, "");
            }
            Some(_) => {}
        }
        Answer::unary(&())
    }
}

/// How the server answers a call.
enum Answer {
    /// One message, then an `OK` trailer.
    Unary(Bytes),
    /// Several messages, then an `OK` trailer.
    Stream(Vec<Bytes>),
    Channel(ChannelBody),
    /// A trailers-only error.
    Error(Code, String),
}

impl Answer {
    fn unary(message: &impl Message) -> Self {
        Answer::Unary(message_bytes(message))
    }

    fn into_response(self) -> Response {
        match self {
            Answer::Unary(frame) => grpc_body(Body::from(with_ok_trailer([frame]))),
            Answer::Stream(frames) => grpc_body(Body::from(with_ok_trailer(frames))),
            Answer::Channel(body) => grpc_body(Body::from_stream(body)),
            Answer::Error(code, message) => error_response(code, &message),
        }
    }
}

/// Response body of the channel: frames from the server state until the
/// channel is replaced or broken.
struct ChannelBody {
    receiver: mpsc::UnboundedReceiver<ChannelOut>,
    shared: Arc<Shared>,
    id: u64,
    done: bool,
}

impl Stream for ChannelBody {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.done {
            return Poll::Ready(None);
        }
        match self.receiver.poll_recv(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(ChannelOut::Frame(frame))) => Poll::Ready(Some(Ok(frame))),
            Poll::Ready(Some(ChannelOut::Close(trailer))) => {
                self.done = true;
                Poll::Ready(Some(Ok(trailer)))
            }
            Poll::Ready(Some(ChannelOut::Break)) => {
                self.done = true;
                Poll::Ready(Some(Err(io::Error::other(
                    "fake server dropped the channel",
                ))))
            }
            Poll::Ready(None) => {
                self.done = true;
                Poll::Ready(None)
            }
        }
    }
}

impl Drop for ChannelBody {
    fn drop(&mut self) {
        let id = self.id;
        self.shared.update(|state| {
            if state
                .channel
                .as_ref()
                .is_some_and(|channel| channel.id == id)
            {
                state.channel = None;
            }
        });
    }
}

async fn handle(AxumState(shared): AxumState<Arc<Shared>>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    let rpc = path
        .rsplit_once('/')
        .filter(|(service, _)| service.ends_with("clouddrive.CloudDriveFileSrv"))
        .and_then(|(_, method)| Rpc::from_name(method));
    let Some(rpc) = rpc else {
        return error_response(Code::Unimplemented, &format!("unknown method {path}"));
    };
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if content_type != GRPC_WEB_PROTO {
        shared.update(|state| {
            state.problem(format!(
                "{} sent with content type {content_type:?}",
                rpc.name()
            ));
        });
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let authorization = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let body = match axum::body::to_bytes(request.into_body(), MAX_REQUEST_BODY).await {
        Ok(body) => body,
        Err(error) => {
            return error_response(
                Code::Internal,
                &format!("could not read the request: {error}"),
            );
        }
    };
    let payload = match request_payload(body) {
        Ok(payload) => payload,
        Err(message) => return error_response(Code::Internal, &message),
    };
    let delay = shared.lock().delays.get(&rpc).copied();
    if let Some(delay) = delay {
        tokio::time::sleep(delay).await;
    }
    match dispatch(&shared, rpc, authorization.as_deref(), payload) {
        // The replaced answer is dropped outside the lock: a channel body
        // takes it when dropped.
        Ok(answer) => match shared.update(|state| state.lost_reply(rpc, &answer)) {
            Some((code, message)) => error_response(code, &message),
            None => answer.into_response(),
        },
        Err(message) => error_response(Code::InvalidArgument, &message),
    }
}

fn dispatch(
    shared: &Arc<Shared>,
    rpc: Rpc,
    authorization: Option<&str>,
    payload: Bytes,
) -> Result<Answer, String> {
    fn decode<M: Message + Default>(payload: Bytes) -> Result<M, String> {
        M::decode(payload).map_err(|error| format!("could not decode the request: {error}"))
    }
    Ok(match rpc {
        Rpc::GetSystemInfo => {
            decode::<()>(payload)?;
            shared.update(|state| {
                state.calls.push(Call::GetSystemInfo);
                refused(state, rpc, authorization)
                    .unwrap_or_else(|| Answer::unary(&wire_system_info(&state.system_info)))
            })
        }
        Rpc::GetApiTokenInfo => {
            let request: proto::StringValue = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::GetApiTokenInfo {
                    token: request.value.clone(),
                });
                refused(state, rpc, authorization).unwrap_or_else(|| match &state.token_info {
                    Some(info) if request.value == state.token => {
                        Answer::unary(&wire_token_info(info, &request.value))
                    }
                    _ => Answer::Error(Code::NotFound, "token not found".to_owned()),
                })
            })
        }
        Rpc::GetSubFiles => {
            let request: proto::ListSubFileRequest = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::GetSubFiles {
                    path: request.path.clone(),
                    force_refresh: request.force_refresh,
                });
                refused(state, rpc, authorization).unwrap_or_else(|| state.get_sub_files(request))
            })
        }
        Rpc::CreateFolder => {
            let request: proto::CreateFolderRequest = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::CreateFolder {
                    parent: request.parent_path.clone(),
                    name: request.folder_name.clone(),
                });
                refused(state, rpc, authorization).unwrap_or_else(|| state.create_folder(request))
            })
        }
        Rpc::GetUploadFileList => {
            let request: proto::GetUploadFileListRequest = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::GetUploadFileList {
                    page_number: request.page_number,
                    items_per_page: request.items_per_page,
                    filter: request.filter.clone(),
                    operator: request.operator_type_filter.map(UploadOperator::from_wire),
                    status: request.status_filter.map(UploadStatus::from_wire),
                });
                refused(state, rpc, authorization)
                    .unwrap_or_else(|| state.get_upload_file_list(request))
            })
        }
        Rpc::CancelUploadFiles => {
            let request: proto::MultpleUploadFileKeyRequest = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::CancelUploadFiles {
                    keys: request.keys.clone(),
                });
                refused(state, rpc, authorization)
                    .unwrap_or_else(|| state.cancel_upload_files(request))
            })
        }
        Rpc::StartRemoteUpload => {
            let request: proto::StartRemoteUploadRequest = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::StartRemoteUpload {
                    path: request.file_path.clone(),
                    size: request.file_size,
                    client_can_calculate_hashes: request.client_can_calculate_hashes,
                });
                if let Some(refusal) = refused(state, rpc, authorization) {
                    return refusal;
                }
                let (answer, upload_id, steps) = state.start_remote_upload(request);
                let runner = tokio::spawn(run_plan(Arc::clone(shared), upload_id, steps));
                state.runners.push(runner);
                answer
            })
        }
        Rpc::RemoteUploadChannel => {
            let request: proto::RemoteUploadChannelRequest = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::RemoteUploadChannel {
                    device_id: request.device_id.clone(),
                });
                refused(state, rpc, authorization).unwrap_or_else(|| state.open_channel(shared))
            })
        }
        Rpc::RemoteReadData => {
            let request: proto::RemoteReadDataUpload = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::RemoteReadData {
                    upload_id: request.upload_id.clone(),
                    offset: request.offset,
                    length: request.length,
                    data_len: request.data.len() as u64,
                    lazy_read: request.lazy_read,
                    is_last_chunk: request.is_last_chunk,
                });
                refused(state, rpc, authorization)
                    .unwrap_or_else(|| state.remote_read_data(request))
            })
        }
        Rpc::RemoteHashProgress => {
            let request: proto::RemoteHashProgressUpload = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::RemoteHashProgress(HashProgress {
                    upload_id: request.upload_id.clone(),
                    hash_type: HashType::from_wire(u32::try_from(request.hash_type).unwrap_or(0)),
                    bytes_hashed: request.bytes_hashed,
                    total_bytes: request.total_bytes,
                    hash_value: request.hash_value.clone(),
                    block_hashes: request.block_hashes.clone(),
                }));
                refused(state, rpc, authorization)
                    .unwrap_or_else(|| state.remote_hash_progress(request))
            })
        }
        Rpc::RemoteUploadControl => {
            let request: proto::RemoteUploadControlRequest = decode(payload)?;
            shared.update(|state| {
                state.calls.push(Call::RemoteUploadControl {
                    upload_id: request.upload_id.clone(),
                    control: request.control.as_ref().map(|control| match control {
                        WireControl::Cancel(_) => UploadControl::Cancel,
                        WireControl::Pause(_) => UploadControl::Pause,
                        WireControl::Resume(_) => UploadControl::Resume,
                    }),
                });
                refused(state, rpc, authorization)
                    .unwrap_or_else(|| state.remote_upload_control(request))
            })
        }
    })
}

fn refused(state: &mut State, rpc: Rpc, authorization: Option<&str>) -> Option<Answer> {
    state
        .refusal(rpc, authorization)
        .map(|(code, message)| Answer::Error(code, message))
}

/// Runs an upload's plan. Every wait also ends when the upload ends.
async fn run_plan(shared: Arc<Shared>, upload_id: String, steps: Vec<Step>) {
    for step in steps {
        if shared.lock().upload_ended(&upload_id) {
            return;
        }
        match step {
            Step::Read { offset, length } => {
                let request = shared.update(|state| {
                    state.request(
                        &upload_id,
                        PendingRequest::Read {
                            offset,
                            length,
                            received: 0,
                        },
                    )
                });
                shared
                    .wait_for(|state| state.settled(&upload_id, request))
                    .await;
            }
            Step::ReadAll { chunk, window } => {
                let size = shared
                    .lock()
                    .uploads
                    .iter()
                    .find(|upload| upload.id == upload_id)
                    .map_or(0, |upload| upload.size);
                let mut next = 0;
                let mut in_flight: Vec<u64> = Vec::new();
                loop {
                    while in_flight.len() < window && next < size {
                        let length = chunk.min(size - next);
                        let offset = next;
                        in_flight.push(shared.update(|state| {
                            state.request(
                                &upload_id,
                                PendingRequest::Read {
                                    offset,
                                    length,
                                    received: 0,
                                },
                            )
                        }));
                        next += length;
                    }
                    if in_flight.is_empty() {
                        break;
                    }
                    shared
                        .wait_for(|state| {
                            in_flight
                                .iter()
                                .any(|&request| state.settled(&upload_id, request))
                        })
                        .await;
                    let state = shared.lock();
                    if state.upload_ended(&upload_id) {
                        return;
                    }
                    in_flight.retain(|&request| !state.settled(&upload_id, request));
                }
            }
            Step::Hash {
                hash_type,
                block_size,
            } => {
                let request = shared.update(|state| {
                    state.request(
                        &upload_id,
                        PendingRequest::Hash {
                            hash_type,
                            block_size,
                        },
                    )
                });
                shared
                    .wait_for(|state| state.settled(&upload_id, request))
                    .await;
            }
            Step::Status { status, message } => shared.update(|state| {
                if status.is_terminal() {
                    state.end(
                        &upload_id,
                        Ending {
                            status,
                            message,
                            keep_task: true,
                            add_file: false,
                            notify: true,
                        },
                    );
                } else {
                    if let Some(upload) = state.upload_mut(&upload_id) {
                        upload.status = status;
                    }
                    state.set_task_status(&upload_id, status, &message);
                    state.notify_status(&upload_id, status, &message);
                }
            }),
            Step::Finish { notify } => shared.update(|state| {
                state.end(
                    &upload_id,
                    Ending {
                        status: UploadStatus::Finish,
                        message: String::new(),
                        keep_task: false,
                        add_file: true,
                        notify,
                    },
                );
            }),
            Step::Fail { status, message } => shared.update(|state| {
                state.end(
                    &upload_id,
                    Ending {
                        status,
                        message,
                        keep_task: true,
                        add_file: false,
                        notify: true,
                    },
                );
            }),
            Step::Skip => shared.update(|state| {
                state.end(
                    &upload_id,
                    Ending {
                        status: UploadStatus::Skipped,
                        message: String::new(),
                        keep_task: false,
                        add_file: false,
                        notify: true,
                    },
                );
            }),
            Step::Vanish => shared.update(|state| {
                let status = state
                    .uploads
                    .iter()
                    .find(|upload| upload.id == upload_id)
                    .map_or(UploadStatus::Cancelled, |upload| upload.status);
                state.end(
                    &upload_id,
                    Ending {
                        status,
                        message: String::new(),
                        keep_task: false,
                        add_file: false,
                        notify: false,
                    },
                );
            }),
            Step::DropChannel => shared.update(State::break_channel),
            Step::StallChannel => shared.update(State::stall_channel),
            Step::Wait(gate) => gate.wait().await,
        }
    }
}

fn pending_message(upload_id: &str, request: &PendingRequest) -> proto::RemoteUploadChannelReply {
    let request = match *request {
        PendingRequest::Read { offset, length, .. } => {
            WireRequest::ReadData(proto::RemoteReadDataRequest {
                offset,
                length,
                lazy_read: false,
            })
        }
        PendingRequest::Hash {
            hash_type,
            block_size,
        } => WireRequest::HashData(proto::RemoteHashDataRequest {
            hash_type: hash_type.wire(),
            block_size,
        }),
    };
    proto::RemoteUploadChannelReply {
        upload_id: upload_id.to_owned(),
        request: Some(request),
    }
}

fn read_reply(success: bool, message: &str, bytes_received: u64, is_last_chunk: bool) -> Answer {
    Answer::unary(&proto::RemoteReadDataReply {
        success,
        error_message: message.to_owned(),
        bytes_received,
        is_last_chunk,
    })
}

/// The task key of an upload the fake started.
fn task_key(upload_id: &str) -> String {
    format!("task-{upload_id}")
}

fn request_payload(body: Bytes) -> Result<Bytes, String> {
    let Some(header) = body.get(..5) else {
        return Err("the request body is shorter than a frame header".to_owned());
    };
    if header[0] != 0 {
        return Err(format!("the request frame has flags {:#04x}", header[0]));
    }
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if body.len() != 5 + len {
        return Err(format!(
            "the request frame declares {len} bytes and the body carries {}",
            body.len() - 5
        ));
    }
    Ok(body.slice(5..))
}

/// One data frame, or an empty body if the message cannot be encoded (it
/// always can).
fn message_bytes(message: &impl Message) -> Bytes {
    encode_frame(message).map(Bytes::from).unwrap_or_default()
}

fn trailer_frame(code: Option<Code>, message: &str) -> Bytes {
    let status = code.map_or(0, Code::status);
    let block = format!(
        "grpc-status:{status}\r\ngrpc-message:{}\r\n",
        utf8_percent_encode(message, GRPC_MESSAGE)
    );
    let mut frame = BytesMut::with_capacity(5 + block.len());
    frame.put_u8(FLAG_TRAILERS);
    frame.put_u32(u32::try_from(block.len()).unwrap_or(u32::MAX));
    frame.put_slice(block.as_bytes());
    frame.freeze()
}

fn with_ok_trailer(frames: impl IntoIterator<Item = Bytes>) -> Bytes {
    let mut body = BytesMut::new();
    for frame in frames {
        body.put(frame);
    }
    body.put(trailer_frame(None, ""));
    body.freeze()
}

fn grpc_body(body: Body) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, GRPC_WEB_PROTO)],
        body,
    )
        .into_response()
}

fn error_response(code: Code, message: &str) -> Response {
    let message = utf8_percent_encode(message, GRPC_MESSAGE).to_string();
    (
        StatusCode::OK,
        [
            ("content-type", GRPC_WEB_PROTO.to_owned()),
            ("grpc-status", code.status().to_string()),
            ("grpc-message", message),
        ],
    )
        .into_response()
}

fn normalize(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    }
}

fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(index) => &path[..index],
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn join(parent: &str, name: &str) -> String {
    if parent == "/" {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn wire_file(entry: &RemoteEntry) -> proto::CloudDriveFile {
    use proto::cloud_drive_file::FileType;
    proto::CloudDriveFile {
        id: entry.id.clone(),
        name: entry.name.clone(),
        full_path_name: entry.full_path.clone(),
        size: i64::try_from(entry.size).unwrap_or(i64::MAX),
        file_type: if entry.is_directory {
            FileType::Directory as i32
        } else {
            FileType::File as i32
        },
        is_directory: entry.is_directory,
        read_only: entry.read_only,
    }
}

fn wire_task(task: &UploadTask) -> proto::UploadFileInfo {
    proto::UploadFileInfo {
        key: task.key.clone(),
        dest_path: task.dest_path.clone(),
        size: task.size,
        transfered_bytes: task.transferred_bytes,
        status: format!("{:?}", task.status),
        error_message: task.error_message.clone(),
        operator_type: task.operator.wire(),
        status_enum: task.status.wire(),
    }
}

fn wire_system_info(info: &SystemInfo) -> proto::CloudDriveSystemInfo {
    proto::CloudDriveSystemInfo {
        is_login: info.is_login,
        user_name: info.user_name.clone(),
        system_ready: info.system_ready,
        system_message: info.system_message.clone(),
        has_error: Some(info.has_error),
        ..Default::default()
    }
}

fn wire_token_info(info: &TokenInfo, token: &str) -> proto::TokenInfo {
    proto::TokenInfo {
        token: token.to_owned(),
        root_dir: info.root_dir.clone(),
        permissions: info.permissions.map(|permissions| proto::TokenPermissions {
            allow_list: permissions.allow_list,
            allow_create_folder: permissions.allow_create_folder,
            allow_write: permissions.allow_write,
            allow_get_transfer_tasks: permissions.allow_get_transfer_tasks,
            allow_modify_transfer_tasks: permissions.allow_modify_transfer_tasks,
            allow_push_message: permissions.allow_push_message,
            ..Default::default()
        }),
        expires_in: info.expires_in,
        friendly_name: info.friendly_name.clone(),
        enable_grpc_log: false,
        enable_stream_file_log: false,
    }
}
