//! The Telegram channel against a local fake Bot API, which each test points
//! its bot token at with the backend's API-base override.

use axum::http::header;
use axum::response::IntoResponse;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::support::{FakePlatform, LocalHttpServer, Seed, TestApp, WAIT, eventually, id_of};

/// A fake Bot API answering every `sendMessage` / `sendPhoto` / `editMessage*` like Telegram does.
async fn bot_api(status: u16, reply: Value) -> LocalHttpServer {
    let status = axum::http::StatusCode::from_u16(status).expect("valid status");
    LocalHttpServer::start_with(move |_, _| (status, axum::Json(reply.clone())).into_response())
        .await
}

fn sent_message() -> Value {
    json!({ "ok": true, "result": { "message_id": 1, "chat": { "id": -1001234567890_i64 } } })
}

/// A Telegram channel for `bot_token` whose messages go to `api`.
async fn telegram_channel(
    app: &TestApp,
    token: &str,
    api: &LocalHttpServer,
    bot_token: &str,
    chat_id: &str,
) -> String {
    telegram_channel_with(
        app,
        token,
        api,
        bot_token,
        json!({
            "bot_token": bot_token,
            "chat_id": chat_id,
            "parse_mode": "HTML",
            "min_priority": 5,
            "locale": "en",
            "enabled": true,
        }),
    )
    .await
}

async fn telegram_channel_with(
    app: &TestApp,
    token: &str,
    api: &LocalHttpServer,
    bot_token: &str,
    settings: Value,
) -> String {
    rust_srec::notification::channels::override_telegram_api_base(bot_token, &api.url(""));
    let response = app
        .post(
            "/api/notifications/channels",
            token,
            &json!({
                "name": "Telegram alerts",
                "channel_type": "Telegram",
                "settings": settings,
                // Live apps send the global route to a dead end; the fake API is local.
                "proxy_route": { "kind": "direct" },
            }),
        )
        .await
        .expect_status(StatusCode::CREATED);
    id_of(&response.body)
}

/// The UTF-16 span an entity marks in a message's text.
fn entity_text(message: &Value, entity: &Value) -> String {
    let units: Vec<u16> = message["text"]
        .as_str()
        .expect("message text")
        .encode_utf16()
        .collect();
    let offset = entity["offset"].as_u64().expect("entity offset") as usize;
    let length = entity["length"].as_u64().expect("entity length") as usize;
    String::from_utf16(&units[offset..offset + length]).expect("entity spans whole characters")
}

#[tokio::test]
async fn telegram_test_send_posts_the_message_for_the_chat_to_the_bot_api() {
    let api = bot_api(200, sent_message()).await;
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let bot_token = "4242:e2e-test-send-token";
    let channel = telegram_channel(&app, &token, &api, bot_token, "-1001234567890").await;

    app.test_send(&token, &channel)
        .await
        .expect_status(StatusCode::OK);

    let received = api.received();
    assert_eq!(received.len(), 1, "{received:?}");
    let request = &received[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, format!("/bot{bot_token}/sendMessage"));
    assert_eq!(request.header("content-type"), Some("application/json"));
    let message = request.json();
    assert_eq!(message["chat_id"], "-1001234567890");
    assert_eq!(message["link_preview_options"]["is_disabled"], true);
    let text = message["text"].as_str().expect("message text");
    assert!(
        text.starts_with("🚀 System started (vtest)\n\n"),
        "{message}"
    );
    assert!(
        text.contains("System initialized successfully (vtest)"),
        "{message}"
    );
    assert!(text.contains("• Version: vtest"), "{message}");
    assert!(text.ends_with("#system_startup"), "{message}");
    // Formatting rides in entities, never in parse_mode, so the text stays literal.
    assert!(message.get("parse_mode").is_none(), "{message}");
    let entities = message["entities"].as_array().expect("entities");
    assert!(!entities.is_empty(), "{message}");
    assert_eq!(entities[0]["type"], "bold");
    assert_eq!(
        entity_text(&message, &entities[0]),
        "System started (vtest)"
    );
    assert!(
        entities.iter().any(|e| e["type"] == "blockquote"),
        "{message}"
    );
    assert!(
        entities
            .iter()
            .any(|e| e["type"] == "code" && entity_text(&message, e) == "vtest"),
        "{message}"
    );
    assert!(message.get("message_thread_id").is_none(), "{message}");
    assert!(message.get("disable_notification").is_none(), "{message}");

    // Default forum topic fallback and silent-below-priority settings propagate from DB JSON.
    app.put(
        &format!("/api/notifications/channels/{channel}"),
        &token,
        &json!({
            "name": "Telegram alerts",
            "settings": {
                "bot_token": bot_token,
                "chat_id": "-1001234567890",
                "parse_mode": "HTML",
                "min_priority": 5,
                "locale": "en",
                "enabled": true,
                "message_thread_id": 99,
                "silent_below_priority": 8,
            },
        }),
    )
    .await
    .expect_status(StatusCode::OK);
    app.test_send(&token, &channel)
        .await
        .expect_status(StatusCode::OK);

    // Explicit `"none"` disables silent delivery while keeping topic routing intact.
    app.put(
        &format!("/api/notifications/channels/{channel}"),
        &token,
        &json!({
            "name": "Telegram alerts",
            "settings": {
                "bot_token": bot_token,
                "chat_id": "-1001234567890",
                "parse_mode": "HTML",
                "min_priority": 5,
                "locale": "en",
                "enabled": true,
                "message_thread_id": 99,
                "silent_below_priority": "none",
            },
        }),
    )
    .await
    .expect_status(StatusCode::OK);
    app.test_send(&token, &channel)
        .await
        .expect_status(StatusCode::OK);

    let received = api.received();
    assert_eq!(received.len(), 3, "{received:?}");
    let silent_msg = received[1].json();
    assert_eq!(silent_msg["message_thread_id"], 99);
    assert_eq!(silent_msg["disable_notification"], true);
    let audible_msg = received[2].json();
    assert_eq!(audible_msg["message_thread_id"], 99);
    assert!(
        audible_msg.get("disable_notification").is_none(),
        "{audible_msg}"
    );

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_online_event_reaches_the_configured_telegram_chat() {
    let fake = FakePlatform::start().await;
    let room = fake.room("telegram");
    room.set_live(room.live("Late night <b>speedruns</b>").category("Games"));
    let api = bot_api(200, sent_message()).await;
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let bot_token = "4343:e2e-stream-online-token";
    let channel = telegram_channel(&app, &token, &api, bot_token, "@srec_alerts").await;
    app.put(
        &format!("/api/notifications/channels/{channel}/subscriptions"),
        &token,
        &json!({ "events": ["stream_online"] }),
    )
    .await
    .expect_status(StatusCode::OK);

    app.create_enabled_streamer(&token, json!({ "name": "Runner", "url": room.url() }))
        .await;

    let received = eventually(WAIT, "the stream_online message", || async {
        let received = api.received();
        (!received.is_empty()).then_some(received)
    })
    .await;
    assert_eq!(received[0].path, format!("/bot{bot_token}/sendMessage"));
    let message = received[0].json();
    assert_eq!(message["chat_id"], "@srec_alerts");
    let text = message["text"].as_str().expect("message text");
    assert!(text.starts_with("🔴 Runner · Live\n\n"), "{message}");
    assert!(
        text.contains("Late night <b>speedruns</b>"),
        "the live title is sent literally: {message}"
    );
    assert!(text.contains("Games · fake"), "{message}");
    assert!(text.ends_with("#stream_online"), "{message}");
    assert_eq!(app.dead_end().attempts(), []);

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_session_card_uploads_cover_photo_and_edits_in_place_with_public_url_buttons() {
    let fake = FakePlatform::start().await;
    // Serve a minimal valid JPEG header (>12 bytes) as the stream cover image.
    let cover_server = LocalHttpServer::start_with(|_, _| {
        let jpeg: Vec<u8> = vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0xFF, 0xD9,
        ];
        ([(header::CONTENT_TYPE, "image/jpeg")], jpeg).into_response()
    })
    .await;
    let room = fake.room("livecard");
    room.set_live(
        room.live("Marathon run")
            .category("Speedrun")
            .cover(&cover_server.url("/cover.jpg")),
    );

    let api = bot_api(
        200,
        json!({ "ok": true, "result": { "message_id": 777, "chat": { "id": -100777_i64 } } }),
    )
    .await;
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;

    // Validate public_url validation & normalization on PATCH /api/config/global,
    // and enable private targets so the local test cover server is reachable.
    app.patch(
        "/api/config/global",
        &token,
        &json!({ "public_url": "ftp://invalid.example.com" }),
    )
    .await
    .expect_status(StatusCode::BAD_REQUEST);

    let updated_global = app
        .patch(
            "/api/config/global",
            &token,
            &json!({
                "public_url": "https://srec.example.com/",
                "stream_proxy_allow_private_targets": true,
            }),
        )
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(
        updated_global.body["public_url"],
        "https://srec.example.com"
    );

    let bot_token = "4545:e2e-live-card-token";
    let channel = telegram_channel_with(
        &app,
        &token,
        &api,
        bot_token,
        json!({
            "bot_token": bot_token,
            "chat_id": "-100777",
            "style": "card",
            "min_priority": 2,
            "locale": "en",
            "enabled": true,
            "session_live_card": true,
            "send_cover_photo": true,
            "show_action_buttons": true,
            "message_thread_id": 99,
            "topic_routes": { "stream": 123 },
            "silent_below_priority": 5,
        }),
    )
    .await;
    app.put(
        &format!("/api/notifications/channels/{channel}/subscriptions"),
        &token,
        &json!({
            "events": [
                "stream_online",
                "download_started",
                "download_completed",
                "stream_offline",
            ]
        }),
    )
    .await
    .expect_status(StatusCode::OK);

    app.create_enabled_streamer(&token, json!({ "name": "Ace", "url": room.url() }))
        .await;

    // Wait for the initial sendPhoto, then feed media and end the broadcast.
    let initial = eventually(WAIT, "initial sendPhoto live card", || async {
        let reqs = api.received();
        reqs.iter()
            .find(|r| r.path.ends_with("/sendPhoto"))
            .cloned()
    })
    .await;
    let content_type = initial
        .header("content-type")
        .expect("multipart content-type");
    let boundary = content_type
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap_or_else(|| panic!("expected multipart boundary in {content_type}"));
    let body_text = String::from_utf8_lossy(&initial.body);
    assert!(
        body_text.contains("name=\"chat_id\"\r\n\r\n-100777\r\n"),
        "{body_text}"
    );
    assert!(
        body_text.contains("name=\"message_thread_id\"\r\n\r\n123\r\n"),
        "stream topic route applied: {body_text}"
    );
    assert!(
        body_text.contains("name=\"caption\"\r\n\r\n"),
        "{body_text}"
    );
    assert!(
        body_text.contains("name=\"caption_entities\"\r\n\r\n["),
        "{body_text}"
    );
    assert!(
        body_text
            .contains("name=\"photo\"; filename=\"cover.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"),
        "{body_text}"
    );
    assert!(
        body_text.contains("https://srec.example.com/sessions/"),
        "inline Web UI session button attached: {body_text}"
    );
    assert!(
        !body_text.contains("name=\"disable_notification\""),
        "Normal priority stream_online alerts with sound"
    );
    assert!(
        body_text.ends_with(&format!("--{boundary}--\r\n")),
        "missing RFC 7578 closing boundary: {body_text}"
    );

    room.wait_for_media_connection(1).await;
    room.broadcast_ends(2);

    // Subsequent session events edit message 777's caption in place instead of posting new messages.
    let edited = eventually(WAIT, "stream_offline live card edit", || async {
        let reqs = api.received();
        let last_edit = reqs
            .iter()
            .rev()
            .find(|r| r.path.ends_with("/editMessageCaption"))
            .cloned()?;
        let json = last_edit.json();
        let caption = json["caption"].as_str()?;
        (caption.contains("#stream_offline") || caption.contains("Archived"))
            .then_some((reqs, json))
    })
    .await;

    let (all_reqs, final_edit) = edited;
    assert_eq!(final_edit["chat_id"], "-100777");
    assert_eq!(final_edit["message_id"], 777);
    assert!(
        all_reqs.iter().all(|r| !r.path.ends_with("/sendMessage")),
        "healthy session lifecycle must stay inside one live card: {:?}",
        all_reqs.iter().map(|r| &r.path).collect::<Vec<_>>()
    );
    assert_eq!(
        all_reqs
            .iter()
            .filter(|r| r.path.ends_with("/sendPhoto"))
            .count(),
        1
    );

    // Clearing public_url via empty string succeeds and returns null.
    let cleared = app
        .patch("/api/config/global", &token, &json!({ "public_url": "" }))
        .await
        .expect_status(StatusCode::OK);
    assert!(cleared.body["public_url"].is_null(), "{}", cleared.body);

    app.shutdown().await;
}

#[tokio::test]
async fn a_bot_api_error_fails_the_test_send_without_echoing_the_bot_token_or_reply() {
    let api = bot_api(
        400,
        json!({ "ok": false, "error_code": 400, "description": "Bad Request: chat not found" }),
    )
    .await;
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let bot_token = "4444:e2e-private-bot-token";
    let channel = telegram_channel(&app, &token, &api, bot_token, "-1009999").await;

    let response = app
        .test_send(&token, &channel)
        .await
        .expect_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.error_code(), Some("INTERNAL_ERROR"));
    for leaked in ["e2e-private-bot-token", "chat not found", "-1009999"] {
        assert!(
            !response.text.contains(leaked),
            "the error echoes {leaked}: {}",
            response.text
        );
    }
    assert_eq!(api.received().len(), 1, "a 400 is not retried");

    app.shutdown().await;
}
