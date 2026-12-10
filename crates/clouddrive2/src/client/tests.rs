use std::time::Duration;

use bytes::Bytes;

use super::*;
use crate::fake::{Call, FakeServer, Rpc, UploadPlan};
use crate::{ChannelRequest, Code, ReadRequest, StatusChange, UploadStatus};

const WAIT: Duration = Duration::from_secs(10);

async fn start() -> (FakeServer, Client) {
    let fake = FakeServer::start().await.expect("start the fake server");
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

fn status(status: UploadStatus) -> ChannelRequest {
    ChannelRequest::Status(StatusChange {
        status,
        error_message: String::new(),
    })
}

#[tokio::test]
async fn the_channel_delivers_messages_in_order() {
    let (fake, client) = start().await;
    let content = Bytes::from_static(b"abcdef");
    fake.add_file("/drive/old-1.flv", 1);
    fake.add_file("/drive/old-2.flv", 2);
    fake.plan_upload(
        "/drive/a.bin",
        UploadPlan::new()
            .content(content.clone())
            .status(UploadStatus::Inqueue, "")
            .read_all_parallel(2, 3)
            .finish(),
    );

    let mut channel = client.open_channel("device-1").await.expect("open");
    let upload_id = client
        .start_remote_upload("/drive/a.bin", content.len() as u64)
        .await
        .expect("start");
    assert_eq!(
        next(&mut channel).await.request,
        status(UploadStatus::Inqueue)
    );
    let mut reads = Vec::new();
    for offset in [0, 2, 4] {
        let message = next(&mut channel).await;
        assert_eq!(message.upload_id, upload_id);
        assert_eq!(
            message.request,
            ChannelRequest::Read(ReadRequest {
                offset,
                length: 2,
                lazy_read: false
            })
        );
        reads.push(offset);
    }
    for offset in reads {
        let end = offset + 2;
        let ack = client
            .send_read_data(ReadData {
                upload_id: upload_id.clone(),
                offset,
                data: content.slice(offset as usize..end as usize),
                lazy_read: false,
                is_last_chunk: end == content.len() as u64,
            })
            .await
            .expect("read data");
        assert!(ack.success && ack.bytes_received == 2, "{ack:?}");
    }
    assert_eq!(
        next(&mut channel).await.request,
        status(UploadStatus::Finish)
    );
    assert_eq!(fake.problems(), Vec::<String>::new());
    // Three entries take two replies.
    let listed: Vec<(String, u64)> = client
        .list_folder("/drive", true)
        .await
        .expect("list")
        .into_iter()
        .map(|entry| (entry.name, entry.size))
        .collect();
    assert_eq!(
        listed,
        [
            ("a.bin".to_owned(), 6),
            ("old-1.flv".to_owned(), 1),
            ("old-2.flv".to_owned(), 2)
        ]
    );
}

#[tokio::test]
async fn unimplemented_and_unauthenticated_calls_map_to_their_errors() {
    let (fake, client) = start().await;
    fake.fail(
        Rpc::RemoteUploadChannel,
        Code::Unimplemented,
        "unknown method",
    );
    let error = client
        .open_channel("device-1")
        .await
        .expect_err("unimplemented");
    assert!(error.is_unimplemented(), "{error:?}");
    assert_eq!(error.method(), Some("RemoteUploadChannel"));

    let wrong_token = Client::new(reqwest::Client::new(), fake.server_url(), "not-the-token")
        .expect("client")
        .with_timeouts(Timeouts::uniform(WAIT));
    let error = wrong_token
        .list_folder("/", false)
        .await
        .expect_err("rejected token");
    assert!(error.is_unauthenticated(), "{error:?}");
    // The public call goes without the token, so a wrong token cannot fail it.
    assert!(
        wrong_token
            .system_info()
            .await
            .expect("system info")
            .is_login
    );
}

#[tokio::test]
async fn upload_tasks_reads_every_page() {
    let (fake, client) = start().await;
    for index in 0..250 {
        fake.add_task(UploadTask {
            key: format!("key-{index}"),
            dest_path: format!("/drive/rec-{index}.flv"),
            size: 1,
            transferred_bytes: 0,
            status: UploadStatus::Transfer,
            error_message: String::new(),
            operator: UploadOperator::RemoteUpload,
        });
    }

    let tasks = client.upload_tasks().await.expect("tasks");
    let keys: Vec<String> = tasks.into_iter().map(|task| task.key).collect();
    let expected: Vec<String> = (0..250).map(|index| format!("key-{index}")).collect();
    assert_eq!(keys, expected);
    let pages: Vec<u32> = fake
        .calls_to(Rpc::GetUploadFileList)
        .into_iter()
        .map(|call| match call {
            // The text filter's meaning is undocumented, so it is never set.
            Call::GetUploadFileList {
                page_number,
                filter,
                operator: Some(UploadOperator::RemoteUpload),
                ..
            } if filter.is_empty() => page_number,
            other => panic!("unexpected call {other:?}"),
        })
        .collect();
    assert_eq!(pages, [0, 1, 2]);
}
