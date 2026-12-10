//! The CloudDrive2 connection routes against a fake CloudDrive2: what
//! connecting saves, what it refuses, and that no answer carries the token.

use ::clouddrive2::fake::FakeServer;
use ::clouddrive2::{TokenInfo, TokenPermissions};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::support::{ClosedPort, Response, TestApp};

const STATUS: &str = "/api/tools/clouddrive2/status";
const CONNECT: &str = "/api/tools/clouddrive2/connect";
const DISCONNECT: &str = "/api/tools/clouddrive2/disconnect";

/// `POST` without a body, as the status and disconnect routes take it.
async fn post_empty(app: &TestApp, token: &str, path: &str) -> Response {
    app.send(Method::POST, path, Some(token), None).await
}

fn not_configured() -> Value {
    json!({ "configured": false, "server_url": null, "status": null })
}

async fn connect(app: &TestApp, token: &str, server_url: &str, api_token: &str) -> Response {
    app.post(
        CONNECT,
        token,
        &json!({ "server_url": server_url, "api_token": api_token }),
    )
    .await
}

/// The saved connection as stored, or `None` when none is saved.
async fn saved_connection(app: &TestApp) -> Option<Value> {
    let pool = app.database().await;
    let payload: Option<String> = sqlx::query_scalar(
        "SELECT payload FROM tool_credentials WHERE tool = 'clouddrive2' AND account_key = ''",
    )
    .fetch_optional(&pool)
    .await
    .expect("read the saved CloudDrive2 connection");
    pool.close().await;
    payload.map(|payload| serde_json::from_str(&payload).expect("a JSON payload"))
}

#[tokio::test]
async fn clouddrive2_connect_refuses_what_it_cannot_use_and_saves_nothing() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let fake = FakeServer::start()
        .await
        .expect("start the fake CloudDrive2");
    let fake_url = fake.url();
    let closed = ClosedPort::reserve();
    let closed_url = closed.url("");

    assert_eq!(
        post_empty(&app, &token, STATUS).await.ok(),
        not_configured()
    );

    // Unusable input is refused before CloudDrive2 is asked; error messages
    // never quote the URL, which may hold a password.
    let invalid = [
        ("ftp://127.0.0.1:19798", FakeServer::TOKEN),
        ("127.0.0.1:19798", FakeServer::TOKEN),
        (
            "http://admin:url-password@127.0.0.1:19798",
            FakeServer::TOKEN,
        ),
        ("http://127.0.0.1:19798/?a=1", FakeServer::TOKEN),
        (fake_url.as_str(), "  "),
    ];
    for (server_url, api_token) in invalid {
        let refused = connect(&app, &token, server_url, api_token).await;
        refused.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
        assert!(!refused.text.contains("url-password"), "{}", refused.text);
    }

    let unreachable = connect(&app, &token, &closed_url, FakeServer::TOKEN).await;
    unreachable.assert_error(StatusCode::BAD_GATEWAY, "CLOUDDRIVE2_UNREACHABLE");
    assert!(
        unreachable.body["details"]["reason"].is_string(),
        "{}",
        unreachable.text
    );

    let rejected = connect(&app, &token, &fake_url, "made-up-token").await;
    rejected.assert_error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "CLOUDDRIVE2_TOKEN_REJECTED",
    );
    assert_eq!(
        rejected.body["details"]["reason"], "CloudDrive2 rejected the API token",
        "{}",
        rejected.text
    );

    assert_eq!(
        post_empty(&app, &token, STATUS).await.ok(),
        not_configured()
    );
    assert_eq!(saved_connection(&app).await, None);
    assert_eq!(
        post_empty(&app, &token, DISCONNECT).await.ok(),
        not_configured()
    );

    app.shutdown().await;
}

#[tokio::test]
async fn clouddrive2_connect_saves_a_working_connection_without_returning_its_token() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let api_token = "e2e-clouddrive2-api-token";
    let fake = FakeServer::start()
        .await
        .expect("start the fake CloudDrive2");
    fake.set_token(api_token);
    let mut bodies = Vec::new();

    // A saved connection that cannot be read fails the check without
    // showing it, and connecting replaces it. The payload is a bare string,
    // which JSON error messages quote.
    app.run_sql(&format!(
        "INSERT INTO tool_credentials (tool, account_key, payload, created_at, updated_at) \
         VALUES ('clouddrive2', '', '\"{api_token}\"', 0, 0)"
    ))
    .await;
    let unreadable = post_empty(&app, &token, STATUS).await;
    unreadable.assert_error(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR");
    bodies.push(unreadable.text);

    let connected = connect(&app, &token, &fake.url(), api_token)
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(
        connected.body,
        json!({
            "configured": true,
            "server_url": fake.url(),
            "status": {
                "reachable": true,
                "error": null,
                "server_ready": true,
                "cd2_logged_in": true,
                "cd2_user": "fake***@example.com",
                "token_accepted": true,
                "token_name": "fake token",
                "token_root_dir": "/",
                "token_expires_in_secs": null,
                "permissions_known": true,
                "missing_permissions": [],
            },
        })
    );
    bodies.push(connected.text);
    let saved = saved_connection(&app).await.expect("a saved connection");
    assert_eq!(saved["server_url"], fake.url());
    let device_id = saved["device_id"].as_str().expect("a device id").to_owned();

    // The status checks CloudDrive2 again rather than repeating the last
    // answer.
    fake.set_token_info(Some(TokenInfo {
        friendly_name: "uploads".to_owned(),
        root_dir: String::new(),
        expires_in: Some(3600),
        permissions: Some(TokenPermissions {
            allow_list: true,
            allow_create_folder: true,
            allow_write: false,
            allow_get_transfer_tasks: true,
            allow_modify_transfer_tasks: true,
            allow_push_message: true,
        }),
    }));
    let status = post_empty(&app, &token, STATUS)
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(status.body["configured"], true);
    assert_eq!(status.body["server_url"], fake.url());
    let checked = &status.body["status"];
    assert_eq!(checked["token_name"], "uploads", "{checked}");
    assert_eq!(checked["token_root_dir"], "/", "{checked}");
    assert_eq!(checked["token_expires_in_secs"], 3600, "{checked}");
    assert_eq!(checked["missing_permissions"], json!(["allow_write"]));
    bodies.push(status.text);

    // A value CloudDrive2 does not describe as one of its API tokens is
    // still accepted when an authenticated call succeeds. The same server
    // in another spelling keeps the device id.
    fake.set_token_info(None);
    let other_spelling = format!(" {}/ ", fake.url());
    let reconnected = connect(&app, &token, &other_spelling, api_token)
        .await
        .expect_status(StatusCode::OK);
    let checked = &reconnected.body["status"];
    assert_eq!(checked["token_accepted"], true, "{checked}");
    assert_eq!(checked["permissions_known"], false, "{checked}");
    assert_eq!(checked["token_name"], Value::Null, "{checked}");
    assert_eq!(checked["missing_permissions"], json!([]), "{checked}");
    assert_eq!(reconnected.body["server_url"], fake.url());
    bodies.push(reconnected.text);
    let saved = saved_connection(&app).await.expect("a saved connection");
    assert_eq!(saved["device_id"], device_id.as_str());

    // Another server has never seen this device id.
    let other = FakeServer::start().await.expect("start another fake");
    other.set_token(api_token);
    let moved = connect(&app, &token, &other.url(), api_token)
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(moved.body["server_url"], other.url());
    bodies.push(moved.text);
    let saved = saved_connection(&app).await.expect("a saved connection");
    assert_eq!(saved["server_url"], other.url());
    assert_ne!(saved["device_id"], device_id.as_str());

    for _ in 0..2 {
        let disconnected = post_empty(&app, &token, DISCONNECT).await.ok();
        assert_eq!(disconnected, not_configured());
    }
    assert_eq!(
        post_empty(&app, &token, STATUS).await.ok(),
        not_configured()
    );
    assert_eq!(saved_connection(&app).await, None);

    for body in bodies {
        assert!(!body.contains(api_token), "{body}");
    }

    app.shutdown().await;
}
