//! One file's remote upload: start it, answer CloudDrive2's read and hash
//! requests on the channel, and settle the outcome.
//!
//! Everything runs inside the job's future, so dropping the future stops it.
//! An upload that ends without `Finish` or `Skipped` is cancelled in
//! CloudDrive2 and its task removed, because a task left in CloudDrive2's
//! list makes the next upload to that path fail. That cleanup is awaited on
//! every failure path. When the future is dropped instead, [`CleanupGuard`]
//! only sends the cancel command for the upload id: by the time a spawned
//! cleanup runs, the next attempt may have started an upload to the same
//! path, which a task-list sweep by path would cancel too. The next upload's
//! stale-task step removes whatever task the dropped job left.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use ::clouddrive2::{
    ChannelMessage, ChannelRequest, Client, HashAlgorithm, HashProgress, HashRequest, HashType,
    ReadData, ReadRequest, UploadChannel, UploadControl, UploadOperator, UploadStatus, UploadTask,
    hash_file,
};
use bytes::Bytes;
use futures::FutureExt;
use futures::future::BoxFuture;
use futures::stream::{FuturesUnordered, StreamExt};
use tokio::time::{Instant, MissedTickBehavior};
use tracing::{debug, info, warn};

use super::{Failure, Session, TOKEN_REJECTED, UploadSettings, call_failure, channel_failure};
use crate::processors::traits::ProcessorContext;
use crate::processors::upload_fs::{computed_remote_path, normalize_remote_path};
use crate::processors::upload_runner::UploadCounts;
use srec_core::domain::processor::{JobPhase, progress_file_name};

/// Read requests answered at the same time, at most.
const READS_IN_FLIGHT: usize = 2;
/// Repeats of a data or hash message after a transient failure.
const CALL_REPEATS: u32 = 3;
/// Forced listings of the destination folder per file, to confirm a
/// `Finish` read from the task list or to settle an upload CloudDrive2 no
/// longer lists.
const FOLDER_CHECKS: u32 = 3;
/// After a lost channel is reported in the job log, further losses within
/// this interval go to the debug log only: a server that ends every channel
/// at once would otherwise fill the job log.
const LOSS_LOG_INTERVAL: Duration = Duration::from_secs(60);

/// How one file ended.
#[derive(Debug)]
pub(super) enum FileOutcome {
    /// Uploaded to this remote path.
    Completed(String),
    /// Left alone, and its source kept; the remote already has it.
    Skipped(String),
    /// Not uploaded; another attempt may succeed.
    Failed(String),
    /// Not uploaded, and no attempt with this configuration can.
    Permanent(String),
    /// No upload can succeed with this connection.
    Fatal(String),
    /// The job was cancelled.
    Cancelled,
}

impl From<Failure> for FileOutcome {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Retryable(message) => FileOutcome::Failed(message),
            Failure::Fatal(message) => FileOutcome::Fatal(message),
        }
    }
}

/// Uploads the local file `path` into `remote_dir`.
pub(super) async fn upload_file(
    session: &mut Session,
    settings: &UploadSettings,
    ctx: &ProcessorContext,
    counts: UploadCounts,
    path: &str,
    remote_dir: &str,
) -> FileOutcome {
    let dest = computed_remote_path(remote_dir, path);
    let name = dest.rsplit('/').next().unwrap_or_default().to_owned();
    let outcome = start_and_run(session, settings, ctx, counts, path, &name, &dest).await;
    log_outcome(ctx, &name, &outcome);
    outcome
}

async fn start_and_run(
    session: &mut Session,
    settings: &UploadSettings,
    ctx: &ProcessorContext,
    counts: UploadCounts,
    path: &str,
    name: &str,
    dest: &str,
) -> FileOutcome {
    let size = match tokio::fs::metadata(path).await {
        Ok(metadata) => metadata.len(),
        Err(error) => return FileOutcome::Failed(format!("Could not read {path}: {error}")),
    };

    // Existing remote files are never replaced. A same-name file of the same
    // size counts as this file already uploaded.
    if let Some(entry) = session.snapshot.get(name) {
        return if entry.is_directory {
            FileOutcome::Permanent(format!(
                "A folder named {name} already exists at {dest} in CloudDrive2"
            ))
        } else if entry.size == size {
            FileOutcome::Skipped(format!(
                "{dest} already exists in CloudDrive2 with the same size"
            ))
        } else {
            FileOutcome::Permanent(format!(
                "{dest} already exists in CloudDrive2 with {} bytes and the local file has {size} bytes; existing files are never replaced",
                entry.size
            ))
        };
    }

    let stale_keys = match cancel_stale_tasks(session, ctx, dest).await {
        Ok(keys) => keys,
        Err(failure) => return failure.into(),
    };
    if session.channel.is_none() {
        match session.client.open_channel(&session.device_id).await {
            Ok(channel) => session.channel = Some(channel),
            Err(error) => return channel_failure(&error).into(),
        }
    }

    ctx.info(format!("Uploading {name} ({size} bytes) to {dest}"));
    let upload_id = match session.client.start_remote_upload(dest, size).await {
        Ok(upload_id) => upload_id,
        Err(error) => return call_failure(&error, "start the upload").into(),
    };
    info!(%upload_id, %dest, size, "CloudDrive2 upload started");

    let file = LocalFile {
        path,
        name,
        dest,
        size,
    };
    let mut upload = Upload::new(session, settings, ctx, counts, file, upload_id, stale_keys);
    let outcome = upload.run().await;
    match outcome {
        FileOutcome::Completed(_) | FileOutcome::Skipped(_) => upload.guard.disarm(),
        _ => upload.cancel_in_clouddrive2().await,
    }
    outcome
}

fn log_outcome(ctx: &ProcessorContext, name: &str, outcome: &FileOutcome) {
    match outcome {
        FileOutcome::Completed(remote) => {
            info!(%remote, "CloudDrive2 upload finished");
            ctx.info(format!("Uploaded {name} to {remote}"));
        }
        FileOutcome::Skipped(reason) => ctx.info(format!("Skipped {name}: {reason}")),
        FileOutcome::Failed(error) | FileOutcome::Permanent(error) => {
            warn!(file = name, %error, "CloudDrive2 upload failed");
            ctx.warn(format!("Upload of {name} failed: {error}"));
        }
        FileOutcome::Fatal(error) => {
            warn!(file = name, %error, "CloudDrive2 upload stopped");
            ctx.error(error.clone());
        }
        FileOutcome::Cancelled => {}
    }
}

/// Whether `task` is a remote upload to `dest`.
fn is_upload_to(task: &UploadTask, dest: &str) -> bool {
    task.operator == UploadOperator::RemoteUpload && normalize_remote_path(&task.dest_path) == dest
}

/// Cancels every task for `dest` left by an earlier attempt or a crash: with
/// one CloudDrive2 job at a time none of them is still wanted, and any of
/// them would make the new upload fail.
///
/// Returns the keys of the tasks for `dest` still listed afterwards, or
/// `None` when the task list could not be read: then a later entry for
/// `dest` cannot be told apart from an earlier one.
async fn cancel_stale_tasks(
    session: &mut Session,
    ctx: &ProcessorContext,
    dest: &str,
) -> Result<Option<HashSet<String>>, Failure> {
    if session.task_list_denied {
        return Ok(None);
    }
    let tasks = match session.client.upload_tasks().await {
        Ok(tasks) => tasks,
        Err(error) => {
            task_call_failed(session, ctx, &error, TaskCall::List)?;
            if !error.is_permission_denied() {
                ctx.warn(format!(
                    "Could not look for earlier CloudDrive2 uploads to {dest}: {error}"
                ));
            }
            return Ok(None);
        }
    };
    let keys: HashSet<String> = tasks
        .into_iter()
        .filter(|task| is_upload_to(task, dest))
        .map(|task| task.key)
        .collect();
    if keys.is_empty() || session.task_cancel_denied {
        return Ok(Some(keys));
    }
    ctx.info(format!(
        "Cancelling {} earlier CloudDrive2 upload task(s) for {dest}",
        keys.len()
    ));
    let cancel: Vec<String> = keys.iter().cloned().collect();
    if let Err(error) = session.client.cancel_upload_tasks(&cancel).await {
        task_call_failed(session, ctx, &error, TaskCall::Cancel)?;
        if !error.is_permission_denied() {
            ctx.warn(format!(
                "Could not cancel earlier CloudDrive2 uploads to {dest}: {error}"
            ));
        }
        return Ok(Some(keys));
    }
    // A cancelled task leaves the list. CloudDrive2 may give the new upload
    // the key of a task that is gone (keys may derive from the path), so only
    // keys still listed mark a task as earlier. Without a second listing,
    // every cancelled key stays marked.
    match session.client.upload_tasks().await {
        Ok(tasks) => Ok(Some(
            tasks
                .into_iter()
                .map(|task| task.key)
                .filter(|key| keys.contains(key))
                .collect(),
        )),
        Err(error) => {
            task_call_failed(session, ctx, &error, TaskCall::List)?;
            Ok(Some(keys))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskCall {
    List,
    Cancel,
}

/// Handles a failed task-list call. The upload can do without those calls:
/// only a rejected token stops it. A refused permission is noted once, and
/// the attempt goes on without the checks that need it.
fn task_call_failed(
    session: &mut Session,
    ctx: &ProcessorContext,
    error: &::clouddrive2::Error,
    call: TaskCall,
) -> Result<(), Failure> {
    if error.is_unauthenticated() {
        return Err(Failure::Fatal(TOKEN_REJECTED.to_owned()));
    }
    if error.is_permission_denied() {
        let (denied, action) = match call {
            TaskCall::List => (&mut session.task_list_denied, "list"),
            TaskCall::Cancel => (&mut session.task_cancel_denied, "cancel"),
        };
        if !*denied {
            *denied = true;
            ctx.warn(format!(
                "The CloudDrive2 API token is not allowed to {action} upload tasks; uploads go on without the checks that need it"
            ));
        }
    } else {
        debug!(%error, "CloudDrive2 task list call failed");
    }
    Ok(())
}

/// The time of the latest activity of an upload: a channel message for it,
/// an accepted read answer, a delivered hash message, local hashing
/// progress, or a change of its task list entry. Shared with the read and
/// hash work.
#[derive(Clone)]
struct Activity {
    origin: Instant,
    millis: Arc<AtomicU64>,
}

impl Activity {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            millis: Arc::default(),
        }
    }

    fn touch(&self) {
        let elapsed = u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.millis.fetch_max(elapsed, Ordering::Relaxed);
    }

    fn last(&self) -> Instant {
        self.origin + Duration::from_millis(self.millis.load(Ordering::Relaxed))
    }
}

/// What the read and hash work of one upload needs; cloned into each piece
/// of work. Holds nothing of the job's context, so work that outlives the
/// job keeps no job log open.
#[derive(Clone)]
struct Peer {
    client: Client,
    upload_id: String,
    path: Arc<Path>,
    size: u64,
    settings: UploadSettings,
    activity: Activity,
    /// End of the highest byte range CloudDrive2 accepted.
    acked: Arc<AtomicU64>,
    /// Signs that CloudDrive2 still runs the upload: channel messages for it
    /// and accepted read answers, counted.
    signs: Arc<AtomicU64>,
}

type HashKey = (HashType, Option<u32>);

enum HashState {
    Running,
    /// The final message, sent again when CloudDrive2 repeats the request.
    Done(HashProgress),
}

type ReadWork = BoxFuture<'static, Result<(u64, u64), Failure>>;
type HashWork = BoxFuture<'static, (HashKey, Result<HashProgress, Failure>)>;

enum Event {
    Channel(Result<Option<ChannelMessage>, ::clouddrive2::Error>),
    Read(Result<(u64, u64), Failure>),
    Hash(HashKey, Result<HashProgress, Failure>),
    Timer,
    Cancelled,
}

/// One running upload.
struct Upload<'a> {
    session: &'a mut Session,
    settings: &'a UploadSettings,
    ctx: &'a ProcessorContext,
    counts: UploadCounts,
    peer: Peer,
    name: String,
    dest: String,
    /// The folder `dest` is in.
    folder: String,
    /// Keys of the tasks for this path listed before the upload started;
    /// `None` when that listing failed, so no entry can be adopted.
    stale_keys: Option<HashSet<String>>,
    /// The upload's task in CloudDrive2's list, once found there.
    key: Option<String>,
    /// The task list showed the upload at least once.
    seen: bool,
    /// The latest status from the channel or the task list.
    status: Option<UploadStatus>,
    /// Status and transferred bytes of the task list entry.
    listed: Option<(UploadStatus, u64)>,
    read_answered: bool,
    last_frame: Instant,
    /// A read or hash answer went out since the last message for this upload.
    answered_since_frame: bool,
    /// The silent channel was reopened once; reset by the next message.
    idle_reopened: bool,
    /// When the current channel was opened.
    channel_opened: Instant,
    /// Channel losses not written to the job log since the last one that was.
    unlogged_losses: u32,
    next_loss_log: Instant,
    /// The last channel loss went to the job log, so its reopen does too.
    log_reopen: bool,
    /// Read requests queued or being answered, by `(offset, length)`.
    open_reads: HashSet<(u64, u64)>,
    queued_reads: VecDeque<ReadRequest>,
    reads: FuturesUnordered<ReadWork>,
    hashes: HashMap<HashKey, HashState>,
    hash_work: FuturesUnordered<HashWork>,
    listing_at: Option<Instant>,
    reopen_at: Option<Instant>,
    backoff: Duration,
    last_reconcile: Instant,
    recheck_at: Option<Instant>,
    folder_checks: u32,
    /// The count of signs of life when the task list last lacked the
    /// upload and the folder lacked its file; cleared when it is listed again.
    missed: Option<u64>,
    next_report: Instant,
    reported: Option<(u64, bool)>,
    guard: CleanupGuard,
}

/// The file an upload sends, and where to.
struct LocalFile<'f> {
    path: &'f str,
    name: &'f str,
    dest: &'f str,
    size: u64,
}

impl<'a> Upload<'a> {
    fn new(
        session: &'a mut Session,
        settings: &'a UploadSettings,
        ctx: &'a ProcessorContext,
        counts: UploadCounts,
        file: LocalFile<'_>,
        upload_id: String,
        stale_keys: Option<HashSet<String>>,
    ) -> Self {
        let LocalFile {
            path,
            name,
            dest,
            size,
        } = file;
        let now = Instant::now();
        let guard = CleanupGuard(Some(CleanupTarget {
            client: session.client.clone(),
            upload_id: upload_id.clone(),
            key: None,
            dest: dest.to_owned(),
            use_task_list: !session.task_list_denied && !session.task_cancel_denied,
            timeout: settings.cleanup_timeout,
        }));
        let listing_at = (!session.task_list_denied).then(|| now + settings.listing_delay);
        let folder = match dest.rsplit_once('/') {
            Some((parent, _)) if !parent.is_empty() => parent.to_owned(),
            _ => "/".to_owned(),
        };
        let peer = Peer {
            client: session.client.clone(),
            upload_id,
            path: Arc::from(Path::new(path)),
            size,
            settings: *settings,
            activity: Activity::new(),
            acked: Arc::default(),
            signs: Arc::default(),
        };
        Self {
            session,
            settings,
            ctx,
            counts,
            peer,
            name: name.to_owned(),
            dest: dest.to_owned(),
            folder,
            stale_keys,
            key: None,
            seen: false,
            status: None,
            listed: None,
            read_answered: false,
            last_frame: now,
            answered_since_frame: false,
            idle_reopened: false,
            channel_opened: now,
            unlogged_losses: 0,
            next_loss_log: now,
            log_reopen: true,
            open_reads: HashSet::new(),
            queued_reads: VecDeque::new(),
            reads: FuturesUnordered::new(),
            hashes: HashMap::new(),
            hash_work: FuturesUnordered::new(),
            listing_at,
            reopen_at: None,
            backoff: settings.reopen_backoff,
            last_reconcile: now,
            recheck_at: None,
            folder_checks: 0,
            missed: None,
            next_report: now,
            reported: None,
            guard,
        }
    }

    async fn run(&mut self) -> FileOutcome {
        loop {
            self.start_reads();
            let deadline = self.next_deadline();
            // Channel messages first: a terminal status that arrives with a
            // read or hash result settles the upload, whatever that result.
            // The server waits for answers, so it cannot starve the rest.
            let event = tokio::select! {
                biased;
                message = next_message(&mut self.session.channel) => Event::Channel(message),
                Some(read) = self.reads.next() => Event::Read(read),
                Some((key, result)) = self.hash_work.next() => Event::Hash(key, result),
                () = self.ctx.cancellation_token.cancelled() => Event::Cancelled,
                () = tokio::time::sleep_until(deadline) => Event::Timer,
            };
            let outcome = match event {
                Event::Channel(Ok(Some(message))) => self.on_message(message),
                Event::Channel(Ok(None)) => self.on_channel_lost("CloudDrive2 ended it"),
                Event::Channel(Err(error)) => self.on_channel_lost(&error.to_string()),
                Event::Read(Ok(range)) => {
                    self.open_reads.remove(&range);
                    self.read_answered = true;
                    self.answered_since_frame = true;
                    None
                }
                Event::Hash(key, Ok(final_message)) => {
                    self.hashes.insert(key, HashState::Done(final_message));
                    self.answered_since_frame = true;
                    None
                }
                Event::Read(Err(failure)) | Event::Hash(_, Err(failure)) => {
                    Some(self.on_work_failed(failure).await)
                }
                Event::Timer => self.on_timer().await,
                Event::Cancelled => Some(FileOutcome::Cancelled),
            };
            if let Some(outcome) = outcome {
                if matches!(outcome, FileOutcome::Completed(_)) {
                    self.on_completed();
                }
                return outcome;
            }
        }
    }

    fn on_completed(&mut self) {
        if !self.read_answered && self.peer.acked.load(Ordering::Relaxed) == 0 {
            self.ctx.info(format!(
                "Instant upload: the drive already had the content of {}, so no data was sent",
                self.name
            ));
        }
        let mut snapshot = self.counts.with_in_flight(self.peer.size).snapshot();
        snapshot.current_file = progress_file_name(&self.peer.path);
        self.ctx.progress.report(snapshot);
    }

    fn on_message(&mut self, message: ChannelMessage) -> Option<FileOutcome> {
        self.last_frame = Instant::now();
        self.idle_reopened = false;
        // The channel carries traffic, so the next loss is not part of a
        // series of channels the server ends at once.
        self.backoff = self.settings.reopen_backoff;
        // Messages for other uploads are repeats for uploads that ended.
        if message.upload_id != self.peer.upload_id {
            return None;
        }
        self.answered_since_frame = false;
        self.peer.activity.touch();
        self.peer.signs.fetch_add(1, Ordering::Relaxed);
        match message.request {
            ChannelRequest::Read(read) => {
                // A new channel repeats every request still open; one already
                // queued or being answered is answered once.
                if self.open_reads.insert((read.offset, read.length)) {
                    self.queued_reads.push_back(read);
                }
                None
            }
            ChannelRequest::Hash(request) => {
                self.start_hash(request);
                None
            }
            ChannelRequest::Status(change) => {
                self.note_status(change.status, &change.error_message);
                self.status_outcome(change.status, &change.error_message)
            }
            ChannelRequest::Unknown => None,
        }
    }

    /// Records the upload's latest status, from the channel or the task list.
    fn note_status(&mut self, status: UploadStatus, message: &str) {
        if self.status != Some(status) {
            self.ctx.info(format!(
                "CloudDrive2 status of {}: {status:?}{}",
                self.name,
                suffix(message)
            ));
            self.status = Some(status);
        }
    }

    /// The outcome a status sent for this upload means; `None` for one that
    /// does not end it.
    fn status_outcome(&self, status: UploadStatus, message: &str) -> Option<FileOutcome> {
        let detail = suffix(message);
        match status {
            UploadStatus::Finish => Some(FileOutcome::Completed(self.dest.clone())),
            UploadStatus::Skipped => Some(FileOutcome::Skipped(format!(
                "CloudDrive2 skipped the upload{detail}"
            ))),
            UploadStatus::Error | UploadStatus::FatalError => Some(FileOutcome::Failed(format!(
                "CloudDrive2 reported {status:?}{detail}"
            ))),
            UploadStatus::Cancelled => Some(FileOutcome::Permanent(format!(
                "The upload was cancelled in CloudDrive2{detail}"
            ))),
            UploadStatus::Ignored => Some(FileOutcome::Permanent(format!(
                "CloudDrive2 ignores this file type{detail}"
            ))),
            _ => None,
        }
    }

    fn start_reads(&mut self) {
        while self.reads.len() < READS_IN_FLIGHT
            && let Some(read) = self.queued_reads.pop_front()
        {
            self.reads
                .push(Box::pin(answer_read(self.peer.clone(), read)));
        }
    }

    fn start_hash(&mut self, request: HashRequest) {
        let key = (request.hash_type, request.block_size);
        match self.hashes.get(&key) {
            // CloudDrive2 repeats a request that shows no progress for a while.
            Some(HashState::Running) => {}
            Some(HashState::Done(final_message)) => {
                let work = send_final(self.peer.clone(), key, final_message.clone());
                self.hash_work.push(Box::pin(work));
            }
            None => match HashAlgorithm::for_request(&request, self.peer.size) {
                Some(algorithm) => {
                    self.hashes.insert(key, HashState::Running);
                    let work = compute_hash(self.peer.clone(), key, algorithm);
                    self.hash_work.push(Box::pin(work));
                }
                None => {
                    self.ctx.warn(format!(
                        "CloudDrive2 asked for hash type {}, which rust-srec cannot compute",
                        request.hash_type.wire()
                    ));
                    let message = self
                        .peer
                        .hash_message(request.hash_type, 0, None, Vec::new());
                    self.hashes.insert(key, HashState::Done(message.clone()));
                    self.hash_work
                        .push(Box::pin(send_final(self.peer.clone(), key, message)));
                }
            },
        }
    }

    /// Whether CloudDrive2 should be sending requests for this upload now.
    fn expects_traffic(&self) -> bool {
        self.answered_since_frame
            || matches!(
                self.status,
                Some(UploadStatus::Preprocessing | UploadStatus::Transfer)
            )
    }

    fn idle_due(&self) -> Option<Instant> {
        // CloudDrive2 waits while a read or hash is answered, however long
        // the file takes to read or hash, so it has nothing to send then.
        let answering = !self.reads.is_empty() || !self.hash_work.is_empty();
        (self.session.channel.is_some()
            && !self.idle_reopened
            && !answering
            && self.expects_traffic())
        .then(|| self.last_frame.max(self.peer.activity.last()) + self.settings.channel_idle)
    }

    fn stall_due(&self) -> Option<Instant> {
        // CloudDrive2 decides when a queued or paused upload goes on; the
        // job's own timeout bounds that wait.
        let waiting = matches!(
            self.status,
            Some(UploadStatus::Inqueue | UploadStatus::WaitforPreprocessing | UploadStatus::Pause)
        );
        (!waiting).then(|| self.peer.activity.last() + self.settings.stall_timeout)
    }

    fn reconcile_due(&self) -> Instant {
        self.peer.activity.last().max(self.last_reconcile) + self.settings.reconcile_after
    }

    fn next_deadline(&self) -> Instant {
        [
            Some(self.next_report),
            Some(self.reconcile_due()),
            self.listing_at,
            self.session
                .channel
                .is_none()
                .then_some(self.reopen_at)
                .flatten(),
            self.recheck_at,
            self.stall_due(),
            self.idle_due(),
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(self.next_report)
    }

    async fn on_timer(&mut self) -> Option<FileOutcome> {
        let now = Instant::now();
        if now >= self.next_report {
            self.report_progress();
            self.next_report = now + self.settings.progress_interval;
        }
        if self.session.channel.is_none() && self.reopen_at.is_some_and(|at| now >= at) {
            self.reopen_at = None;
            if let Some(outcome) = self.reopen().await {
                return Some(outcome);
            }
        }
        if self.idle_due().is_some_and(|at| now >= at) {
            self.idle_reopened = true;
            self.ctx.warn(format!(
                "No message from CloudDrive2 for {} s while the upload of {} should be running; reopening the upload channel",
                self.settings.channel_idle.as_secs(),
                self.name
            ));
            self.session.channel = None;
            self.log_reopen = true;
            if let Some(outcome) = self.reopen().await {
                return Some(outcome);
            }
        }
        if self.listing_at.is_some_and(|at| now >= at) {
            self.listing_at = None;
            if let Some(outcome) = self.reconcile().await {
                return Some(outcome);
            }
        }
        if self.recheck_at.is_some_and(|at| now >= at) {
            self.recheck_at = None;
            if let Some(outcome) = self.reconcile().await {
                return Some(outcome);
            }
        }
        if self.stall_due().is_some_and(|at| now >= at) {
            return Some(FileOutcome::Failed(format!(
                "No progress from CloudDrive2 for {} minutes",
                self.settings.stall_timeout.as_secs() / 60
            )));
        }
        if now >= self.reconcile_due() {
            return self.reconcile().await;
        }
        None
    }

    fn report_progress(&mut self) {
        let acked = self.peer.acked.load(Ordering::Relaxed);
        let preparing = !self.read_answered
            && acked == 0
            && self
                .hashes
                .values()
                .any(|state| matches!(state, HashState::Running));
        if self.reported == Some((acked, preparing)) {
            return;
        }
        self.reported = Some((acked, preparing));
        let mut snapshot = self.counts.with_in_flight(acked).snapshot();
        snapshot.current_file = progress_file_name(&self.peer.path);
        if preparing {
            snapshot.phase = Some(JobPhase::Preparing);
        }
        self.ctx.progress.report(snapshot);
    }

    fn on_channel_lost(&mut self, reason: &str) -> Option<FileOutcome> {
        self.session.channel = None;
        let now = Instant::now();
        // A channel that stayed open a while was working; one the server
        // ends at once keeps the wait before the next reopen growing.
        if now.duration_since(self.channel_opened) >= self.settings.channel_healthy_after {
            self.backoff = self.settings.reopen_backoff;
        }
        self.log_reopen = now >= self.next_loss_log;
        if self.log_reopen {
            let repeats = match std::mem::take(&mut self.unlogged_losses) {
                0 => String::new(),
                losses => format!("; it also closed {losses} times since the last report"),
            };
            self.ctx.warn(format!(
                "The CloudDrive2 upload channel closed ({reason}){repeats}; reconnecting"
            ));
            self.next_loss_log = now + LOSS_LOG_INTERVAL;
        } else {
            self.unlogged_losses += 1;
            debug!(%reason, "The CloudDrive2 upload channel closed again");
        }
        self.schedule_reopen();
        None
    }

    fn schedule_reopen(&mut self) {
        self.reopen_at = Some(Instant::now() + self.backoff);
        self.backoff = (self.backoff * 2).min(self.settings.reopen_backoff_max);
    }

    /// Opens a new channel with the same device id; CloudDrive2 then repeats
    /// the requests still open. A status sent while no channel was open is
    /// lost, so the upload's state is checked again.
    async fn reopen(&mut self) -> Option<FileOutcome> {
        match self
            .session
            .client
            .open_channel(&self.session.device_id)
            .await
        {
            Ok(channel) => {
                self.session.channel = Some(channel);
                let now = Instant::now();
                self.channel_opened = now;
                self.last_frame = now;
                if self.log_reopen {
                    self.ctx.info("Reopened the CloudDrive2 upload channel");
                } else {
                    debug!("Reopened the CloudDrive2 upload channel");
                }
                self.reconcile().await
            }
            Err(error) => match channel_failure(&error) {
                Failure::Fatal(message) => Some(FileOutcome::Fatal(message)),
                Failure::Retryable(message) => {
                    self.schedule_reopen();
                    self.ctx.warn(format!("{message}; trying again"));
                    None
                }
            },
        }
    }

    /// Handles the channel messages that have already arrived, without
    /// waiting for more, and returns the outcome a status among them means.
    fn drain_channel(&mut self) -> Option<FileOutcome> {
        while let Some(channel) = self.session.channel.as_mut() {
            match channel.message().now_or_never()? {
                Ok(Some(message)) => {
                    if let Some(outcome) = self.on_message(message) {
                        return Some(outcome);
                    }
                }
                Ok(None) => self.session.channel = None,
                Err(error) => {
                    // The next file opens a new channel.
                    debug!(%error, "The CloudDrive2 upload channel closed");
                    self.session.channel = None;
                }
            }
        }
        None
    }

    /// Settles the upload after a read or hash answer failed for good.
    /// CloudDrive2 may have ended the upload while the answer was on its
    /// way, so a status that has already arrived on the channel, or that the
    /// task list shows, decides first.
    async fn on_work_failed(&mut self, failure: Failure) -> FileOutcome {
        if let Some(outcome) = self.drain_channel() {
            return outcome;
        }
        let listed = self.reconcile().await;
        // A status may have arrived during the task list call.
        if let Some(outcome) = self.drain_channel() {
            return outcome;
        }
        listed.unwrap_or_else(|| failure.into())
    }

    /// Whether `task` is this upload's entry in the task list: the entry
    /// with the known key, or, before the key is known, a new entry for this
    /// path and size. Without a list of the earlier tasks, a new entry
    /// cannot be told apart from one an earlier upload left.
    fn is_this_upload(&self, task: &UploadTask) -> bool {
        is_upload_to(task, &self.dest)
            && task.size == self.peer.size
            && match (&self.key, &self.stale_keys) {
                (Some(key), _) => task.key == *key,
                (None, Some(stale_keys)) => !stale_keys.contains(&task.key),
                (None, None) => false,
            }
    }

    /// Settles the upload's state from the task list when its status may have
    /// been lost. A failed query changes nothing.
    async fn reconcile(&mut self) -> Option<FileOutcome> {
        self.last_reconcile = Instant::now();
        // Without the earlier tasks' keys, no entry is known to be this one's.
        if self.session.task_list_denied || self.stale_keys.is_none() {
            return None;
        }
        let tasks = match self.session.client.upload_tasks().await {
            Ok(tasks) => tasks,
            Err(error) => {
                return task_call_failed(self.session, self.ctx, &error, TaskCall::List)
                    .err()
                    .map(FileOutcome::from);
            }
        };
        let entries: Vec<&UploadTask> = tasks
            .iter()
            .filter(|task| self.is_this_upload(task))
            .collect();
        match entries.as_slice() {
            [task] => self.on_listed(task).await,
            // A second look is already due, and it reads the list again.
            [] if self.seen && self.recheck_at.is_none() => self.on_unlisted().await,
            // Not listed yet, or several entries that cannot be told apart.
            _ => None,
        }
    }

    /// Takes in the upload's task list entry.
    async fn on_listed(&mut self, task: &UploadTask) -> Option<FileOutcome> {
        if self.key.is_none() {
            self.key = Some(task.key.clone());
            self.guard.set_key(&task.key);
        }
        self.seen = true;
        self.missed = None;
        self.recheck_at = None;
        let listed = (task.status, task.transferred_bytes);
        if self.listed.is_some_and(|previous| previous != listed) {
            self.peer.activity.touch();
        }
        self.listed = Some(listed);
        self.note_status(task.status, &task.error_message);
        if task.status != UploadStatus::Finish {
            return self.status_outcome(task.status, &task.error_message);
        }
        // A list entry is weaker evidence than a status sent for this upload,
        // so the file must also be on the drive.
        match self.folder_holds_file().await {
            Err(outcome) => Some(outcome),
            Ok(Some(true)) => Some(FileOutcome::Completed(self.dest.clone())),
            Ok(Some(false)) => {
                self.ctx.warn(format!(
                    "CloudDrive2 lists the upload of {} as finished, but {} does not show it with the local size yet; checking again later",
                    self.name, self.folder
                ));
                None
            }
            Ok(None) => None,
        }
    }

    /// Settles an upload CloudDrive2 listed before and lists no more. A file
    /// of its name and size in the folder means the upload probably ended
    /// with a status that was lost; that is not proof enough to delete the
    /// source, so the file is skipped. Without the file, the upload fails
    /// once a second look, after `recheck_delay`, finds it unlisted and the
    /// file still missing, with no sign of life from the upload in between.
    async fn on_unlisted(&mut self) -> Option<FileOutcome> {
        let present = match self.folder_holds_file().await {
            Err(outcome) => return Some(outcome),
            Ok(present) => present?,
        };
        if present {
            return Some(FileOutcome::Skipped(format!(
                "CloudDrive2 stopped reporting the upload and {} is on the drive with the local size, so the local file was kept",
                self.dest
            )));
        }
        let signs = self.peer.signs.load(Ordering::Relaxed);
        match self.missed.take() {
            Some(then) if then == signs => Some(FileOutcome::Failed(format!(
                "CloudDrive2 lost track of the upload and {} does not hold {} with the local size",
                self.folder, self.name
            ))),
            // The upload showed life since the last look, so CloudDrive2
            // still runs it; the next quiet spell looks again.
            Some(_) => {
                debug!(file = %self.name, "CloudDrive2 does not list a live upload");
                None
            }
            None => {
                self.missed = Some(signs);
                self.ctx.warn(format!(
                    "CloudDrive2 no longer lists the upload of {} and {} does not hold it yet; looking again in {} s",
                    self.name,
                    self.folder,
                    self.settings.recheck_delay.as_secs()
                ));
                self.recheck_at = Some(Instant::now() + self.settings.recheck_delay);
                None
            }
        }
    }

    /// Lists the destination folder with a forced refresh and returns
    /// whether it holds a file of the upload's name and local size, or
    /// `None` when the listing failed. After [`FOLDER_CHECKS`] listings the
    /// upload fails instead.
    async fn folder_holds_file(&mut self) -> Result<Option<bool>, FileOutcome> {
        if self.folder_checks >= FOLDER_CHECKS {
            return Err(FileOutcome::Failed(format!(
                "CloudDrive2 did not settle the upload of {}, and {FOLDER_CHECKS} listings of {} did not show it",
                self.name, self.folder
            )));
        }
        self.folder_checks += 1;
        match self.session.client.list_folder(&self.folder, true).await {
            Ok(entries) => Ok(Some(entries.iter().any(|entry| {
                !entry.is_directory && entry.name == self.name && entry.size == self.peer.size
            }))),
            Err(error) => match call_failure(&error, "list the destination folder") {
                Failure::Fatal(message) => Err(FileOutcome::Fatal(message)),
                Failure::Retryable(message) => {
                    debug!(%message, "CloudDrive2 folder check failed");
                    Ok(None)
                }
            },
        }
    }

    /// Cancels the unfinished upload in CloudDrive2 and removes its task,
    /// within the cleanup time limit. Runs on every failure path; the guard
    /// stays armed until it ends, so a drop in the middle still cleans up.
    async fn cancel_in_clouddrive2(&mut self) {
        let Some(target) = self.guard.0.clone() else {
            return;
        };
        // Stop the work first so no answer follows the cancellation.
        self.reads.clear();
        self.hash_work.clear();
        let unanswered: Vec<HashProgress> = self
            .hashes
            .iter()
            .filter(|(_, state)| matches!(state, HashState::Running))
            .map(|((hash_type, _), _)| self.peer.hash_message(*hash_type, 0, None, Vec::new()))
            .collect();
        match target.run(unanswered).await {
            Ok(()) => debug!(upload_id = %self.peer.upload_id, "Cancelled the CloudDrive2 upload"),
            Err(problem) => self.ctx.warn(format!(
                "Could not cancel the CloudDrive2 upload of {} ({problem}); the next upload to {} cancels it first",
                self.name, self.dest
            )),
        }
        self.guard.disarm();
    }
}

impl Peer {
    fn hash_message(
        &self,
        hash_type: HashType,
        bytes_hashed: u64,
        hash_value: Option<String>,
        block_hashes: Vec<String>,
    ) -> HashProgress {
        HashProgress {
            upload_id: self.upload_id.clone(),
            hash_type,
            bytes_hashed,
            total_bytes: self.size,
            hash_value,
            block_hashes,
        }
    }
}

async fn next_message(
    channel: &mut Option<UploadChannel>,
) -> Result<Option<ChannelMessage>, ::clouddrive2::Error> {
    match channel {
        Some(channel) => channel.message().await,
        None => std::future::pending().await,
    }
}

fn suffix(message: &str) -> String {
    if message.is_empty() {
        String::new()
    } else {
        format!(": {message}")
    }
}

/// Repeats `call` after a transient failure, a few times with growing waits.
async fn repeat_transient<T, Fut>(
    settings: &UploadSettings,
    mut call: impl FnMut() -> Fut,
) -> Result<T, ::clouddrive2::Error>
where
    Fut: Future<Output = Result<T, ::clouddrive2::Error>>,
{
    let mut delay = settings.retry_delay;
    let mut repeats = 0;
    loop {
        match call().await {
            Err(error) if error.is_transient() && repeats < CALL_REPEATS => {
                repeats += 1;
                debug!(%error, repeats, "Repeating a CloudDrive2 call");
                tokio::time::sleep(delay).await;
                delay *= 2;
            }
            result => return result,
        }
    }
}

/// Answers one read request: the requested range clipped to the file, in
/// sequential messages of at most `read_piece` bytes. Returns the request's
/// `(offset, length)`.
async fn answer_read(peer: Peer, read: ReadRequest) -> Result<(u64, u64), Failure> {
    let end = read
        .offset
        .saturating_add(read.length)
        .min(peer.size)
        .max(read.offset);
    let piece = peer.settings.read_piece.max(1);
    let mut offset = read.offset;
    loop {
        let piece_end = end.min(offset.saturating_add(piece));
        let data = read_range(Arc::clone(&peer.path), offset, piece_end - offset)
            .await
            .map_err(|error| {
                Failure::Retryable(format!("Could not read {}: {error}", peer.path.display()))
            })?;
        let message = ReadData {
            upload_id: peer.upload_id.clone(),
            offset,
            data,
            lazy_read: read.lazy_read,
            is_last_chunk: piece_end >= peer.size,
        };
        let ack = repeat_transient(&peer.settings, || {
            peer.client.send_read_data(message.clone())
        })
        .await
        .map_err(|error| call_failure(&error, "send file data"))?;
        if !ack.success || ack.bytes_received != piece_end - offset {
            return Err(Failure::Retryable(format!(
                "CloudDrive2 did not accept the data at offset {offset}{}",
                suffix(&ack.error_message)
            )));
        }
        peer.acked.fetch_max(piece_end, Ordering::Relaxed);
        peer.activity.touch();
        peer.signs.fetch_add(1, Ordering::Relaxed);
        offset = piece_end;
        if offset >= end {
            return Ok((read.offset, read.length));
        }
    }
}

async fn read_range(path: Arc<Path>, offset: u64, len: u64) -> io::Result<Bytes> {
    tokio::task::spawn_blocking(move || {
        let len = usize::try_from(len).map_err(io::Error::other)?;
        let mut file = std::fs::File::open(&path)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut data = vec![0; len];
        // A file that shrank since the upload started fails here.
        file.read_exact(&mut data)?;
        Ok(Bytes::from(data))
    })
    .await
    .map_err(io::Error::other)?
}

/// Sets the flag when dropped, which stops a blocking hash run.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Hashes the file, reporting progress about once per progress interval, and
/// sends the final message.
async fn compute_hash(
    peer: Peer,
    key: HashKey,
    algorithm: HashAlgorithm,
) -> (HashKey, Result<HashProgress, Failure>) {
    let result = compute_and_send(&peer, key.0, algorithm).await;
    (key, result)
}

async fn compute_and_send(
    peer: &Peer,
    hash_type: HashType,
    algorithm: HashAlgorithm,
) -> Result<HashProgress, Failure> {
    let hashed = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let _stop_on_drop = StopOnDrop(Arc::clone(&stop));
    let mut task = {
        let path = Arc::clone(&peer.path);
        let hashed = Arc::clone(&hashed);
        tokio::task::spawn_blocking(move || {
            hash_file(
                &path,
                algorithm,
                |bytes| hashed.store(bytes, Ordering::Relaxed),
                || stop.load(Ordering::Relaxed),
            )
        })
    };
    let interval = peer.settings.progress_interval;
    let mut ticks = tokio::time::interval_at(Instant::now() + interval, interval);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut reported = 0;
    let joined = loop {
        tokio::select! {
            joined = &mut task => break joined,
            _ = ticks.tick() => {
                let bytes = hashed.load(Ordering::Relaxed);
                if bytes != reported {
                    reported = bytes;
                    // Hashing that moves on is activity whether or not
                    // CloudDrive2 takes the progress message, so a long hash
                    // never counts as a stalled upload.
                    peer.activity.touch();
                    let progress = peer.hash_message(hash_type, bytes, None, Vec::new());
                    if let Err(error) = peer.client.send_hash_progress(progress).await {
                        debug!(%error, "CloudDrive2 did not take hash progress");
                    }
                }
            }
        }
    };
    let output = match joined {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return Err(Failure::Retryable(format!(
                "Could not hash the file: {error}"
            )));
        }
        Err(error) => return Err(Failure::Retryable(format!("Hashing stopped: {error}"))),
    };
    if output.bytes_hashed != peer.size {
        return Err(Failure::Retryable(format!(
            "{} changed while it was hashed",
            peer.path.display()
        )));
    }
    let message = peer.hash_message(
        hash_type,
        output.bytes_hashed,
        Some(output.value),
        output.block_hashes,
    );
    deliver_hash(peer, &message).await?;
    Ok(message)
}

/// Sends a final hash message again, or a final message without a value.
async fn send_final(
    peer: Peer,
    key: HashKey,
    message: HashProgress,
) -> (HashKey, Result<HashProgress, Failure>) {
    let result = deliver_hash(&peer, &message).await.map(|()| message);
    (key, result)
}

async fn deliver_hash(peer: &Peer, message: &HashProgress) -> Result<(), Failure> {
    repeat_transient(&peer.settings, || {
        peer.client.send_hash_progress(message.clone())
    })
    .await
    .map_err(|error| call_failure(&error, "send a file hash"))?;
    peer.activity.touch();
    Ok(())
}

/// What cancelling an unfinished upload in CloudDrive2 needs. Holds nothing
/// of the job's context, so a spawned cleanup keeps no job log open.
#[derive(Clone)]
struct CleanupTarget {
    client: Client,
    upload_id: String,
    /// The upload's task key, once the task list showed it.
    key: Option<String>,
    dest: String,
    use_task_list: bool,
    timeout: Duration,
}

impl CleanupTarget {
    /// Ends the hash requests still open, cancels the upload, and removes its
    /// task: by key, or every task for the path when the key is unknown.
    async fn run(self, unanswered_hashes: Vec<HashProgress>) -> Result<(), String> {
        let timeout = self.timeout;
        let work = async move {
            for message in unanswered_hashes {
                if let Err(error) = self.client.send_hash_progress(message).await {
                    debug!(%error, "CloudDrive2 did not take the end of a hash request");
                }
            }
            let mut problems = Vec::new();
            if let Err(error) = self
                .client
                .control(&self.upload_id, UploadControl::Cancel)
                .await
            {
                problems.push(error.to_string());
            }
            if self.use_task_list {
                let keys = match self.key {
                    Some(key) => vec![key],
                    None => match self.client.upload_tasks().await {
                        Ok(tasks) => tasks
                            .into_iter()
                            .filter(|task| is_upload_to(task, &self.dest))
                            .map(|task| task.key)
                            .collect(),
                        Err(error) => {
                            problems.push(error.to_string());
                            Vec::new()
                        }
                    },
                };
                if let Err(error) = self.client.cancel_upload_tasks(&keys).await {
                    problems.push(error.to_string());
                }
            }
            if problems.is_empty() {
                Ok(())
            } else {
                Err(problems.join("; "))
            }
        };
        tokio::time::timeout(timeout, work)
            .await
            .unwrap_or_else(|_| Err(format!("no answer within {} s", timeout.as_secs())))
    }

    /// Only cancels the upload by its id, within the cleanup time limit.
    async fn cancel_upload(self) -> Result<(), String> {
        tokio::time::timeout(
            self.timeout,
            self.client.control(&self.upload_id, UploadControl::Cancel),
        )
        .await
        .map_err(|_| format!("no answer within {} s", self.timeout.as_secs()))?
        .map_err(|error| error.to_string())
    }
}

/// Cancels the upload in CloudDrive2 when the job's future is dropped while
/// the upload is unfinished: on a job timeout, a cancellation or shutdown.
struct CleanupGuard(Option<CleanupTarget>);

impl CleanupGuard {
    fn set_key(&mut self, key: &str) {
        if let Some(target) = &mut self.0 {
            target.key = Some(key.to_owned());
        }
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for CleanupGuard {
    fn drop(&mut self) {
        let Some(target) = self.0.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            warn!(
                upload_id = %target.upload_id,
                "No runtime to cancel an abandoned CloudDrive2 upload; the next upload to its path cancels it"
            );
            return;
        };
        // The task list is left alone: a retry of the job may already be
        // uploading to the same path when this runs.
        runtime.spawn(async move {
            let upload_id = target.upload_id.clone();
            if let Err(problem) = target.cancel_upload().await {
                warn!(%upload_id, %problem, "Could not cancel an abandoned CloudDrive2 upload");
            }
        });
    }
}
