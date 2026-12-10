//! The processor against the fake CloudDrive2 server, through `process`.

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use ::clouddrive2::fake::{Call, FakeServer, Gate, Rpc, UploadPlan};
use ::clouddrive2::{HashType, UploadControl, UploadOperator, UploadStatus, UploadTask};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::clouddrive2::Connection;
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
        retry_delay: Duration::from_millis(10),
        cleanup_timeout: Duration::from_secs(5),
        progress_interval: Duration::from_millis(50),
        read_split_above: 64 * 1024,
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
        Self::with_token(FakeServer::TOKEN).await
    }

    async fn with_token(token: &str) -> Self {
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
            processor: CloudDrive2Processor::with_store(store, settings()),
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
            // Longer than `read_split_above`: answered in `read_piece` messages.
            .read(0, 130 * 1024)
            .read_all_parallel(64 * 1024, 2)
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
    let pieces = f
        .fake
        .calls_to(Rpc::RemoteReadData)
        .into_iter()
        .filter(|call| matches!(call, Call::RemoteReadData { offset, data_len, .. } if *offset < 130 * 1024 && *data_len == 16 * 1024))
        .count();
    assert!(pieces >= 8, "the long request is split: {pieces} pieces");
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
    let config = serde_json::json!({
        "destination_root": "/drive/rec",
        "max_retries": 1,
        "remove_source_after_upload": true,
    });

    let output = f
        .process(
            &input(&[&uploaded, &existing], config),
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

#[tokio::test]
async fn lost_finish_after_a_channel_drop_is_found_in_the_destination_folder() {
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
    let input = input(&[&path], config());
    let ctx = ProcessorContext::noop("lost-status");

    let (result, ()) = tokio::join!(f.process(&input, &ctx), async {
        wait_until_listed(&f.fake).await;
        gate.open();
    });

    let output = result.expect("the upload counts as done");
    assert_eq!(output.uploads[0].status, UploadItemStatus::Completed);
    assert_eq!(output.uploads[0].remote_path.as_deref(), Some(DEST));
    assert!(f.fake.calls_to(Rpc::RemoteUploadChannel).len() >= 2);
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
    let config = serde_json::json!({
        "destination_root": "/drive/rec",
        "max_retries": 1,
        "remove_source_after_upload": true,
    });
    let input = input(&[&path], config);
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
    let cancel = Call::RemoteUploadControl {
        upload_id,
        control: Some(UploadControl::Cancel),
    };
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
