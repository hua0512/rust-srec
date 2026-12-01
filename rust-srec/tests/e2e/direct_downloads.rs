//! End-to-end tests for one-shot direct FLV and HLS (M3U8) downloads and
//! direct-stream support on `/api/parse`.

use std::path::Path;
use std::time::Duration;

use axum::body::Body;
use axum::http::{StatusCode as AxumStatus, header};
use axum::response::IntoResponse;
use futures::StreamExt;
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::support::cdn::{FakeCdn, HlsMedia};
use crate::support::{FlvLoop, LocalHttpServer, TestApp, WAIT, eventually, id_of, with_query};

async fn wait_status(app: &TestApp, token: &str, id: &str, expected: &str) -> Value {
    eventually(
        WAIT,
        &format!("direct download {id} to reach {expected}"),
        || async {
            let item = app
                .get(&format!("/api/direct-downloads/{id}"), token)
                .await
                .ok();
            (item["status"].as_str() == Some(expected)).then_some(item)
        },
    )
    .await
}

/// Probe (including extensionless FLV/HLS, master relative URI resolution,
/// HTML rejection even on a `.flv` URL, root-path naming, and CRLF/Host header
/// validation), download FLV + VOD M3U8, stream WebSocket updates with secret
/// redaction, serve output files, delete files on disk, discriminate list
/// filters and stats across multiple rows, batch-create, and enforce auth.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_downloads_flv_hls_probe_files_delete_and_auth() {
    let flv_bytes = FlvLoop::tiny().stream(2);
    let flv_for_server = flv_bytes.clone();

    let server = LocalHttpServer::start_with(move |_, request| {
        let path = request.path.split('?').next().unwrap_or_default();
        match path {
            "/" | "/clip.flv" => (
                [(header::CONTENT_TYPE, "video/x-flv")],
                flv_for_server.clone(),
            )
                .into_response(),
            "/stream/opaque" => (
                [(header::CONTENT_TYPE, "application/octet-stream")],
                flv_for_server.clone(),
            )
                .into_response(),
            "/vod-plain" => (
                [(header::CONTENT_TYPE, "text/plain")],
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nseg0.ts\n#EXT-X-ENDLIST\n",
            )
                .into_response(),
            // HTML served at a `.flv` path verifies HTML rejection overrides the URL hint.
            "/page.flv" => (
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                "<html><body>not a stream</body></html>",
            )
                .into_response(),
            // Plain text served at a `.flv` path verifies FLV magic bytes are required.
            "/not-flv.flv" => (
                [(header::CONTENT_TYPE, "text/plain")],
                "error: stream offline",
            )
                .into_response(),
            _ => AxumStatus::NOT_FOUND.into_response(),
        }
    })
    .await;

    let cdn = FakeCdn::start().await;
    let vod_playlist = cdn.publish_hls("vod", HlsMedia::Ts, 2, true);
    let master_body = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=1280x720,CODECS=\"avc1.4d401f,mp4a.40.2\"\nvod/index.m3u8\n";
    cdn.put("/master.m3u8", "application/vnd.apple.mpegurl", master_body);

    let app = TestApp::start().await;
    let token = app.admin_token().await;

    // --- SSRF policy blocks loopback targets and URL credentials by default ---
    app.post(
        "/api/direct-downloads/probe",
        &token,
        &json!({ "url": server.url("/clip.flv") }),
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
    app.post(
        "/api/direct-downloads",
        &token,
        &json!({ "url": server.url("/clip.flv") }),
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
    app.post(
        "/api/direct-downloads/probe",
        &token,
        &json!({ "url": "http://user:pass@example.com/live.flv" }),
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");

    // Opt into loopback targets for the local test fixture servers.
    app.patch(
        "/api/config/global",
        &token,
        &json!({ "stream_proxy_allow_private_targets": true }),
    )
    .await
    .ok();

    // --- Probe rejects CRLF header injection, forbidden Host override, and case-insensitive duplicates ---
    for headers in [
        json!({ "Referer": "https://a.test\r\nEvil: 1" }),
        json!({ "Host": "evil.test" }),
        json!({ "Referer": "https://a.test", "referer": "https://b.test" }),
    ] {
        app.post(
            "/api/direct-downloads/probe",
            &token,
            &json!({
                "url": server.url("/clip.flv"),
                "headers": headers,
            }),
        )
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
    }

    // --- Unknown pipeline_preset_id is rejected before creating a download ---
    app.post(
        "/api/direct-downloads",
        &token,
        &json!({
            "url": server.url("/clip.flv"),
            "pipeline_preset_id": "nonexistent-workflow"
        }),
    )
    .await
    .assert_error(StatusCode::NOT_FOUND, "NOT_FOUND");

    // --- Probe extensionless FLV forwards custom headers ---
    let probed_flv = app
        .post(
            "/api/direct-downloads/probe",
            &token,
            &json!({
                "url": server.url("/stream/opaque"),
                "headers": {
                    "Referer": "https://example.test/watch",
                    "User-Agent": "DirectProbeAgent/1.0",
                    "Cookie": "sid=probe123"
                }
            }),
        )
        .await
        .ok();
    assert_eq!(probed_flv["format"], "flv", "{probed_flv}");
    let probe_reqs: Vec<_> = server
        .received()
        .into_iter()
        .filter(|r| {
            r.path == "/stream/opaque" && r.header("user-agent") == Some("DirectProbeAgent/1.0")
        })
        .collect();
    assert!(
        !probe_reqs.is_empty(),
        "expected probe request with custom UA"
    );
    assert_eq!(
        probe_reqs[0].header("referer"),
        Some("https://example.test/watch")
    );
    assert_eq!(probe_reqs[0].header("cookie"), Some("sid=probe123"));

    // --- Cross-origin redirect during probe strips Cookie/Authorization/custom headers while keeping Referer/User-Agent ---
    cdn.fail(
        "/redirect-to-server",
        1,
        302,
        &[("location", &server.url("/stream/opaque"))],
    );
    let probed_redirect = app
        .post(
            "/api/direct-downloads/probe",
            &token,
            &json!({
                "url": cdn.url("/redirect-to-server"),
                "headers": {
                    "Referer": "https://origin.test/page",
                    "User-Agent": "CrossOriginRedirectAgent/1.0",
                    "Cookie": "secret=cookie",
                    "Authorization": "Bearer secret-token",
                    "X-Custom-Secret": "top-secret"
                }
            }),
        )
        .await
        .ok();
    assert_eq!(probed_redirect["format"], "flv", "{probed_redirect}");
    let cross_reqs: Vec<_> = server
        .received()
        .into_iter()
        .filter(|r| {
            r.path == "/stream/opaque"
                && r.header("user-agent") == Some("CrossOriginRedirectAgent/1.0")
        })
        .collect();
    assert_eq!(
        cross_reqs.len(),
        1,
        "expected cross-origin redirected probe request"
    );
    assert_eq!(
        cross_reqs[0].header("referer"),
        Some("https://origin.test/page")
    );
    assert_eq!(cross_reqs[0].header("cookie"), None);
    assert_eq!(cross_reqs[0].header("authorization"), None);
    assert_eq!(cross_reqs[0].header("x-custom-secret"), None);

    // --- Probe root-path FLV derives host name as suggested_name ---
    let probed_root = app
        .post(
            "/api/direct-downloads/probe",
            &token,
            &json!({ "url": server.url("/") }),
        )
        .await
        .ok();
    assert_eq!(probed_root["format"], "flv", "{probed_root}");
    assert_eq!(probed_root["suggested_name"], "127.0.0.1", "{probed_root}");

    // --- Probe extensionless text/plain VOD M3U8 sniffs #EXTM3U ---
    let probed_plain_hls = app
        .post(
            "/api/direct-downloads/probe",
            &token,
            &json!({ "url": server.url("/vod-plain") }),
        )
        .await
        .ok();
    assert_eq!(probed_plain_hls["format"], "hls", "{probed_plain_hls}");
    assert_eq!(probed_plain_hls["is_live"], false, "{probed_plain_hls}");

    // --- Probe master M3U8 resolves relative variant URI and generic name ---
    let probed_hls = app
        .post(
            "/api/direct-downloads/probe",
            &token,
            &json!({ "url": cdn.url("/master.m3u8") }),
        )
        .await
        .ok();
    assert_eq!(probed_hls["format"], "hls", "{probed_hls}");
    assert_eq!(probed_hls["is_live"], false, "{probed_hls}");
    assert_eq!(
        probed_hls["suggested_name"], "127.0.0.1-master",
        "{probed_hls}"
    );
    assert_eq!(
        probed_hls["variants"].as_array().map(Vec::len),
        Some(1),
        "{probed_hls}"
    );
    assert_eq!(probed_hls["variants"][0]["resolution"], "1280x720");
    assert_eq!(probed_hls["variants"][0]["url"], cdn.url(&vod_playlist));

    // --- Probe rejects HTML and non-FLV payloads even when URL ends in .flv ---
    for path in ["/page.flv", "/not-flv.flv"] {
        app.post(
            "/api/direct-downloads/probe",
            &token,
            &json!({ "url": server.url(path) }),
        )
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");
    }

    // --- Connect WebSocket before starting a download ---
    let mut socket = app
        .connect_socket("/api/direct-downloads/ws", Some(&token))
        .await;
    let snapshot_frame = tokio::time::timeout(WAIT, socket.next())
        .await
        .expect("snapshot timeout")
        .expect("snapshot frame")
        .expect("valid ws frame");
    let Message::Text(snapshot_text) = snapshot_frame else {
        panic!("expected text snapshot, got {snapshot_frame:?}");
    };
    let snapshot: Value = serde_json::from_str(&snapshot_text).expect("valid snapshot json");
    assert_eq!(snapshot["type"], "snapshot", "{snapshot}");

    // --- Real FLV download from extensionless URL with custom headers ---
    let created_flv = app
        .post(
            "/api/direct-downloads",
            &token,
            &json!({
                "url": server.url("/stream/opaque"),
                "name": "Opaque FLV",
                "headers": {
                    "Referer": "https://example.test/live/1",
                    "User-Agent": "DirectDlAgent/2.0",
                    "Cookie": "token=abc999"
                }
            }),
        )
        .await
        .created();
    let flv_id = id_of(&created_flv);
    let completed_flv = wait_status(&app, &token, &flv_id, "COMPLETED").await;
    assert_eq!(completed_flv["detected_format"], "flv", "{completed_flv}");
    assert_eq!(completed_flv["has_custom_headers"], true, "{completed_flv}");
    assert!(
        completed_flv.get("headers").is_none(),
        "raw custom header values must never be leaked in responses: {completed_flv}"
    );
    assert_eq!(
        completed_flv["header_names"],
        json!(["Cookie", "Referer", "User-Agent"]),
        "{completed_flv}"
    );
    let flv_paths = completed_flv["output_paths"]
        .as_array()
        .expect("output_paths array");
    assert_eq!(flv_paths.len(), 1, "{completed_flv}");
    let flv_file_path = flv_paths[0].as_str().expect("file path string");
    assert!(
        Path::new(flv_file_path).starts_with(app.output_dir()),
        "{flv_file_path}"
    );
    let flv_disk = std::fs::read(flv_file_path).expect("read downloaded flv");
    assert!(flv_disk.starts_with(b"FLV"), "downloaded file must be FLV");

    // Verify custom headers were forwarded to upstream
    let opaque_requests: Vec<_> = server
        .received()
        .into_iter()
        .filter(|r| {
            r.path == "/stream/opaque" && r.header("user-agent") == Some("DirectDlAgent/2.0")
        })
        .collect();
    assert!(
        !opaque_requests.is_empty(),
        "expected download request with custom UA"
    );
    assert_eq!(
        opaque_requests[0].header("referer"),
        Some("https://example.test/live/1")
    );
    assert_eq!(opaque_requests[0].header("cookie"), Some("token=abc999"));

    // Verify WebSocket observed the completed event for flv_id without leaking headers
    let mut saw_completed = false;
    let deadline = tokio::time::Instant::now() + WAIT;
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), socket.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                let msg: Value = serde_json::from_str(&text).expect("ws event json");
                if msg["type"] == "updated"
                    && msg["item"]["id"] == flv_id
                    && msg["item"]["status"] == "COMPLETED"
                {
                    assert!(
                        msg["item"].get("headers").is_none(),
                        "WS events must not expose raw header values"
                    );
                    saw_completed = true;
                    break;
                }
            }
            Ok(Some(Ok(_))) => continue,
            _ => break,
        }
    }
    assert!(
        saw_completed,
        "expected WebSocket completed event for {flv_id}"
    );

    // --- Authenticated file serving (inline + attachment download via ?token=) ---
    let inline_resp = app
        .client()
        .get(app.url(&format!("/api/direct-downloads/{flv_id}/files/0")))
        .bearer_auth(&token)
        .send()
        .await
        .expect("fetch output file inline");
    assert_eq!(inline_resp.status(), StatusCode::OK);
    assert_eq!(
        inline_resp
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    let inline_bytes = inline_resp.bytes().await.expect("inline file bytes");
    assert_eq!(inline_bytes.as_ref(), flv_disk.as_slice());

    let dl_url = app.url(&with_query(
        &format!("/api/direct-downloads/{flv_id}/files/0"),
        &[("download", "1"), ("token", &token)],
    ));
    let dl_resp = app
        .client()
        .get(dl_url)
        .send()
        .await
        .expect("fetch output file as attachment");
    assert_eq!(dl_resp.status(), StatusCode::OK);
    let disp = dl_resp
        .headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        disp.starts_with("attachment;"),
        "expected attachment Content-Disposition, got {disp}"
    );

    // --- Delete with delete_files=true removes DB record AND disk file ---
    let deleted = app
        .delete(
            &format!("/api/direct-downloads/{flv_id}?delete_files=true"),
            &token,
        )
        .await
        .ok();
    assert_eq!(deleted["files_deleted"], 1, "{deleted}");
    assert!(!Path::new(flv_file_path).exists(), "file should be removed");
    app.get(&format!("/api/direct-downloads/{flv_id}"), &token)
        .await
        .assert_error(StatusCode::NOT_FOUND, "NOT_FOUND");

    // --- Real VOD M3U8 download with post-processing workflow preset ---
    let archive_dest = app
        .output_dir()
        .join("archived")
        .join("{platform}")
        .join("{streamer}")
        .join("{title}");
    let workflow = app
        .post(
            "/api/pipeline/presets",
            &token,
            &json!({
                "name": "Direct Archive Workflow",
                "dag": {
                    "name": "direct-archive",
                    "steps": [{
                        "id": "copy",
                        "step": {
                            "type": "inline",
                            "processor": "copy_move",
                            "config": {
                                "operation": "copy",
                                "destination": archive_dest.to_string_lossy(),
                            }
                        },
                        "depends_on": []
                    }]
                }
            }),
        )
        .await
        .created();
    let workflow_id = id_of(&workflow);

    let created_hls = app
        .post(
            "/api/direct-downloads",
            &token,
            &json!({
                "url": cdn.url(&vod_playlist),
                "name": "VOD HLS",
                "pipeline_preset_id": workflow_id
            }),
        )
        .await
        .created();
    let hls_id = id_of(&created_hls);
    let completed_hls = wait_status(&app, &token, &hls_id, "COMPLETED").await;
    assert_eq!(completed_hls["detected_format"], "hls", "{completed_hls}");
    assert_eq!(completed_hls["is_live"], false, "{completed_hls}");
    let dag_id = completed_hls["pipeline_dag_id"]
        .as_str()
        .expect("pipeline_dag_id populated on completion");
    let hls_path = completed_hls["output_paths"][0]
        .as_str()
        .expect("hls output path");
    let hls_disk = std::fs::read(hls_path).expect("read downloaded ts");
    assert!(!hls_disk.is_empty());
    assert_eq!(hls_disk.len() % 188, 0, "valid MPEG-TS packet framing");
    assert!(hls_disk.chunks(188).all(|pkt| pkt[0] == 0x47));

    // Wait for the post-processing DAG to complete and verify `{platform}`,
    // `{streamer}`, and `{title}` expanded cleanly without `:` correlation IDs.
    eventually(WAIT, "direct download pipeline DAG to complete", || async {
        let dag = app
            .get(&format!("/api/pipeline/dag/{dag_id}"), &token)
            .await
            .ok();
        (dag["status"].as_str() == Some("COMPLETED")).then_some(dag)
    })
    .await;
    let hls_filename = Path::new(hls_path).file_name().expect("hls file name");
    let expected_copy = app
        .output_dir()
        .join("archived")
        .join("direct")
        .join("VOD HLS")
        .join("VOD HLS")
        .join(hls_filename);
    assert!(
        expected_copy.exists(),
        "expected copied workflow output at {}",
        expected_copy.display()
    );

    // --- Batch creation (deriving name from URL without query/ext) + failed row ---
    let batch = app
        .post(
            "/api/direct-downloads/batch",
            &token,
            &json!({
                "items": [
                    { "url": server.url("/clip.flv?token=xyz") },
                    { "url": "ftp://invalid.example/video.flv" }
                ]
            }),
        )
        .await
        .ok();
    assert_eq!(batch["requested"], 2, "{batch}");
    assert_eq!(batch["succeeded"], 1, "{batch}");
    assert_eq!(batch["failed"], 1, "{batch}");
    assert_eq!(batch["results"][0]["item"]["name"], "clip", "{batch}");
    let batch_id = batch["results"][0]["item"]["id"]
        .as_str()
        .expect("batch item id");
    wait_status(&app, &token, batch_id, "COMPLETED").await;

    let failed_row = app
        .post(
            "/api/direct-downloads",
            &token,
            &json!({
                "url": server.url("/missing.flv"),
                "name": "Broken Stream"
            }),
        )
        .await
        .created();
    let failed_id = id_of(&failed_row);
    wait_status(&app, &token, &failed_id, "FAILED").await;

    // --- List filters & stats discriminate across 3 rows (2 COMPLETED, 1 FAILED) ---
    let by_search = app
        .get("/api/direct-downloads?search=VOD", &token)
        .await
        .ok();
    assert_eq!(by_search["total"], 1, "{by_search}");
    assert_eq!(by_search["items"][0]["id"], hls_id);

    let by_status = app
        .get("/api/direct-downloads?status=FAILED", &token)
        .await
        .ok();
    assert_eq!(by_status["total"], 1, "{by_status}");
    assert_eq!(by_status["items"][0]["id"], failed_id);

    let stats = app.get("/api/direct-downloads/stats", &token).await.ok();
    assert_eq!(stats["total"], 3, "{stats}");
    assert_eq!(stats["completed"], 2, "{stats}");
    assert_eq!(stats["failed"], 1, "{stats}");

    // --- Read-only API key is forbidden on all direct-download routes ---
    let ro_key = app.create_api_key(&token, "direct-ro", "read_only").await;
    let hls_file_path = format!("/api/direct-downloads/{hls_id}/files/0");
    for path in [
        "/api/direct-downloads",
        "/api/direct-downloads/stats",
        hls_file_path.as_str(),
    ] {
        app.get(path, &ro_key.raw)
            .await
            .assert_error(StatusCode::FORBIDDEN, "API_KEY_READ_ONLY");
    }
    app.post(
        "/api/direct-downloads/probe",
        &ro_key.raw,
        &json!({ "url": server.url("/clip.flv") }),
    )
    .await
    .assert_error(StatusCode::FORBIDDEN, "API_KEY_READ_ONLY");
    app.refused_socket("/api/direct-downloads/ws", Some(&ro_key.raw))
        .await
        .assert_error(StatusCode::FORBIDDEN, "API_KEY_READ_ONLY");

    drop(socket);
    app.shutdown().await;
}

/// Startup recovery flips interrupted rows to FAILED while preserving output
/// paths; probing a live FLV stream drops the infinite body without hanging;
/// cancelling a live stream transitions to CANCELLED; active downloads reject
/// delete and retry with 409; retrying clears stale output paths and succeeds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_downloads_live_cancel_and_retry_with_updated_url() {
    let vod_flv = FlvLoop::tiny().stream(2);
    let vod_for_server = vod_flv.clone();

    let server = LocalHttpServer::start_with(move |_, request| {
        let path = request.path.split('?').next().unwrap_or_default();
        match path {
            "/live.flv" => {
                let stream = futures::stream::unfold(
                    (FlvLoop::tiny(), true),
                    |(mut flv, first)| async move {
                        if first {
                            Some((Ok::<_, std::io::Error>(flv.stream(1)), (flv, false)))
                        } else {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            Some((Ok::<_, std::io::Error>(flv.next_loop()), (flv, false)))
                        }
                    },
                );
                (
                    [(header::CONTENT_TYPE, "video/x-flv")],
                    Body::from_stream(stream),
                )
                    .into_response()
            }
            "/vod.flv" => (
                [(header::CONTENT_TYPE, "video/x-flv")],
                vod_for_server.clone(),
            )
                .into_response(),
            _ => AxumStatus::NOT_FOUND.into_response(),
        }
    })
    .await;

    // Seed two in-progress rows to verify startup recovery during ServiceContainer::initialize().
    let seed_sql = r#"
        INSERT INTO direct_downloads (
            id, name, url, requested_format, status, proxy_route,
            output_dir, output_filename, max_segment_duration_secs, max_segment_size_bytes,
            output_paths_json, bytes_downloaded, duration_secs, segments_completed,
            created_at, updated_at
        ) VALUES
        (
            'seed-downloading', 'Interrupted Download', 'http://127.0.0.1:9/old.flv',
            'flv', 'DOWNLOADING', 'inherit', '/tmp', 'interrupted', 0, 0,
            '["/tmp/partial.flv"]', 4096, 12.5, 1, 1000, 1000
        ),
        (
            'seed-pending', 'Interrupted Pending', 'http://127.0.0.1:9/pending.flv',
            'auto', 'PENDING', 'inherit', '/tmp', 'pending', 0, 0,
            '[]', 0, 0.0, 0, 1001, 1001
        );
    "#;
    let app = TestApp::start_seeded(seed_sql).await;
    let token = app.admin_token().await;

    app.patch(
        "/api/config/global",
        &token,
        &json!({ "stream_proxy_allow_private_targets": true }),
    )
    .await
    .ok();

    // 0. Startup recovery marked both active rows FAILED while keeping recorded outputs
    let recovered_dl = app
        .get("/api/direct-downloads/seed-downloading", &token)
        .await
        .ok();
    assert_eq!(recovered_dl["status"], "FAILED", "{recovered_dl}");
    assert_eq!(
        recovered_dl["output_paths"],
        json!(["/tmp/partial.flv"]),
        "{recovered_dl}"
    );
    let recovered_pending = app
        .get("/api/direct-downloads/seed-pending", &token)
        .await
        .ok();
    assert_eq!(recovered_pending["status"], "FAILED", "{recovered_pending}");

    // Retrying the recovered row clears stale output_paths and writes a fresh file
    // (update output_dir inside app.output_dir() first via SQL so it writes under temp dir).
    let out_dir = app.output_dir().to_string_lossy().replace('\'', "''");
    app.run_sql(&format!(
        "UPDATE direct_downloads SET output_dir = '{out_dir}' WHERE id = 'seed-downloading';"
    ))
    .await;
    let retried_seed = app
        .post(
            "/api/direct-downloads/seed-downloading/retry",
            &token,
            &json!({ "url": server.url("/vod.flv") }),
        )
        .await
        .ok();
    assert_eq!(retried_seed["output_paths"], json!([]), "{retried_seed}");
    let completed_seed = wait_status(&app, &token, "seed-downloading", "COMPLETED").await;
    let seed_paths = completed_seed["output_paths"]
        .as_array()
        .expect("seed output_paths");
    assert_eq!(seed_paths.len(), 1, "{completed_seed}");
    assert_ne!(seed_paths[0], "/tmp/partial.flv");

    // 1. Probing an infinite live FLV stream returns is_live=true without hanging
    let probed_live = app
        .post(
            "/api/direct-downloads/probe",
            &token,
            &json!({ "url": server.url("/live.flv") }),
        )
        .await
        .ok();
    assert_eq!(probed_live["format"], "flv", "{probed_live}");
    assert_eq!(probed_live["is_live"], true, "{probed_live}");

    // 2. Live stream cancel -> active delete & retry conflict -> retry keeping headers -> COMPLETED
    let created = app
        .post(
            "/api/direct-downloads",
            &token,
            &json!({
                "url": server.url("/live.flv"),
                "name": "Live Cancel Test",
                "headers": {
                    "Referer": "https://live.test/",
                    "Cookie": "sid=keepme"
                }
            }),
        )
        .await
        .created();
    let live_id = id_of(&created);

    eventually(
        WAIT,
        "live stream download to start receiving data",
        || async {
            let item = app
                .get(&format!("/api/direct-downloads/{live_id}"), &token)
                .await
                .ok();
            let active = item["status"] == "DOWNLOADING"
                && item["bytes_downloaded"].as_u64().unwrap_or(0) > 0;
            active.then_some(())
        },
    )
    .await;

    // Cannot delete or retry while active
    app.delete(&format!("/api/direct-downloads/{live_id}"), &token)
        .await
        .assert_error(StatusCode::CONFLICT, "CONFLICT");
    app.post(
        &format!("/api/direct-downloads/{live_id}/retry"),
        &token,
        &json!({ "url": server.url("/vod.flv") }),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "CONFLICT");

    app.post(
        &format!("/api/direct-downloads/{live_id}/cancel"),
        &token,
        &json!({}),
    )
    .await
    .ok();

    let cancelled = wait_status(&app, &token, &live_id, "CANCELLED").await;
    assert_eq!(cancelled["status"], "CANCELLED", "{cancelled}");

    let retried = app
        .post(
            &format!("/api/direct-downloads/{live_id}/retry"),
            &token,
            &json!({ "url": server.url("/vod.flv") }),
        )
        .await
        .ok();
    assert_eq!(retried["id"], live_id);

    let completed = wait_status(&app, &token, &live_id, "COMPLETED").await;
    assert_eq!(completed["error_message"], Value::Null, "{completed}");
    assert_eq!(
        completed["has_custom_headers"], true,
        "omitting headers on retry must preserve saved headers: {completed}"
    );
    assert_eq!(
        completed["output_paths"].as_array().map(Vec::len),
        Some(1),
        "{completed}"
    );

    // 3. Failed download (404) with headers -> retry clearing headers & overriding proxy_route -> COMPLETED
    let failing = app
        .post(
            "/api/direct-downloads",
            &token,
            &json!({
                "url": server.url("/missing.flv"),
                "name": "Fail Then Retry",
                "headers": { "Cookie": "sid=clearme" }
            }),
        )
        .await
        .created();
    let fail_id = id_of(&failing);
    let failed = wait_status(&app, &token, &fail_id, "FAILED").await;
    assert_eq!(failed["has_custom_headers"], true, "{failed}");
    assert!(
        failed["error_message"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        "{failed}"
    );

    app.post(
        &format!("/api/direct-downloads/{fail_id}/retry"),
        &token,
        &json!({
            "url": server.url("/vod.flv"),
            "headers": {},
            "proxy_route": { "kind": "direct" }
        }),
    )
    .await
    .ok();
    let recovered = wait_status(&app, &token, &fail_id, "COMPLETED").await;
    assert_eq!(recovered["error_message"], Value::Null, "{recovered}");
    assert_eq!(
        recovered["has_custom_headers"], false,
        "passing empty headers object on retry must clear saved headers: {recovered}"
    );
    assert_eq!(
        recovered["proxy_route"],
        json!({ "kind": "direct" }),
        "{recovered}"
    );

    app.shutdown().await;
}

/// `/api/parse` and `/api/parse/resolve` parse direct FLV and M3U8 streams
/// (including extensionless URLs with custom headers and master HLS variants)
/// for the built-in web player.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parse_supports_direct_flv_and_m3u8_streams_with_headers() {
    let flv_bytes = FlvLoop::tiny().stream(1);
    let flv_for_server = flv_bytes.clone();

    let server = LocalHttpServer::start_with(move |_, request| {
        let path = request.path.split('?').next().unwrap_or_default();
        match path {
            "/direct-feed" => {
                if request.header("referer") == Some("https://player.test/")
                    && request.header("x-custom-auth") == Some("secret-token")
                {
                    (
                        [(header::CONTENT_TYPE, "application/octet-stream")],
                        flv_for_server.clone(),
                    )
                        .into_response()
                } else {
                    AxumStatus::FORBIDDEN.into_response()
                }
            }
            _ => AxumStatus::NOT_FOUND.into_response(),
        }
    })
    .await;

    let cdn = FakeCdn::start().await;
    let vod_playlist = cdn.publish_hls("player-vod", HlsMedia::Ts, 2, true);
    let master_body = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1920x1080\n{}\n",
        vod_playlist
    );
    cdn.put(
        "/player-master.m3u8",
        "application/vnd.apple.mpegurl",
        master_body,
    );

    let app = TestApp::start().await;
    let token = app.admin_token().await;

    // Loopback direct stream parsing is refused while stream_proxy_allow_private_targets is false.
    let blocked_parse = app
        .post(
            "/api/parse",
            &token,
            &json!({ "url": cdn.url("/player-master.m3u8") }),
        )
        .await
        .ok();
    assert_eq!(blocked_parse["success"], false, "{blocked_parse}");

    // Allow loopback targets for /api/parse direct probing
    app.patch(
        "/api/config/global",
        &token,
        &json!({ "stream_proxy_allow_private_targets": true }),
    )
    .await
    .ok();

    // 1. Parse master M3U8 -> Auto + variant stream, is_live=false
    let hls_parsed = app
        .post(
            "/api/parse",
            &token,
            &json!({ "url": cdn.url("/player-master.m3u8") }),
        )
        .await
        .ok();
    assert_eq!(hls_parsed["success"], true, "{hls_parsed}");
    assert_eq!(hls_parsed["is_live"], false, "{hls_parsed}");
    let streams = hls_parsed["media_info"]["streams"]
        .as_array()
        .expect("streams array");
    assert_eq!(streams.len(), 2, "{hls_parsed}");
    assert_eq!(streams[0]["quality"], "Auto");
    assert_eq!(streams[1]["quality"], "1920x1080");
    assert_eq!(streams[0]["extras"]["direct"], "true");

    // 2. Parse extensionless FLV with custom headers + resolve short-circuit
    let flv_url = server.url("/direct-feed");
    let flv_parsed = app
        .post(
            "/api/parse",
            &token,
            &json!({
                "url": flv_url,
                "format": "auto",
                "headers": {
                    "Referer": "https://player.test/",
                    "X-Custom-Auth": "secret-token"
                }
            }),
        )
        .await
        .ok();
    assert_eq!(flv_parsed["success"], true, "{flv_parsed}");
    let flv_stream = &flv_parsed["media_info"]["streams"][0];
    assert_eq!(flv_stream["stream_format"], "flv", "{flv_parsed}");
    assert_eq!(
        flv_parsed["media_info"]["headers"]["Referer"],
        "https://player.test/"
    );

    let resolved = app
        .post(
            "/api/parse/resolve",
            &token,
            &json!({
                "url": flv_url,
                "stream_info": flv_stream
            }),
        )
        .await
        .ok();
    assert_eq!(resolved["success"], true, "{resolved}");
    assert_eq!(resolved["stream_info"]["url"], flv_stream["url"]);

    // 3. credential_id + headers rejected with validation error
    app.post(
        "/api/parse",
        &token,
        &json!({
            "url": "https://live.bilibili.com/9100",
            "credential_id": "some-account",
            "headers": { "Referer": "https://example.test/" }
        }),
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "VALIDATION_ERROR");

    app.shutdown().await;
}
