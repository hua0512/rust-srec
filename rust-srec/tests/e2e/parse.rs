//! URL parsing, offline only: every request here is refused or answered
//! before an extractor contacts a platform. BaiduPCS tool routes too.

use std::time::Duration;

use futures::StreamExt;
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::support::fake_danmu::FakeDanmu;
use crate::support::{
    FakePlatform, FlvLoop, Response, Seed, Socket, TestApp, WAIT, eventually, id_of, sorted_keys,
    with_query,
};

/// The caching and referrer headers every parse answer carries.
#[track_caller]
fn assert_private(response: &Response) {
    assert_eq!(
        response.header(reqwest::header::CACHE_CONTROL),
        Some("private, no-store")
    );
    assert_eq!(
        response.header(reqwest::header::REFERRER_POLICY),
        Some("no-referrer")
    );
}

/// Whether a URL no built-in extractor claims would fall back to an installed
/// Streamlink, which could then try to reach it. A binary that does not
/// answer in time counts as installed, so the parse that could reach it is
/// skipped. CI's plain test jobs have no Streamlink on `PATH`, so the
/// unsupported-URL answer is checked there; the tool-gated job, which
/// installs Streamlink, runs only ignored tests.
async fn streamlink_available() -> bool {
    let binary = std::env::var("STREAMLINK_PATH").unwrap_or_else(|_| "streamlink".to_string());
    let probe = tokio::process::Command::new(binary)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    match tokio::time::timeout(WAIT, probe).await {
        Ok(status) => status.is_ok_and(|status| status.success()),
        Err(_) => true,
    }
}

/// Posts to a parse route, which answers 200 with the outcome in the body
/// and the private headers.
async fn parse(app: &TestApp, token: &str, path: &str, body: Value) -> Value {
    let response = app.post(path, token, &body).await;
    let response = response.expect_status(StatusCode::OK);
    assert_private(&response);
    response.body
}

#[tokio::test]
async fn parse_validates_its_input_and_answers_privately() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    // A built-in platform URL; every request with it below is refused before
    // an extractor is created.
    const BILIBILI: &str = "https://live.bilibili.com/9100";

    for body in [
        json!({"url": BILIBILI, "cookies": "SESSDATA=1", "credential_id": "any"}),
        json!({"url": BILIBILI, "credential_id": "  "}),
        json!({"url": BILIBILI, "credential_id": "missing-profile"}),
        json!({"url": "http://203.0.113.7/live", "credential_id": "missing-profile"}),
    ] {
        let refused = app.post("/api/parse", &token, &body).await;
        refused.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
    }

    assert_eq!(
        parse(&app, &token, "/api/parse", json!({"url": ""})).await,
        json!({"success": false, "is_live": false, "media_info": null, "error": "URL cannot be empty", "danmu_handle": null})
    );
    app.post(
        "/api/parse/metadata",
        &token,
        &json!({"url": BILIBILI, "cookies": "SESSDATA=1", "credential_id": "any"}),
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
    assert_eq!(
        parse(&app, &token, "/api/parse/metadata", json!({"url": ""})).await,
        json!({
            "success": false,
            "is_live": false,
            "title": null,
            "artist": null,
            "artist_url": null,
            "cover_url": null,
            "error": "URL cannot be empty",
        })
    );

    if streamlink_available().await {
        eprintln!("Streamlink is installed; skipping the unsupported-URL parse");
    } else {
        let unsupported = json!({"url": "http://203.0.113.7/live"});
        // Only managed parses carry a playback handle, so the exact body
        // also pins that none is returned.
        assert_eq!(
            parse(&app, &token, "/api/parse", unsupported).await,
            json!({"success": false, "is_live": false, "media_info": null, "error": "Unsupported platform", "danmu_handle": null})
        );
    }

    // A batch over the limit is refused before any entry is parsed.
    let oversized: Vec<Value> = (0..101)
        .map(|index| json!({"url": format!("https://live.bilibili.com/{index}")}))
        .collect();
    let refused = app
        .post("/api/parse/batch", &token, &Value::Array(oversized))
        .await;
    refused.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
    // Entries fail one by one, in order, without failing the batch.
    let batch = json!([
        {"url": ""},
        {"url": BILIBILI, "cookies": "SESSDATA=1", "credential_id": "any"},
    ]);
    let entries = parse(&app, &token, "/api/parse/batch", batch).await;
    let entries = entries.as_array().expect("one response per entry");
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries[0]["success"], false);
    assert_eq!(entries[0]["error"], "URL cannot be empty");
    assert_eq!(entries[1]["success"], false);
    assert_eq!(
        entries[1]["error"],
        "credential_id and cookies are mutually exclusive"
    );

    // Resolve accepts only client-owned media, never a playback handle.
    let handle = app
        .post(
            "/api/parse/resolve",
            &token,
            &json!({"url": BILIBILI, "stream_info": {}, "playback_handle": "handle"}),
        )
        .await;
    assert_eq!(
        handle.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        handle.text
    );
    let empty = json!({"url": "", "stream_info": {}});
    assert_eq!(
        parse(&app, &token, "/api/parse/resolve", empty).await,
        json!({"success": false, "stream_info": null, "error": "URL cannot be empty"})
    );
    let malformed = json!({"url": BILIBILI, "stream_info": {"url": 5}});
    let invalid = parse(&app, &token, "/api/parse/resolve", malformed).await;
    assert_eq!(invalid["success"], false);
    assert!(
        invalid["error"]
            .as_str()
            .is_some_and(|error| error.starts_with("Invalid stream_info")),
        "{invalid}"
    );

    // With every selected account disabled, both parse routes find no
    // usable account and stop before extracting.
    app.select_disabled_account(&token, "platform-bilibili")
        .await;
    for path in ["/api/parse", "/api/parse/metadata"] {
        let refused = app.post(path, &token, &json!({"url": BILIBILI})).await;
        refused.assert_error(StatusCode::SERVICE_UNAVAILABLE, "CREDENTIAL_UNAVAILABLE");
        assert_eq!(
            refused.body["details"],
            json!({"reason": "profiles_disabled"})
        );
    }
    let effective = app
        .get(
            "/api/credentials/selection?scope_type=platform&scope_id=platform-bilibili&platform_id=platform-bilibili",
            &token,
        )
        .await
        .ok();
    assert_eq!(effective["unavailable_reason"], "profiles_disabled");

    // Re-enabling the profile clears stale candidate-wide unavailability
    // immediately without waiting for another execution.
    let profile = &effective["candidates"][0]["profile"];
    app.patch(
        &format!(
            "/api/credentials/profiles/{}",
            profile["id"].as_str().unwrap()
        ),
        &token,
        &json!({
            "expected_version": profile["version"],
            "enabled": true,
        }),
    )
    .await
    .ok();
    let recovered = app
        .get(
            "/api/credentials/selection?scope_type=platform&scope_id=platform-bilibili&platform_id=platform-bilibili",
            &token,
        )
        .await
        .ok();
    assert_eq!(recovered["unavailable_reason"], Value::Null);

    app.shutdown().await;
}

#[tokio::test]
async fn upload_tools_validate_requests_report_missing_binary_and_block_read_only() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;

    for body in [
        json!({"bduss": "  "}),
        json!({"cookies": "", "stoken": "only"}),
    ] {
        let refused = app.post("/api/tools/baidupcs/login", &token, &body).await;
        refused.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
    }
    let status = app
        .post(
            "/api/tools/baidupcs/status",
            &token,
            &json!({"binary_path": "/nonexistent/BaiduPCS-Go"}),
        )
        .await
        .ok();
    assert_eq!(status["resolved_binary_path"], "/nonexistent/BaiduPCS-Go");
    assert_eq!(status["binary_ok"], false);
    assert_eq!(status["logged_in"], false);
    assert_eq!(status["version"], Value::Null);
    assert_eq!(status["has_stored_credentials"], false);
    assert!(status["detail"].is_string(), "{status}");

    app.post(
        "/api/tools/aliyunpan/login/complete",
        &token,
        &json!({"session_id": "   "}),
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");

    app.post(
        "/api/tools/aliyunpan/login/complete",
        &token,
        &json!({"session_id": "nonexistent-session"}),
    )
    .await
    .assert_error(StatusCode::NOT_FOUND, "NOT_FOUND");

    app.post(
        "/api/tools/aliyunpan/login/cancel",
        &token,
        &json!({"session_id": "   "}),
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");

    let cancel_missing = app
        .post(
            "/api/tools/aliyunpan/login/cancel",
            &token,
            &json!({"session_id": "nonexistent-session"}),
        )
        .await
        .ok();
    assert_eq!(cancel_missing["cancelled"], false);

    app.post(
        "/api/tools/aliyunpan/drive",
        &token,
        &json!({"drive_id": "  "}),
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");

    let aliyun_status = app
        .post(
            "/api/tools/aliyunpan/status",
            &token,
            &json!({"binary_path": "/nonexistent/aliyunpan"}),
        )
        .await
        .ok();
    assert_eq!(
        aliyun_status["resolved_binary_path"],
        "/nonexistent/aliyunpan"
    );
    assert_eq!(aliyun_status["binary_ok"], false);
    assert_eq!(aliyun_status["busy"], false);
    assert_eq!(aliyun_status["logged_in"], false);
    assert_eq!(aliyun_status["version"], Value::Null);
    assert!(aliyun_status["detail"].is_string(), "{aliyun_status}");

    // The tool routes run a local binary or reach CloudDrive2, so a
    // read-only key may not call them.
    let read_only = app
        .create_api_key(&token, "Dashboard", "read_only")
        .await
        .raw;
    for path in [
        "/api/tools/baidupcs/status",
        "/api/tools/baidupcs/login",
        "/api/tools/aliyunpan/status",
        "/api/tools/aliyunpan/login/start",
        "/api/tools/clouddrive2/status",
        "/api/tools/clouddrive2/connect",
    ] {
        let refused = app
            .post(
                path,
                &read_only,
                &json!({"binary_path": "/nonexistent/tool"}),
            )
            .await;
        refused.assert_error(StatusCode::FORBIDDEN, "API_KEY_READ_ONLY");
    }

    // FFmpeg capability discovery probes the local binary, so read-only keys
    // are refused while full-access callers receive and reuse the cached probe.
    for path in [
        "/api/tools/ffmpeg/capabilities",
        "/api/tools/ffmpeg/playback",
    ] {
        let refused = app.get(path, &read_only).await;
        refused.assert_error(StatusCode::FORBIDDEN, "API_KEY_READ_ONLY");
    }

    let caps = app
        .get("/api/tools/ffmpeg/capabilities", &token)
        .await
        .expect_status(StatusCode::OK);
    assert!(caps.body["ffmpeg_path"].is_string(), "{}", caps.text);
    assert!(caps.body["available"].is_boolean(), "{}", caps.text);
    assert!(caps.body["software_encoders"].is_array(), "{}", caps.text);
    assert!(
        caps.body["hardware_accelerators"].is_array(),
        "{}",
        caps.text
    );
    assert!(caps.body["hardware_encoders"].is_array(), "{}", caps.text);
    assert!(caps.body["dri_devices"].is_array(), "{}", caps.text);

    let cached_caps = app
        .get("/api/tools/ffmpeg/capabilities", &token)
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(cached_caps.body, caps.body);

    // Either HEVC video can be converted for playback, or the player is told
    // what is missing.
    let playback = app.get_ok("/api/tools/ffmpeg/playback", &token).await;
    assert_eq!(
        sorted_keys(&playback),
        ["encoder", "flv_unavailable", "unavailable", "version"]
    );
    if playback["encoder"].is_null() {
        assert!(playback["unavailable"]["reason"].is_string(), "{playback}");
        assert_eq!(playback["flv_unavailable"], playback["unavailable"]);
    } else {
        assert!(playback["unavailable"].is_null(), "{playback}");
    }

    app.shutdown().await;
}

#[tokio::test]
async fn parse_returns_streams_for_a_live_room() {
    let fake = FakePlatform::start().await;
    let room = fake.room("parsed");
    let backup = format!("{}/backup.flv", room.url());
    room.set_live(
        room.live("Parsed show")
            .category("Music")
            .viewers(7)
            .started_at("2026-01-02T03:04:05Z")
            .extras(json!({ "rid": "7" }))
            .header("Referer", "https://fake.invalid/")
            .stream(json!({
                "url": backup, "format": "flv", "media": "flv", "quality": "backup",
                "bitrate": 8_000, "priority": 1, "extras": { "headers": { "X-Edge": "b" } },
            })),
    );
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;

    let parsed = parse(&app, &token, "/api/parse", json!({ "url": room.url() })).await;
    let stream = |url: &str, quality: &str, bitrate: u64, priority: u32, extras: Value| {
        json!({
            "url": url, "stream_format": "flv", "media_format": "flv", "quality": quality,
            "bitrate": bitrate, "priority": priority, "extras": extras, "codec": "", "fps": 0.0,
            "is_audio_only": false, "is_headers_needed": false,
        })
    };
    // An unmanaged parse returns the media itself, not a playback handle.
    assert_eq!(
        parsed,
        json!({
            "success": true,
            "is_live": true,
            "error": null,
            "danmu_handle": null,
            "media_info": {
                "site_url": room.url(),
                "title": "Parsed show",
                "artist": "parsed",
                "artist_url": null,
                "cover_url": null,
                "category": ["Music"],
                "is_live": true,
                "live_start_time": "2026-01-02T03:04:05Z",
                "viewer_count": 7,
                "headers": { "Referer": "https://fake.invalid/" },
                "extras": { "rid": "7" },
                "streams": [
                    stream(&room.flv_url(), "origin", 16_000, 0, Value::Null),
                    stream(&backup, "backup", 8_000, 1, json!({ "headers": { "X-Edge": "b" } })),
                ],
            },
        })
    );

    // The platform's own route (direct) carried the request with the
    // platform's headers; the dead-end global route saw nothing.
    let requests = fake.requests_to(&room, "status");
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(
        requests[0]
            .header("user-agent")
            .is_some_and(|agent| agent.starts_with("Mozilla/5.0")),
        "{requests:?}"
    );
    assert_eq!(app.dead_end().attempts(), []);

    let metadata = parse(
        &app,
        &token,
        "/api/parse/metadata",
        json!({ "url": room.url() }),
    )
    .await;
    assert_eq!(
        metadata,
        json!({
            "success": true,
            "is_live": true,
            "title": "Parsed show",
            "artist": "parsed",
            "artist_url": null,
            "cover_url": null,
            "error": null,
        })
    );

    app.shutdown().await;
}

#[tokio::test]
async fn parse_metadata_uses_managed_account_without_resolving_streams() {
    let fake = FakePlatform::start().await;
    let room = fake.room("managed-meta");
    let mut live = room
        .live("   ")
        .artist("Anchor Display Name")
        .avatar("https://cdn.invalid/avatar.png")
        .cover("https://cdn.invalid/cover.png")
        .header("Authorization", "Bearer secret-upstream");
    // 130 total streams (above MAX_PLAYBACK_STREAMS = 128), with 129 lazy
    // variants whose empty URL would trigger `get_url` during full playback.
    for index in 0..129 {
        live = live.stream(json!({
            "url": "",
            "format": "flv",
            "media": "flv",
            "quality": format!("variant-{index}"),
            "bitrate": 4_000,
        }));
    }
    room.set_live(live);

    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let profile = app
        .select_account(&token, "platform-fake", "session=managed-meta")
        .await;

    let metadata = parse(
        &app,
        &token,
        "/api/parse/metadata",
        json!({ "url": room.url() }),
    )
    .await;
    assert_eq!(
        metadata,
        json!({
            "success": true,
            "is_live": true,
            "title": null,
            "artist": "Anchor Display Name",
            "artist_url": "https://cdn.invalid/avatar.png",
            "cover_url": "https://cdn.invalid/cover.png",
            "error": null,
        })
    );
    let status_requests = fake.requests_to(&room, "status");
    assert_eq!(status_requests.len(), 1, "{status_requests:?}");
    assert_eq!(
        status_requests[0].header("cookie"),
        Some("session=managed-meta")
    );
    assert!(
        fake.requests_to(&room, "resolve").is_empty(),
        "metadata parse must not resolve individual stream URLs"
    );

    // Full managed parse still enforces the stream-candidate cap and resolves
    // lazy streams once the candidate count is within bounds.
    app.post("/api/parse", &token, &json!({ "url": room.url() }))
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");

    room.set_live(
        room.live("Live title")
            .artist("Anchor Display Name")
            .stream(json!({
                "url": "",
                "format": "flv",
                "media": "flv",
                "quality": "lazy",
                "bitrate": 4_000,
            })),
    );
    let playback = parse(&app, &token, "/api/parse", json!({ "url": room.url() })).await;
    assert_eq!(playback["playback"]["artist"], "Anchor Display Name");
    assert_eq!(playback["media_info"], Value::Null);
    assert_eq!(playback["playback"]["streams"][1]["url"], room.flv_url());
    let resolve_requests = fake.requests_to(&room, "resolve");
    assert_eq!(resolve_requests.len(), 1, "{resolve_requests:?}");
    assert_eq!(
        resolve_requests[0].header("cookie"),
        Some("session=managed-meta")
    );

    // Offline rooms still return safe metadata under a managed account.
    room.set_offline();
    let offline = parse(
        &app,
        &token,
        "/api/parse/metadata",
        json!({ "url": room.url() }),
    )
    .await;
    assert_eq!(
        offline,
        json!({
            "success": true,
            "is_live": false,
            "title": null,
            "artist": "managed-meta",
            "artist_url": null,
            "cover_url": null,
            "error": null,
        })
    );

    // A manual preview can supply the account even when the platform
    // specifies only where an account may be used.
    let manual = json!({"url": room.url(), "credential_id": id_of(&profile)});
    for (selection, expected) in [
        (
            json!({"mode": "inherit", "usage": {
                "extraction": false, "media": false, "danmu": true,
            }}),
            None,
        ),
        (json!({"mode": "inherit"}), Some("session=managed-meta")),
    ] {
        app.set_platform_selection(&token, "platform-fake", selection)
            .await;
        let metadata = parse(&app, &token, "/api/parse/metadata", manual.clone()).await;
        assert_eq!(metadata["success"], true);
        assert_eq!(
            fake.requests_to(&room, "status")
                .last()
                .unwrap()
                .header("cookie"),
            expected
        );
    }

    app.shutdown().await;
}

/// The next JSON text frame; pings and other control frames are skipped.
async fn next_json(socket: &mut Socket) -> Value {
    tokio::time::timeout(WAIT, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) => {
                    return serde_json::from_str(&text).expect("a JSON frame");
                }
                Some(Ok(Message::Close(frame))) => panic!("socket closed: {frame:?}"),
                Some(Ok(_)) => continue,
                other => panic!("socket ended: {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for a text frame")
}

/// The close code the server ends `socket` with.
async fn close_code(socket: &mut Socket) -> u16 {
    tokio::time::timeout(WAIT, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Close(Some(frame)))) => return u16::from(frame.code),
                Some(Ok(Message::Close(None))) | None => panic!("closed without a code"),
                Some(Ok(_)) => continue,
                Some(Err(error)) => panic!("socket failed: {error}"),
            }
        }
    })
    .await
    .expect("timed out waiting for the close frame")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_danmu_streams_a_parsed_rooms_chat_until_the_socket_closes() {
    let fake = FakePlatform::start().await;
    let room = fake.room("chatty");
    room.set_live(room.live("Chat show"));
    let danmu = FakeDanmu::of(&room);
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let path = |handle: &str| {
        with_query(
            "/api/parse/danmu/ws",
            &[("handle", handle), ("token", token.as_str())],
        )
    };

    let mut unknown = app.connect_socket(&path("unknown"), None).await;
    assert_eq!(close_code(&mut unknown).await, 4404);

    let parsed = parse(&app, &token, "/api/parse", json!({ "url": room.url() })).await;
    let handle = parsed["danmu_handle"].as_str().expect("a danmu handle");
    let mut socket = app.connect_socket(&path(handle), None).await;
    danmu.wait_for_connection(1).await;
    danmu.chat("alice", "  hello  ");
    assert_eq!(
        next_json(&mut socket).await,
        json!({"type": "batch", "items": [
            {"text": "hello", "color": null, "kind": "chat", "user": "alice"},
        ]})
    );

    socket.close(None).await.expect("close the socket");
    eventually(WAIT, "the danmu connection released", || async {
        danmu.is_released().then_some(())
    })
    .await;
    assert_eq!(danmu.connections(), 1);

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_danmu_follows_a_recording_of_the_room_and_connects_itself_after_it_ends() {
    let fake = FakePlatform::start().await;
    let room = fake.room("recorded-chat");
    room.set_live(room.live("Recorded chat"));
    let danmu = FakeDanmu::of(&room);
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let streamer = app
        .watch(&token, "Recorded", &room, json!({ "record_danmu": true }))
        .await;
    room.wait_for_media_connection(1).await;
    danmu.wait_for_connection(1).await;

    let parsed = parse(&app, &token, "/api/parse", json!({ "url": room.url() })).await;
    let handle = parsed["danmu_handle"].as_str().expect("a danmu handle");
    let path = with_query(
        "/api/parse/danmu/ws",
        &[("handle", handle), ("token", token.as_str())],
    );
    let mut socket = app.connect_socket(&path, None).await;
    // Chat sent before the socket follows the recording is not replayed, so
    // keep chatting until a batch arrives.
    let first = tokio::time::timeout(WAIT, async {
        loop {
            danmu.chat("alice", "from the recording");
            let next = tokio::time::timeout(Duration::from_millis(300), next_json(&mut socket));
            if let Ok(frame) = next.await {
                return frame;
            }
        }
    })
    .await
    .expect("recorded chat reaches the live socket");
    assert_eq!(first["items"][0]["user"], "alice", "{first}");
    assert_eq!(danmu.connections(), 1, "the socket opened no connection");

    room.push(FlvLoop::tiny().stream(3));
    room.set_offline();
    room.end();
    app.ended_session_id(&token, &streamer).await;
    danmu.wait_for_connection(2).await;
    danmu.chat("bob", "after the recording");
    // Batches of the recording's chat may still be in flight.
    let after = tokio::time::timeout(WAIT, async {
        loop {
            let frame = next_json(&mut socket).await;
            if frame["items"][0]["user"] == "bob" {
                return frame;
            }
        }
    })
    .await
    .expect("the socket's own connection delivers chat");
    assert_eq!(
        after,
        json!({"type": "batch", "items": [
            {"text": "after the recording", "color": null, "kind": "chat", "user": "bob"},
        ]})
    );

    app.shutdown().await;
}
