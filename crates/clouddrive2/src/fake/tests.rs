//! Checks that the fake enforces what other crates' tests rely on.

use std::num::NonZeroU64;
use std::time::Duration;

use bytes::Bytes;

use super::*;
use crate::{ChannelMessage, ChannelRequest, Client, ReadData, Timeouts, UploadChannel};

const WAIT: Duration = Duration::from_secs(10);

async fn start() -> (FakeServer, Client) {
    let fake = FakeServer::start().await.expect("start the fake server");
    fake.add_folder("/drive");
    let client = fake.client().with_timeouts(Timeouts::uniform(WAIT));
    (fake, client)
}

async fn next(channel: &mut UploadChannel) -> ChannelMessage {
    tokio::time::timeout(WAIT, channel.message())
        .await
        .expect("a channel message in time")
        .expect("channel open")
        .expect("channel not ended")
}

async fn answer_read(
    client: &Client,
    upload_id: &str,
    content: &Bytes,
    offset: u64,
    data: Bytes,
) -> crate::ReadAck {
    let end = offset + data.len() as u64;
    client
        .send_read_data(ReadData {
            upload_id: upload_id.to_owned(),
            offset,
            data,
            lazy_read: false,
            is_last_chunk: end >= content.len() as u64,
        })
        .await
        .expect("read data")
}

fn status_of(message: &ChannelMessage) -> Option<(UploadStatus, &str)> {
    match &message.request {
        ChannelRequest::Status(change) => Some((change.status, change.error_message.as_str())),
        _ => None,
    }
}

#[tokio::test]
async fn answers_are_checked_against_the_expected_content() {
    let (fake, client) = start().await;
    let content = Bytes::from_static(b"0123456789");
    let block_size = 4;
    fake.plan_upload(
        "/drive/good.bin",
        UploadPlan::new()
            .content(content.clone())
            .hash(HashType::Md5, Some(block_size))
            .read_all(4)
            .finish(),
    );
    fake.plan_upload(
        "/drive/bad.bin",
        UploadPlan::new()
            .content(content.clone())
            .read_all(4)
            .finish(),
    );
    let mut channel = client.open_channel("device-1").await.expect("open");

    let upload_id = client
        .start_remote_upload("/drive/good.bin", 10)
        .await
        .expect("start");
    let ChannelRequest::Hash(request) = next(&mut channel).await.request else {
        panic!("expected a hash request");
    };
    let algorithm = HashAlgorithm::Md5 {
        block_size: NonZeroU64::new(block_size.into()),
    };
    assert_eq!(HashAlgorithm::for_request(&request, 10), Some(algorithm));
    let hashed = hash_reader(&content[..], algorithm, |_| {}, || false)
        .expect("hash")
        .expect("not cancelled");
    client
        .send_hash_progress(HashProgress {
            upload_id: upload_id.clone(),
            hash_type: HashType::Md5,
            bytes_hashed: 10,
            total_bytes: 10,
            hash_value: Some(hashed.value),
            block_hashes: hashed.block_hashes,
        })
        .await
        .expect("hash progress");
    loop {
        let message = next(&mut channel).await;
        match message.request {
            ChannelRequest::Read(read) => {
                let range = read.offset as usize..(read.offset + read.length).min(10) as usize;
                let ack = answer_read(
                    &client,
                    &upload_id,
                    &content,
                    read.offset,
                    content.slice(range),
                )
                .await;
                assert!(ack.success, "{ack:?}");
            }
            _ => {
                assert_eq!(status_of(&message), Some((UploadStatus::Finish, "")));
                break;
            }
        }
    }
    assert_eq!(fake.problems(), Vec::<String>::new());
    assert_eq!(
        fake.entry("/drive/good.bin").map(|entry| entry.size),
        Some(10)
    );
    assert!(fake.tasks().is_empty());

    let upload_id = client
        .start_remote_upload("/drive/bad.bin", 10)
        .await
        .expect("start");
    let ChannelRequest::Read(read) = next(&mut channel).await.request else {
        panic!("expected a read request");
    };
    let ack = answer_read(
        &client,
        &upload_id,
        &content,
        read.offset,
        Bytes::from_static(b"0123"),
    )
    .await;
    assert!(ack.success, "the first block is right: {ack:?}");
    let ChannelRequest::Read(read) = next(&mut channel).await.request else {
        panic!("expected a read request");
    };
    let ack = answer_read(
        &client,
        &upload_id,
        &content,
        read.offset,
        Bytes::from_static(b"XXXX"),
    )
    .await;
    assert!(!ack.success);
    let message = next(&mut channel).await;
    assert!(
        matches!(status_of(&message), Some((UploadStatus::Error, _))),
        "{message:?}"
    );
    assert_eq!(fake.problems().len(), 1, "{:?}", fake.problems());
    assert_eq!(fake.entry("/drive/bad.bin"), None);
    let tasks = fake.tasks();
    assert!(
        tasks.len() == 1 && tasks[0].status == UploadStatus::Error,
        "a failed upload stays listed: {tasks:?}"
    );
}

#[tokio::test]
async fn a_listed_task_blocks_its_path_until_cancelled() {
    let (fake, client) = start().await;
    fake.add_task(UploadTask {
        key: "orphan".to_owned(),
        dest_path: "/drive/a.bin".to_owned(),
        size: 3,
        transferred_bytes: 1,
        status: UploadStatus::Transfer,
        error_message: String::new(),
        operator: UploadOperator::RemoteUpload,
    });
    let mut channel = client.open_channel("device-1").await.expect("open");

    let blocked = client
        .start_remote_upload("/drive/a.bin", 3)
        .await
        .expect("start");
    let message = next(&mut channel).await;
    assert_eq!(message.upload_id, blocked);
    assert_eq!(
        status_of(&message),
        Some((UploadStatus::FatalError, BLOCKED_UPLOAD_MESSAGE))
    );

    let keys: Vec<String> = client
        .upload_tasks("a.bin")
        .await
        .expect("tasks")
        .into_iter()
        .map(|task| task.key)
        .collect();
    assert_eq!(keys.len(), 2, "the orphan and the failed upload: {keys:?}");
    client.cancel_upload_tasks(&keys).await.expect("cancel");
    assert!(fake.tasks().is_empty());

    let upload_id = client
        .start_remote_upload("/drive/a.bin", 3)
        .await
        .expect("start");
    let message = next(&mut channel).await;
    assert_eq!(message.upload_id, upload_id);
    assert!(
        matches!(message.request, ChannelRequest::Read(_)),
        "a free path is read: {message:?}"
    );
}

#[tokio::test]
async fn a_new_channel_replaces_the_old_and_repeats_open_requests() {
    let (fake, client) = start().await;
    let content = Bytes::from_static(b"abc");
    fake.plan_upload(
        "/drive/a.bin",
        UploadPlan::new()
            .content(content.clone())
            .read(0, 3)
            .finish(),
    );
    let mut first = client.open_channel("device-1").await.expect("open");
    let upload_id = client
        .start_remote_upload("/drive/a.bin", 3)
        .await
        .expect("start");
    let request = next(&mut first).await;

    let mut second = client.open_channel("device-1").await.expect("reopen");
    let error = tokio::time::timeout(WAIT, first.message())
        .await
        .expect("the old channel ends in time")
        .expect_err("replaced");
    assert_eq!(error.code(), Some(Code::Aborted));
    assert_eq!(next(&mut second).await, request);

    fake.drop_channel();
    let error = tokio::time::timeout(WAIT, second.message())
        .await
        .expect("the dropped channel ends in time")
        .expect_err("dropped");
    assert!(error.is_transient(), "{error:?}");
    let mut third = client.open_channel("device-1").await.expect("reopen");
    assert_eq!(next(&mut third).await, request);

    answer_read(&client, &upload_id, &content, 0, content.clone()).await;
    assert_eq!(
        status_of(&next(&mut third).await),
        Some((UploadStatus::Finish, ""))
    );
    assert_eq!(fake.problems(), Vec::<String>::new());
}
