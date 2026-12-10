//! Checks that the fake enforces what other crates' tests rely on.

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
    fake.plan_upload(
        "/drive/bad.bin",
        UploadPlan::new()
            .content(content.clone())
            .read_all(4)
            .finish(),
    );
    let mut channel = client.open_channel("device-1").await.expect("open");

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
