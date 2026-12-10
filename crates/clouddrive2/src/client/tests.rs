use std::time::Duration;

use super::*;
use crate::UploadStatus;
use crate::fake::{Call, FakeServer, Rpc};

const WAIT: Duration = Duration::from_secs(10);

async fn start() -> (FakeServer, Client) {
    let fake = FakeServer::start().await.expect("start the fake server");
    let client = fake.client().with_timeouts(Timeouts::uniform(WAIT));
    (fake, client)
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
