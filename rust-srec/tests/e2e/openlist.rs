//! The AList/OpenList connection against a fake server: what connecting
//! refuses and saves, that no answer carries the token, and that a STRM step
//! signs its links to that server and no others.

use std::path::Path;

use axum::http::header;
use axum::response::IntoResponse;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::support::{ClosedPort, LocalHttpServer, Response, TestApp, inline, read_file};

const STATUS: &str = "/api/tools/openlist/status";
const CONNECT: &str = "/api/tools/openlist/connect";
const DISCONNECT: &str = "/api/tools/openlist/disconnect";

const API_TOKEN: &str = "openlist-e2e-api-token";
/// Accepted by the server's API as an administrator's login, but not the
/// token it verifies signatures with.
const LOGIN_TOKEN: &str = "e2e-login-token";

/// Answers the settings call as AList and OpenList do: a refusal comes with
/// HTTP status 200 too.
async fn fake_server() -> LocalHttpServer {
    LocalHttpServer::start_with(|_, request| {
        let known = matches!(
            request.header("authorization"),
            Some(API_TOKEN | LOGIN_TOKEN)
        );
        axum::Json(if known {
            json!({
                "code": 200,
                "message": "success",
                "data": { "key": "token", "value": API_TOKEN, "type": "string" },
            })
        } else {
            json!({ "code": 401, "message": "token is invalidated", "data": null })
        })
        .into_response()
    })
    .await
}

async fn post_empty(app: &TestApp, token: &str, path: &str) -> Response {
    app.send(Method::POST, path, Some(token), None).await
}

async fn connect(app: &TestApp, token: &str, server_url: &str, api_token: &str) -> Response {
    app.post(
        CONNECT,
        token,
        &json!({ "server_url": server_url, "api_token": api_token }),
    )
    .await
}

fn not_configured() -> Value {
    json!({ "configured": false, "server_url": null, "state": null, "error": null })
}

/// The link a STRM step writes for `content`.
async fn written_link(app: &TestApp, token: &str, content: &str) -> String {
    let video = app.write_output_file("openlist/rec/第1段 #1.mp4", "video");
    let library = app.output_path("openlist/library");
    let created = app
        .post(
            "/api/pipeline/create",
            token,
            &json!({
                "session_id": "session-e2e",
                "streamer_id": "streamer-e2e",
                "input_paths": [video],
                "dag": {
                    "name": "links",
                    "steps": [inline(
                        "links",
                        "strm",
                        json!({ "destination": library, "content": content }),
                        &[],
                    )],
                },
            }),
        )
        .await
        .expect_status(StatusCode::CREATED);
    let dag_id = created.body["pipeline_id"].as_str().expect("pipeline_id");
    let dag = app.settled_dag(token, dag_id).await;
    assert_eq!(dag["status"], "COMPLETED", "{content}: {dag}");
    assert!(!dag.to_string().contains("sign="), "{dag}");
    read_file(&Path::new(&library).join("第1段 #1.strm").to_string_lossy())
}

#[tokio::test]
async fn openlist_connection_is_verified_kept_secret_and_signs_only_its_own_links() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let server = fake_server().await;
    let server_url = server.url("");
    let own = format!("{server_url}/d/{{streamer}}/{{filename}}");
    let plain = format!("{server_url}/d/streamer-e2e/%E7%AC%AC1%E6%AE%B5%20%231.mp4");
    let mut bodies = Vec::new();

    // Nothing that cannot sign is saved.
    let refused = connect(&app, &token, "ftp://admin:url-password@nas", API_TOKEN).await;
    refused.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
    bodies.push(refused.text);
    for wrong in ["made-up-token", LOGIN_TOKEN] {
        let refused = connect(&app, &token, &server_url, wrong).await;
        refused.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "OPENLIST_TOKEN_REJECTED");
        bodies.push(refused.text);
    }
    let closed = ClosedPort::reserve();
    let other_site = LocalHttpServer::start(200, "<html></html>").await;
    let redirect_to = server_url.clone();
    let redirecting = LocalHttpServer::start_with(move |_, _| {
        let location = format!("{redirect_to}/api/admin/setting/get?key=token");
        (
            axum::http::StatusCode::FOUND,
            [(header::LOCATION, location)],
        )
            .into_response()
    })
    .await;
    for (url, reason) in [
        (closed.url(""), ""),
        (other_site.url(""), "HTTP 200"),
        (redirecting.url(""), server_url.as_str()),
    ] {
        let refused = connect(&app, &token, &url, API_TOKEN).await;
        refused.assert_error(StatusCode::BAD_GATEWAY, "OPENLIST_UNREACHABLE");
        let given = refused.body["details"]["reason"]
            .as_str()
            .expect("a reason");
        assert!(!given.is_empty() && given.contains(reason), "{given}");
        bodies.push(refused.text);
    }
    assert_eq!(
        post_empty(&app, &token, STATUS).await.ok(),
        not_configured()
    );
    assert_eq!(written_link(&app, &token, &own).await, plain);

    let connected = connect(&app, &token, &format!(" {server_url}/ "), API_TOKEN)
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(
        connected.body,
        json!({
            "configured": true,
            "server_url": server_url,
            "state": "connected",
            "error": null,
        })
    );
    bodies.push(connected.text);

    let signed = written_link(&app, &token, &own).await;
    let signature = signed
        .strip_prefix(&format!("{plain}?sign="))
        .unwrap_or_else(|| panic!("{signed}"));
    assert!(signature.ends_with("=:0"), "{signature}");
    // Another server's links and file paths stay as the template gives them.
    for content in ["https://media.example/d/a.mp4", "/mnt/d/a.mp4"] {
        assert_eq!(written_link(&app, &token, content).await, content);
    }

    // A saved token that the server has since replaced is reported.
    app.run_sql(
        "UPDATE tool_credentials SET payload = \
         json_set(payload, '$.api_token', 'replaced-token') WHERE tool = 'openlist'",
    )
    .await;
    let status = post_empty(&app, &token, STATUS).await;
    assert_eq!(status.body["state"], "token_rejected", "{}", status.text);
    bodies.push(status.text);

    // A saved connection that cannot be read stops the links that may need a
    // signature, and nothing quotes it. The payload is a bare string, which
    // JSON error messages quote.
    app.run_sql(&format!(
        "UPDATE tool_credentials SET payload = '\"{API_TOKEN}\"' WHERE tool = 'openlist'"
    ))
    .await;
    let unreadable = post_empty(&app, &token, STATUS).await;
    unreadable.assert_error(StatusCode::BAD_REQUEST, "BAD_REQUEST");
    bodies.push(unreadable.text);

    for _ in 0..2 {
        let disconnected = post_empty(&app, &token, DISCONNECT).await.ok();
        assert_eq!(disconnected, not_configured());
    }
    assert_eq!(written_link(&app, &token, &own).await, plain);

    for body in bodies {
        for secret in [API_TOKEN, LOGIN_TOKEN, "url-password", "replaced-token"] {
            assert!(!body.contains(secret), "{body}");
        }
    }

    app.shutdown().await;
}
