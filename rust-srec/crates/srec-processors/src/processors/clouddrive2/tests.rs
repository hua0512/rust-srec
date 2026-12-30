//! The processor against the fake CloudDrive2 server, through `process`.

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use ::clouddrive2::fake::{Call, FakeServer, Gate, Rpc, UploadPlan};
use ::clouddrive2::{Code, HashProgress, HashType, UploadOperator, UploadStatus, UploadTask};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::clouddrive2::Connection;
use crate::processors::test_utils::context_with_failed_part;
use crate::processors::traits::{JobLogSink, UploadItemStatus};
use srec_core::domain::processor::{JobProgressUpdate, ProgressReporter, SkipReason};

/// Bound on every wait; the tests finish far sooner.
const WAIT: Duration = Duration::from_secs(20);
const DEST: &str = "/drive/rec/a.flv";

struct MemoryStore(Mutex<Option<Connection>>);

#[async_trait]
impl ConnectionStore for MemoryStore {
    async fn load(&self) -> Result<Option<Connection>> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn save(&self, connection: &Connection) -> Result<()> {
        *self.0.lock().unwrap() = Some(connection.clone());
        Ok(())
    }

    async fn clear(&self) -> Result<()> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}

fn settings() -> UploadSettings {
    UploadSettings {
        timeouts: Timeouts::uniform(Duration::from_secs(5)),
        listing_delay: Duration::from_millis(20),
        reconcile_after: Duration::from_millis(300),
        recheck_delay: Duration::from_millis(50),
        stall_timeout: Duration::from_secs(60),
        channel_idle: Duration::from_secs(60),
        reopen_backoff: Duration::from_millis(10),
        reopen_backoff_max: Duration::from_millis(100),
        channel_healthy_after: Duration::from_millis(500),
        retry_delay: Duration::from_millis(10),
        cleanup_timeout: Duration::from_secs(5),
        progress_interval: Duration::from_millis(50),
        read_piece: 16 * 1024,
    }
}

struct Fixture {
    fake: FakeServer,
    dir: tempfile::TempDir,
    processor: CloudDrive2Processor,
}

impl Fixture {
    async fn start() -> Self {
        Self::build(FakeServer::TOKEN, settings()).await
    }

    async fn with_token(token: &str) -> Self {
        Self::build(token, settings()).await
    }

    async fn with_settings(settings: UploadSettings) -> Self {
        Self::build(FakeServer::TOKEN, settings).await
    }

    async fn build(token: &str, settings: UploadSettings) -> Self {
        let fake = FakeServer::start().await.expect("start the fake server");
        fake.add_folder("/drive");
        let connection = Connection {
            server_url: fake.url(),
            api_token: token.to_owned(),
            device_id: "device-1".to_owned(),
        };
        let store = Arc::new(MemoryStore(Mutex::new(Some(connection))));
        Self {
            fake,
            dir: tempfile::tempdir().expect("temp dir"),
            processor: CloudDrive2Processor::with_store(store, settings),
        }
    }

    fn file(&self, name: &str, content: &[u8]) -> String {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content).expect("write the input");
        path.to_string_lossy().into_owned()
    }

    async fn process(
        &self,
        input: &ProcessorInput,
        ctx: &ProcessorContext,
    ) -> Result<ProcessorOutput> {
        tokio::time::timeout(WAIT, self.processor.process(input, ctx))
            .await
            .expect("the job ends in time")
    }
}

fn input(files: &[&String], config: serde_json::Value) -> ProcessorInput {
    ProcessorInput {
        inputs: files.iter().map(|path| (*path).clone()).collect(),
        config: Some(config.to_string()),
        ..ProcessorInput::default()
    }
}

/// One attempt per job run, so a failure returns at once.
fn config() -> serde_json::Value {
    serde_json::json!({ "destination_root": "/drive/rec", "max_retries": 1 })
}

/// [`config`] with the source deleted after a confirmed upload.
fn delete_source_config() -> serde_json::Value {
    serde_json::json!({
        "destination_root": "/drive/rec",
        "max_retries": 1,
        "remove_source_after_upload": true,
    })
}

fn content(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 % 251) as u8).collect()
}

/// Waits until the fake has listed the upload's task: once before the upload
/// starts (orphan check) and once after.
async fn wait_until_listed(fake: &FakeServer) {
    assert!(
        fake.wait_until(WAIT, |fake| {
            !fake.uploads().is_empty() && fake.calls_to(Rpc::GetUploadFileList).len() >= 2
        })
        .await,
        "the upload is looked up in the task list"
    );
}

#[tokio::test]
async fn uploads_a_file_through_hash_and_read_requests() {
    let f = Fixture::start().await;
    let data = content(200 * 1024);
    let path = f.file("a.flv", &data);
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .hash(HashType::Md5, Some(64 * 1024))
            // Longer than `read_piece`: answered in sequential pieces.
            .read(0, 40 * 1024)
            // No longer than `read_piece`: one message per request.
            .read_all_parallel(12 * 1024, 2)
            .finish(),
    );

    let output = f
        .process(&input(&[&path], config()), &ProcessorContext::noop("full"))
        .await
        .expect("the upload succeeds");

    assert_eq!(f.fake.problems(), Vec::<String>::new());
    assert_eq!(output.succeeded_inputs, std::slice::from_ref(&path));
    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
    assert_eq!(output.uploads[0].remote_path.as_deref(), Some(DEST));
    assert_eq!(
        f.fake.entry(DEST).map(|entry| entry.size),
        Some(data.len() as u64)
    );
    assert!(f.fake.calls().contains(&Call::CreateFolder {
        parent: "/drive".to_owned(),
        name: "rec".to_owned(),
    }));
    let answers: Vec<(u64, u64)> = f
        .fake
        .calls_to(Rpc::RemoteReadData)
        .into_iter()
        .filter_map(|call| match call {
            Call::RemoteReadData {
                offset, data_len, ..
            } => Some((offset, data_len)),
            _ => None,
        })
        .collect();
    const KIB: u64 = 1024;
    assert_eq!(
        answers[..3],
        [(0, 16 * KIB), (16 * KIB, 16 * KIB), (32 * KIB, 8 * KIB)],
        "the long request is answered in pieces: {answers:?}"
    );
    // The 200 KiB file in 12 KiB requests.
    assert_eq!(answers.len(), 3 + 17, "{answers:?}");
}

#[tokio::test]
async fn instant_upload_finishes_on_a_hash_alone() {
    let f = Fixture::start().await;
    let data = content(300 * 1024);
    let path = f.file("a.flv", &data);
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .hash(HashType::PikPakSha1, None)
            .finish(),
    );
    let (progress_tx, mut progress) = mpsc::channel::<JobProgressUpdate>(1024);
    let (log_tx, _logs) = mpsc::channel(1024);
    let ctx = ProcessorContext::new(
        "instant",
        ProgressReporter::new("instant", progress_tx),
        JobLogSink::new(log_tx, Arc::default()),
        CancellationToken::new(),
    );

    let output = f
        .process(&input(&[&path], config()), &ctx)
        .await
        .expect("the upload succeeds");

    assert_eq!(f.fake.problems(), Vec::<String>::new());
    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
    assert!(f.fake.calls_to(Rpc::RemoteReadData).is_empty());
    let last = std::iter::from_fn(|| progress.try_recv().ok())
        .last()
        .expect("progress reports");
    assert_eq!(last.snapshot.bytes_done, Some(data.len() as u64));
    assert_eq!(last.snapshot.percent, Some(100.0));
}

#[tokio::test]
async fn delete_source_removes_uploaded_files_and_keeps_skipped_ones() {
    let f = Fixture::start().await;
    let uploaded = f.file("a.flv", &content(1000));
    let existing = f.file("b.flv", &content(500));
    f.fake.add_file("/drive/rec/b.flv", 500);
    // The fake lists a folder two entries per reply, sorted by path, so these
    // two fill the first reply and b.flv arrives in a later one.
    f.fake.add_file("/drive/rec/0-older.flv", 10);
    f.fake.add_file("/drive/rec/1-older.flv", 20);

    let output = f
        .process(
            &input(&[&uploaded, &existing], delete_source_config()),
            &ProcessorContext::noop("delete-source"),
        )
        .await
        .expect("the job succeeds");

    assert!(
        !Path::new(&uploaded).exists(),
        "the uploaded file is removed"
    );
    assert!(Path::new(&existing).exists(), "the skipped file is kept");
    assert_eq!(output.outputs, std::slice::from_ref(&existing));
    assert_eq!(output.skipped_inputs.len(), 1);
    assert_eq!(output.skipped_inputs[0].path, existing);
    assert_eq!(
        output.skipped_inputs[0].reason,
        SkipReason::UnchangedOnRemote
    );
    assert_eq!(
        f.fake.calls_to(Rpc::StartRemoteUpload),
        [Call::StartRemoteUpload {
            path: DEST.to_owned(),
            size: 1000,
            client_can_calculate_hashes: true,
        }]
    );
}

/// The removal shared by the netdisk uploaders spares a failed part's file.
#[tokio::test]
async fn delete_source_keeps_an_uploaded_file_of_a_failed_part() {
    let f = Fixture::start().await;
    let data = content(1000);
    let path = f.file("a.flv", &data);
    f.fake
        .plan_upload(DEST, UploadPlan::new().content(data).read(0, 1000).finish());

    let output = f
        .process(
            &input(&[&path], delete_source_config()),
            &context_with_failed_part(&[&path]),
        )
        .await
        .expect("the job succeeds");

    assert!(Path::new(&path).exists());
    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
    assert_eq!(output.outputs, std::slice::from_ref(&path));
}

/// A status CloudDrive2 sends late for an upload that has ended says nothing
/// about the upload now running.
#[tokio::test]
async fn late_status_of_an_earlier_upload_does_not_settle_the_next_file() {
    let f = Fixture::start().await;
    let first = f.file("a.flv", &content(1000));
    let second_data = content(2000);
    let second = f.file("b.flv", &second_data);
    f.fake.plan_upload(
        "/drive/rec/b.flv",
        UploadPlan::new()
            .content(second_data)
            .read(0, 100)
            .earlier_status(DEST, UploadStatus::Finish)
            .fail(UploadStatus::Error, "made-up drive failure"),
    );

    let output = f
        .process(
            &input(&[&first, &second], delete_source_config()),
            &ProcessorContext::noop("late-status"),
        )
        .await
        .expect("the job reports each file");

    assert_eq!(output.succeeded_inputs, std::slice::from_ref(&first));
    assert!(
        matches!(
            output.failed_inputs.as_slice(),
            [(path, error)] if *path == second && error.contains("made-up drive failure")
        ),
        "{:?}",
        output.failed_inputs
    );
    assert!(
        Path::new(&second).exists(),
        "the failed file's source is kept"
    );
    assert_eq!(f.fake.problems(), Vec::<String>::new());
}

#[tokio::test]
async fn same_name_file_of_another_size_fails_without_retry() {
    let f = Fixture::start().await;
    let path = f.file("a.flv", &content(1000));
    f.fake.add_file(DEST, 999);

    let error = f
        .process(&input(&[&path], config()), &ProcessorContext::noop("size"))
        .await
        .expect_err("the existing file is not replaced");

    assert!(error.is_non_retryable_step_error(), "{error}");
    let message = error.to_string();
    assert!(
        message.contains("999") && message.contains("1000"),
        "{message}"
    );
    assert!(f.fake.calls_to(Rpc::StartRemoteUpload).is_empty());
}

#[tokio::test]
async fn read_only_drive_fails_without_retry_before_uploading() {
    let f = Fixture::start().await;
    f.fake.add_folder("/115");
    f.fake.set_read_only("/115", true);
    let path = f.file("a.flv", &content(1000));
    let config = serde_json::json!({ "destination_root": "/115/rec", "max_retries": 1 });

    let error = f
        .process(
            &input(&[&path], config),
            &ProcessorContext::noop("read-only"),
        )
        .await
        .expect_err("a read-only drive takes no uploads");

    assert!(error.is_non_retryable_step_error(), "{error}");
    let message = error.to_string();
    assert!(
        message.contains("115") && message.contains("read-only"),
        "{message}"
    );
    assert!(f.fake.calls_to(Rpc::StartRemoteUpload).is_empty());
}

#[tokio::test]
async fn earlier_task_at_the_destination_is_cancelled_before_the_upload_starts() {
    let f = Fixture::start().await;
    let path = f.file("a.flv", &content(1000));
    f.fake.add_task(UploadTask {
        key: "orphan-1".to_owned(),
        dest_path: DEST.to_owned(),
        size: 1000,
        transferred_bytes: 400,
        status: UploadStatus::Transfer,
        error_message: String::new(),
        operator: UploadOperator::RemoteUpload,
    });

    let output = f
        .process(
            &input(&[&path], config()),
            &ProcessorContext::noop("orphan"),
        )
        .await
        .expect("the upload succeeds");

    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
    let calls = f.fake.calls();
    let cancelled = calls.iter().position(|call| {
        *call
            == Call::CancelUploadFiles {
                keys: vec!["orphan-1".to_owned()],
            }
    });
    let started = calls
        .iter()
        .position(|call| matches!(call, Call::StartRemoteUpload { .. }));
    assert!(
        cancelled.is_some() && cancelled < started,
        "the orphan is cancelled first: {calls:?}"
    );
}

#[tokio::test]
async fn failed_upload_is_removed_from_clouddrive2_and_retried() {
    let f = Fixture::start().await;
    let data = content(1000);
    let path = f.file("a.flv", &data);
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .read(0, 100)
            .fail(UploadStatus::Error, "the drive refused the part"),
    );
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .read_all(64 * 1024)
            .finish(),
    );
    let input = input(&[&path], config());

    let error = f
        .process(&input, &ProcessorContext::noop("error"))
        .await
        .expect_err("the first attempt fails");
    assert!(!error.is_non_retryable_step_error(), "{error}");
    assert_eq!(f.fake.tasks(), [], "the failed task is removed");

    let output = f
        .process(&input, &ProcessorContext::noop("error").with_retry(true))
        .await
        .expect("the retry uploads the file");
    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
    assert_eq!(f.fake.problems(), Vec::<String>::new());
}

/// After a `Finish` lost with the channel, the task is gone and the file is
/// in the folder. That is not proof enough to delete the source, so the file
/// is skipped and kept.
#[tokio::test]
async fn lost_finish_with_the_file_on_the_drive_skips_the_file_and_keeps_the_source() {
    let f = Fixture::start().await;
    let data = content(100 * 1024);
    let path = f.file("a.flv", &data);
    let gate = Gate::new();
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .read_all(32 * 1024)
            .wait(&gate)
            .drop_channel()
            .finish_silently(),
    );
    let input = input(&[&path], delete_source_config());
    let ctx = ProcessorContext::noop("lost-status");

    let (result, ()) = tokio::join!(f.process(&input, &ctx), async {
        wait_until_listed(&f.fake).await;
        gate.open();
    });

    let output = result.expect("the job succeeds");
    assert_eq!(output.uploads[0].status, UploadItemStatus::Skipped);
    assert!(Path::new(&path).exists(), "the source is kept");
    assert!(f.fake.calls_to(Rpc::RemoteUploadChannel).len() >= 2);
}

/// When the task list cannot be read before the upload starts, a listed
/// entry for the path cannot be told apart from one an earlier upload left,
/// so none is taken for this upload, not even a finished one whose file is on
/// the drive.
#[tokio::test]
async fn finished_entry_is_not_taken_for_the_upload_when_the_first_listing_failed() {
    let f = Fixture::with_settings(UploadSettings {
        stall_timeout: Duration::from_millis(600),
        ..settings()
    })
    .await;
    let data = content(1000);
    let path = f.file("a.flv", &data);
    f.fake.fail_times(
        Rpc::GetUploadFileList,
        Code::Unavailable,
        "made-up outage",
        1,
    );
    // CloudDrive2 drops this upload without a trace.
    f.fake
        .plan_upload(DEST, UploadPlan::new().content(data.clone()).vanish());
    let input = input(&[&path], delete_source_config());
    let ctx = ProcessorContext::noop("unknown-earlier");

    let (result, ()) = tokio::join!(f.process(&input, &ctx), async {
        assert!(
            f.fake
                .wait_until(WAIT, |fake| !fake.uploads().is_empty())
                .await
        );
        // An earlier upload to the same path, which the failed listing hid,
        // has finished.
        f.fake.add_task(UploadTask {
            key: "earlier-1".to_owned(),
            dest_path: DEST.to_owned(),
            size: 1000,
            transferred_bytes: 1000,
            status: UploadStatus::Finish,
            error_message: String::new(),
            operator: UploadOperator::RemoteUpload,
        });
        f.fake.add_file(DEST, 1000);
    });

    let error = result.expect_err("the upload is not confirmed");
    assert!(!error.is_non_retryable_step_error(), "{error}");
    assert!(Path::new(&path).exists(), "the source is kept");
}

/// A `Finish` read from the task list counts only once a listing of the
/// destination folder shows the file.
#[tokio::test]
async fn listed_finish_without_the_file_on_the_drive_is_not_an_upload() {
    let f = Fixture::start().await;
    let data = content(100 * 1024);
    let path = f.file("a.flv", &data);
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .read_all(32 * 1024)
            // The status goes out while no channel is open; the task stays
            // listed as finished, and no file appears.
            .drop_channel()
            .status(UploadStatus::Finish, ""),
    );

    let error = f
        .process(
            &input(&[&path], delete_source_config()),
            &ProcessorContext::noop("listed-finish"),
        )
        .await
        .expect_err("the upload is not confirmed");

    assert!(!error.is_non_retryable_step_error(), "{error}");
    assert!(Path::new(&path).exists(), "the source is kept");
}

/// One task listing that misses a running upload does not fail it: the
/// second look reads the task list again before the folder.
#[tokio::test]
async fn one_listing_without_the_upload_does_not_fail_it() {
    let f = Fixture::start().await;
    let data = content(1000);
    let path = f.file("a.flv", &data);
    let gate = Gate::new();
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .read(0, 100)
            .wait(&gate)
            .finish(),
    );
    let input = input(&[&path], config());
    let ctx = ProcessorContext::noop("unlisted-once");

    let (result, ()) = tokio::join!(f.process(&input, &ctx), async {
        let listings = |fake: &FakeServer| fake.calls_to(Rpc::GetUploadFileList).len();
        assert!(
            f.fake
                .wait_until(WAIT, |fake| {
                    listings(fake) >= 2 && !fake.calls_to(Rpc::RemoteReadData).is_empty()
                })
                .await
        );
        f.fake.hide_tasks(1);
        // The next idle check gets the empty listing; the second look follows.
        f.fake
            .wait_until(WAIT, |fake| {
                listings(fake) >= 4 || fake.uploads().first().is_some_and(|upload| upload.ended)
            })
            .await;
        gate.open();
    });

    let output = result.expect("the upload succeeds");
    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
}

/// An upload can finish while the task list and the folder are being checked.
/// Its status then waits on the channel and decides, not what the check shows.
#[tokio::test]
async fn status_that_arrives_during_a_check_settles_the_upload() {
    let f = Fixture::start().await;
    let data = content(1000);
    let path = f.file("a.flv", &data);
    let gate = Gate::new();
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .read(0, 100)
            .wait(&gate)
            .finish(),
    );
    let input = input(&[&path], delete_source_config());
    let ctx = ProcessorContext::noop("finish-during-check");

    let (result, ()) = tokio::join!(f.process(&input, &ctx), async {
        let listings = |fake: &FakeServer| fake.calls_to(Rpc::GetUploadFileList).len();
        assert!(
            f.fake
                .wait_until(WAIT, |fake| {
                    listings(fake) >= 2 && !fake.calls_to(Rpc::RemoteReadData).is_empty()
                })
                .await
        );
        // Time to finish between the task list, which misses the upload, and
        // the folder, which then holds the file.
        f.fake.delay(Rpc::GetSubFiles, Duration::from_millis(300));
        let before = listings(&f.fake);
        f.fake.hide_tasks(1);
        assert!(
            f.fake
                .wait_until(WAIT, |fake| listings(fake) > before)
                .await
        );
        gate.open();
    });

    let output = result.expect("the upload succeeds");
    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
    assert!(!Path::new(&path).exists(), "the source is deleted");
}

/// CloudDrive2 has nothing to send while rust-srec hashes, so a hash that
/// takes longer than the idle limit does not make the channel look dead.
#[tokio::test]
async fn hash_longer_than_the_idle_limit_does_not_reopen_the_channel() {
    let f = Fixture::with_settings(UploadSettings {
        // The limit applies again once the hash is answered, so it has to
        // exceed the time that a busy machine takes to send the final status.
        channel_idle: Duration::from_secs(1),
        ..settings()
    })
    .await;
    let data = content(200 * 1024);
    let path = f.file("a.flv", &data);
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .hash(HashType::Md5, Some(64 * 1024))
            .finish(),
    );
    // The final hash reaches the server after the idle limit.
    f.fake
        .delay(Rpc::RemoteHashProgress, Duration::from_millis(1500));

    let output = f
        .process(
            &input(&[&path], config()),
            &ProcessorContext::noop("slow-hash"),
        )
        .await
        .expect("the upload succeeds");

    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
    assert_eq!(f.fake.calls_to(Rpc::RemoteUploadChannel).len(), 1);
}

/// CloudDrive2 repeats, on the channel that replaces a lost one, the
/// requests still open. A hash request the processor has answered before is
/// answered once more with the kept result, without hashing the file again.
#[tokio::test]
async fn hash_requested_again_on_a_new_channel_is_answered_once_with_the_kept_result() {
    let f = Fixture::with_settings(UploadSettings {
        // Hashing for longer than this sends progress messages, which would
        // show the file being hashed again.
        progress_interval: Duration::from_millis(1),
        ..settings()
    })
    .await;
    // Hashing reports progress per MiB read.
    let data = content(2 * 1024 * 1024 + 1);
    let path = f.file("a.flv", &data);
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .hash(HashType::Md5, Some(64 * 1024))
            .drop_channel()
            // Asked while no channel is open, so only the new channel
            // delivers it.
            .hash(HashType::Md5, Some(64 * 1024))
            .finish(),
    );

    let output = f
        .process(
            &input(&[&path], config()),
            &ProcessorContext::noop("asked-again"),
        )
        .await
        .expect("the upload succeeds");

    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
    assert_eq!(f.fake.problems(), Vec::<String>::new());
    assert_eq!(f.fake.calls_to(Rpc::RemoteUploadChannel).len(), 2);
    let messages: Vec<HashProgress> = f
        .fake
        .calls_to(Rpc::RemoteHashProgress)
        .into_iter()
        .filter_map(|call| match call {
            Call::RemoteHashProgress(progress) => Some(progress),
            _ => None,
        })
        .collect();
    let first_final = messages
        .iter()
        .position(|message| message.hash_value.is_some())
        .expect("a final hash message");
    assert_eq!(
        messages[first_final + 1..],
        [messages[first_final].clone()],
        "only the kept final message follows the first one"
    );
}

/// CloudDrive2 can take a read answer, end the upload, and still fail the
/// answer's reply. The upload's state then decides, not the failed reply.
#[tokio::test]
async fn failed_reply_to_a_read_answer_does_not_fail_an_upload_that_ended() {
    let f = Fixture::start().await;
    let data = content(1000);
    let path = f.file("a.flv", &data);
    let gate = Gate::new();
    f.fake.fail_replies(
        Rpc::RemoteReadData,
        Code::Internal,
        "made-up proxy error",
        1,
    );
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .wait(&gate)
            .read(0, 1000)
            // The `Finish` is lost on a silent channel.
            .stall_channel()
            .finish(),
    );
    let input = input(&[&path], delete_source_config());
    let ctx = ProcessorContext::noop("lost-reply");

    let (result, ()) = tokio::join!(f.process(&input, &ctx), async {
        wait_until_listed(&f.fake).await;
        gate.open();
    });

    let output = result.expect("the job succeeds");
    assert_eq!(output.uploads[0].status, UploadItemStatus::Skipped);
    assert!(Path::new(&path).exists(), "the source is kept");
}

/// The reconcile rule accepts a file only with the local size. (A same-name
/// file already there when the attempt started never reaches it: the
/// same-name check skips or fails that file before an upload starts.)
#[tokio::test]
async fn vanished_upload_is_not_settled_by_a_same_name_file_of_another_size() {
    let f = Fixture::start().await;
    let data = content(100 * 1024);
    let path = f.file("a.flv", &data);
    let gate = Gate::new();
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .read_all(32 * 1024)
            .wait(&gate)
            .drop_channel()
            .vanish(),
    );
    let input = input(&[&path], delete_source_config());
    let ctx = ProcessorContext::noop("vanished");

    let (result, ()) = tokio::join!(f.process(&input, &ctx), async {
        wait_until_listed(&f.fake).await;
        f.fake.add_file(DEST, data.len() as u64 + 1);
        gate.open();
    });

    let error = result.expect_err("the upload is not confirmed");
    assert!(!error.is_non_retryable_step_error(), "{error}");
    assert!(Path::new(&path).exists(), "the source is kept");
}

#[tokio::test]
async fn dropping_the_job_cancels_its_upload_in_clouddrive2() {
    let f = Fixture::start().await;
    let data = content(1000);
    let path = f.file("a.flv", &data);
    let never = Gate::new();
    f.fake.plan_upload(
        DEST,
        UploadPlan::new()
            .content(data.clone())
            .read(0, 100)
            .wait(&never)
            .finish(),
    );
    let input = input(&[&path], config());
    let ctx = ProcessorContext::noop("dropped");

    let mut job = Box::pin(f.processor.process(&input, &ctx));
    tokio::select! {
        result = &mut job => panic!("the upload must still be running: {result:?}"),
        answered = f.fake.wait_until(WAIT, |fake| !fake.calls_to(Rpc::RemoteReadData).is_empty()) => {
            assert!(answered, "the upload is running");
        }
    }
    drop(job);

    let upload_id = f.fake.uploads()[0].upload_id.clone();
    let cancel = Call::RemoteUploadControl { upload_id };
    assert!(
        f.fake
            .wait_until(WAIT, |fake| {
                fake.calls().contains(&cancel) && fake.tasks().is_empty()
            })
            .await,
        "the upload is cancelled: {:?}",
        f.fake.calls()
    );
}

#[tokio::test]
async fn rejected_api_token_fails_the_job_without_retry() {
    let token = "made-up-token";
    let f = Fixture::with_token(token).await;
    let path = f.file("a.flv", &content(1000));

    let error = f
        .process(&input(&[&path], config()), &ProcessorContext::noop("token"))
        .await
        .expect_err("the token is rejected");

    assert!(error.is_non_retryable_step_error(), "{error}");
    assert!(!error.to_string().contains(token), "{error}");
    assert!(f.fake.calls_to(Rpc::StartRemoteUpload).is_empty());
}

#[tokio::test]
async fn clouddrive2_without_remote_upload_fails_the_job_without_retry() {
    let f = Fixture::start().await;
    let path = f.file("a.flv", &content(1000));
    f.fake.fail(
        Rpc::RemoteUploadChannel,
        Code::Unimplemented,
        "unknown method",
    );

    let error = f
        .process(
            &input(&[&path], config()),
            &ProcessorContext::noop("old-version"),
        )
        .await
        .expect_err("this CloudDrive2 cannot take remote uploads");

    assert!(error.is_non_retryable_step_error(), "{error}");
    assert!(error.to_string().contains("update CloudDrive2"), "{error}");
    assert!(f.fake.calls_to(Rpc::StartRemoteUpload).is_empty());
}
