//! Recordings that fail to start, are rate limited, or are cancelled before
//! they start, on fake-platform rooms whose streams a [`FakeCdn`] serves.
//!
//! Apps here are seeded with [`Seed::live`]: one offline check confirms an
//! end, and two failures in a row put the streamer into its 60 s error
//! backoff. A failed start parks its session for two offline-check intervals
//! (2 s at the backend's 1 s floor); the start is retried at once, well
//! inside them.

use std::time::Duration;

use bytes::Bytes;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::support::cdn::{FakeCdn, HlsMedia};
use crate::support::{
    FakePlatform, FakeRoom, FlvLoop, Seed, TestApp, WAIT, eventually, id_of, millis, now_ms,
};

/// A stream at `url` that outranks the FLV stream every live answer of the
/// room also offers.
fn cdn_stream(url: &str, format: &str, media: &str) -> Value {
    json!({ "url": url, "format": format, "media": media, "quality": "origin", "bitrate": 1_000_000 })
}

/// An HLS stream on the CDN `edge` that has no URL until the platform is asked
/// for it and gives `answer`. Streams like it are preferred in the order listed.
fn unresolved_stream(quality: &str, edge: &str, answer: Value) -> Value {
    let mut stream = cdn_stream("", "hls", "ts");
    stream["quality"] = json!(quality);
    stream["extras"] = json!({ "cdn": edge, "resolves_to": answer });
    stream
}

async fn watch(app: &TestApp, token: &str, name: &str, room: &FakeRoom) -> String {
    id_of(
        &app.create_enabled_streamer(token, json!({ "name": name, "url": room.url() }))
            .await,
    )
}

fn events(session: &Value) -> Vec<&Value> {
    session["events"]
        .as_array()
        .expect("session events")
        .iter()
        .map(|event| &event["payload"])
        .collect()
}

fn started(from_hysteresis: bool, title: &str) -> Value {
    json!({ "kind": "session_started", "from_hysteresis": from_hysteresis, "title": title })
}

fn resumed() -> Value {
    json!({ "kind": "session_resumed", "hysteresis_duration_secs": 0 })
}

/// Panics unless `event` parks the session after a start that failed with
/// `kind`. Its deadline is not compared.
#[track_caller]
fn failed_start(event: &Value, kind: &str) {
    assert_eq!(event["kind"], "hysteresis_entered", "{event}");
    assert_eq!(
        event["cause"],
        json!({ "type": "failed", "kind": kind }),
        "{event}"
    );
}

async fn segment_count(app: &TestApp, token: &str, session: &Value) -> usize {
    let id = session["id"].as_str().expect("session id");
    app.segments(token, id).await.len()
}

/// A start the server refuses, here with 403 for an FLV stream, is tried
/// once more at once. When that fails too, the session ends as failed rather
/// than staying open, and the streamer shows the error and backs off instead
/// of trying again. The recording fetches no media.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_start_ends_its_session_and_backs_the_streamer_off() {
    let fake = FakePlatform::start().await;
    let cdn = FakeCdn::start().await;
    cdn.put("/forbidden/live.flv", "video/x-flv", "FLV");
    cdn.fail("/forbidden/live.flv", 10, 403, &[]);
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let room = fake.room("forbidden");
    room.set_live(room.live("forbidden").stream(cdn_stream(
        &cdn.url("/forbidden/live.flv"),
        "flv",
        "flv",
    )));
    let id = watch(&app, &token, "forbidden", &room).await;

    let session = app.ended_session(&token, &id).await;
    let events = events(&session);
    assert_eq!(events.len(), 6, "{events:?}");
    assert_eq!(events[0], &started(false, "forbidden"));
    failed_start(events[1], "http_client_error");
    assert_eq!(events[2], &resumed());
    assert_eq!(events[3], &started(true, "forbidden"));
    failed_start(events[4], "http_client_error");
    assert_eq!(
        events[5],
        &json!({
            "kind": "session_ended",
            "cause": { "type": "failed", "kind": "http_client_error" },
            "via_hysteresis": true,
        })
    );
    assert_eq!(segment_count(&app, &token, &session).await, 0);

    let backing_off = eventually(WAIT, "the streamer to back off", || async {
        let streamer = app.streamer(&token, &id).await;
        (streamer["state"] == "TEMPORAL_DISABLED").then_some(streamer)
    })
    .await;
    assert_eq!(backing_off["consecutive_error_count"], 2, "{backing_off}");
    let last_error = backing_off["last_error"].as_str().unwrap_or_default();
    assert!(last_error.contains("HTTP 403 Forbidden"), "{last_error}");
    let backoff_ms = millis(&backing_off["disabled_until"]) - now_ms();
    assert!(
        (30_000..=60_000).contains(&backoff_ms),
        "backing off for {backoff_ms} ms"
    );
    // One request per start: the backoff, set before the session ended, has
    // stopped the retries.
    assert_eq!(cdn.requests_to("/forbidden/live.flv").len(), 2);
    assert_eq!(cdn.queued_failures("/forbidden/live.flv"), 8);
    assert_eq!(fake.requests_to(&room, "live.flv").len(), 0);

    app.shutdown().await;
}

/// A start the engine refuses because the stream is DRM-protected is not
/// tried again while that broadcast runs: the session ends at once, the
/// streamer shows the error, and status checks go on. Once the broadcast has
/// ended, the next one, unprotected, is recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_drm_protected_broadcast_is_not_retried_and_the_next_one_records() {
    let fake = FakePlatform::start().await;
    let cdn = FakeCdn::start().await;
    let protected = cdn.publish_protected_dash("protected");
    let room = fake.room("drm");
    room.set_live(
        room.live("Protected")
            .stream(cdn_stream(&cdn.url(&protected), "dash", "fmp4")),
    );
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let id = watch(&app, &token, "drm", &room).await;

    let refused = app.ended_session(&token, &id).await;
    assert_eq!(
        events(&refused),
        [
            &started(false, "Protected"),
            &json!({
                "kind": "session_ended",
                "cause": { "type": "failed", "kind": "unsupported_stream" },
                "via_hysteresis": false,
            }),
        ]
    );
    let streamer = eventually(WAIT, "the streamer to show the error", || async {
        let streamer = app.streamer(&token, &id).await;
        (streamer["consecutive_error_count"] == 1).then_some(streamer)
    })
    .await;
    assert_eq!(streamer["state"], "NOT_LIVE", "{streamer}");
    let last_error = streamer["last_error"].as_str().unwrap_or_default();
    assert!(
        last_error.contains("content protection (DRM)"),
        "{last_error}"
    );

    // Later checks still find the room live and start nothing.
    let checks = fake.requests_to(&room, "status").len();
    eventually(WAIT, "three more status checks", || async {
        (fake.requests_to(&room, "status").len() >= checks + 3).then_some(())
    })
    .await;
    assert_eq!(cdn.requests_to(&protected).len(), 1);
    assert_eq!(app.sessions(&token, &id).await.len(), 1);
    let still_refused = app.streamer(&token, &id).await;
    assert_eq!(
        still_refused["consecutive_error_count"], 1,
        "{still_refused}"
    );
    assert_eq!(still_refused["state"], "NOT_LIVE", "{still_refused}");

    // The check that finds the broadcast over clears the error.
    room.set_offline();
    let offline = eventually(WAIT, "the error to clear", || async {
        let streamer = app.streamer(&token, &id).await;
        (streamer["consecutive_error_count"] == 0).then_some(streamer)
    })
    .await;
    assert_eq!(offline["last_error"], Value::Null, "{offline}");

    let open = cdn.publish_dash("open");
    room.set_live(
        room.live("Open")
            .stream(cdn_stream(&cdn.url(&open), "dash", "fmp4")),
    );
    cdn.wait_for_requests(&open, 1).await;
    // A presentation this short may end before the room goes offline; a
    // later check could then open a third session, so only the second is
    // asserted on.
    room.set_offline();
    let recorded = eventually(WAIT, "the second session to end", || async {
        let sessions = app.sessions(&token, &id).await;
        sessions
            .iter()
            .find(|session| session["id"] != refused["id"] && session["is_live"] == false)
            .map(|session| session["id"].as_str().expect("session id").to_owned())
    })
    .await;
    let recorded = app.session(&token, &recorded).await;
    assert_eq!(
        events(&recorded),
        [
            &started(false, "Open"),
            &json!({
                "kind": "session_ended", "cause": { "type": "completed" }, "via_hysteresis": false,
            }),
        ]
    );
    assert_eq!(segment_count(&app, &token, &recorded).await, 1);
    assert_eq!(cdn.requests_to(&protected).len(), 1);

    app.shutdown().await;
}

/// A rate-limited playlist is asked for again, both when it refuses the
/// start of a recording and while the recording refreshes it, and the
/// recording completes in the same session with no error left on the
/// streamer. Refused at the start, the recording fails and resumes at once;
/// refused on a refresh, the recording waits out the `Retry-After` without
/// failing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rate_limited_playlists_are_retried_within_the_session() {
    let fake = FakePlatform::start().await;
    let cdn = FakeCdn::start().await;
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let retry_after = [("retry-after", "1")];

    for (name, limited_at_start) in [("at-start", true), ("on-refresh", false)] {
        let room = fake.room(name);
        let playlist = cdn.publish_hls(name, HlsMedia::Ts, 1, false);
        if limited_at_start {
            cdn.fail(&playlist, 1, 429, &retry_after);
        }
        room.set_live(
            room.live(name)
                .stream(cdn_stream(&cdn.url(&playlist), "hls", "ts")),
        );
        let id = watch(&app, &token, name, &room).await;

        cdn.wait_for_requests(&format!("/{name}/segment0.ts"), 1)
            .await;
        let before_refusal = cdn.requests_to(&playlist).len();
        if !limited_at_start {
            cdn.fail(&playlist, 1, 429, &retry_after);
        }
        room.set_offline();
        cdn.publish_hls(name, HlsMedia::Ts, 2, true);

        let session = app.ended_session(&token, &id).await;
        let events = events(&session);
        let completed = json!({
            "kind": "session_ended", "cause": { "type": "completed" }, "via_hysteresis": false,
        });
        if limited_at_start {
            assert_eq!(events.len(), 5, "{events:?}");
            assert_eq!(events[0], &started(false, name));
            failed_start(events[1], "rate_limited");
            assert_eq!(events[2], &resumed());
            assert_eq!(events[3], &started(true, name));
            assert_eq!(events[4], &completed);
        } else {
            assert_eq!(events, [&started(false, name), &completed]);
        }
        assert_eq!(segment_count(&app, &token, &session).await, 1, "{name}");

        // The refusal was served, and the playlist asked for again after it.
        assert_eq!(cdn.queued_failures(&playlist), 0, "{name}");
        if !limited_at_start {
            assert!(cdn.requests_to(&playlist).len() >= before_refusal + 2);
        }
        let recovered = eventually(WAIT, "the error state to clear", || async {
            let streamer = app.streamer(&token, &id).await;
            (streamer["consecutive_error_count"] == 0).then_some(streamer)
        })
        .await;
        assert!(recovered["last_error"].is_null(), "{recovered}");
        assert!(recovered["disabled_until"].is_null(), "{recovered}");
    }

    app.shutdown().await;
}

/// A platform may answer a request for one CDN with the server of another
/// one. A server that refused the recording is not tried again that way while
/// a CDN with a server of its own is left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusing_server_is_not_retried_under_another_cdn_name() {
    let fake = FakePlatform::start().await;
    let cdn = FakeCdn::start().await;
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let playlists = ["dead", "dead-again", "working"]
        .map(|name| cdn.publish_hls(name, HlsMedia::Ts, 1, name == "working"));
    for dead in &playlists[..2] {
        cdn.fail(dead, 10, 404, &[]);
    }

    let room = fake.room("substituted");
    let stream = |requested: &str, served: &str, playlist: &str| {
        let answer = json!({ "url": cdn.url(playlist), "cdn": served });
        unresolved_stream("origin", requested, answer)
    };
    room.set_live(
        room.live("substituted")
            .stream(stream("ws", "ws", &playlists[0]))
            .stream(stream("hw", "ws", &playlists[1]))
            .stream(stream("tct", "tct", &playlists[2])),
    );
    watch(&app, &token, "Substituted", &room).await;

    cdn.wait_for_requests("/working/segment0.ts", 1).await;
    room.set_offline();
    assert!(!cdn.requests_to(&playlists[0]).is_empty());
    assert!(cdn.requests_to(&playlists[1]).is_empty());

    app.shutdown().await;
}

/// A quality that the platform refuses on every CDN says nothing about the
/// CDNs, so none of them is held back when the recording of a lower quality
/// has to leave a server that fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_quality_is_not_held_against_the_cdns() {
    let fake = FakePlatform::start().await;
    let cdn = FakeCdn::start().await;
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let dead = cdn.publish_hls("dead", HlsMedia::Ts, 1, false);
    cdn.fail(&dead, 10, 404, &[]);
    let working = cdn.publish_hls("working", HlsMedia::Ts, 1, true);

    let room = fake.room("refused-quality");
    let refused = json!({ "error": { "kind": "validation", "message": "log in" } });
    room.set_live(
        room.live("refused quality")
            .stream(unresolved_stream("origin", "hw", refused.clone()))
            .stream(unresolved_stream("origin", "ws", refused))
            .stream(unresolved_stream(
                "hd",
                "hw",
                json!({ "url": cdn.url(&dead) }),
            ))
            .stream(unresolved_stream(
                "hd",
                "ws",
                json!({ "url": cdn.url(&working) }),
            )),
    );
    watch(&app, &token, "Refused quality", &room).await;

    cdn.wait_for_requests("/working/segment0.ts", 1).await;
    room.set_offline();
    assert!(!cdn.requests_to(&dead).is_empty());

    app.shutdown().await;
}

/// A recording waiting for a download slot is cancelled when its streamer
/// is disabled: it never starts, its session ends as a user stop, and no
/// workflow runs for it although the platform has a session-complete one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_cancelled_while_queued_never_starts_and_runs_no_workflow() {
    let fake = FakePlatform::start().await;
    let running = fake.room("running");
    running.set_live(running.live("Holding the slot"));
    let waiting = fake.room("waiting");
    waiting.set_live(waiting.live("Waiting"));
    let complete = json!({
        "name": "session-complete",
        "steps": [{
            "id": "succeed",
            "step": { "type": "inline", "processor": "execute", "config": { "command": "exit 0" } },
            "depends_on": [],
        }],
    });
    let app = TestApp::start_with(
        Seed::live()
            .global("max_concurrent_downloads", 1)
            .session_complete_pipeline(&complete),
    )
    .await;
    let token = app.admin_token().await;
    watch(&app, &token, "Running", &running).await;
    running.wait_for_media_connection(1).await;
    let id = watch(&app, &token, "Waiting", &waiting).await;
    let pending = || async {
        let idle = app
            .send(reqwest::Method::GET, "/api/health/idle", None, None)
            .await;
        idle.body["pending_recordings"].as_u64()
    };
    eventually(WAIT, "the recording to wait for a slot", || async {
        (pending().await == Some(1)).then_some(())
    })
    .await;

    app.put(
        &format!("/api/streamers/{id}"),
        &token,
        &json!({ "enabled": false }),
    )
    .await
    .expect_status(StatusCode::OK);

    let session = app.ended_session(&token, &id).await;
    assert_eq!(
        events(&session),
        [
            &started(false, "Waiting"),
            &json!({ "kind": "session_ended", "cause": { "type": "user_disabled" }, "via_hysteresis": false }),
        ]
    );
    let session_id = session["id"].as_str().expect("session id");
    // Once the session-complete decision is made, no workflow is added.
    let decided =
        format!("SELECT session_complete_dispatched FROM live_sessions WHERE id = '{session_id}'");
    eventually(WAIT, "the session-complete decision", || async {
        (app.query_i64(&decided).await == 1).then_some(())
    })
    .await;
    let dags = app
        .get_ok(
            &format!("/api/pipeline/dags?session_id={session_id}"),
            &token,
        )
        .await;
    assert_eq!(dags["dags"], json!([]), "{dags}");
    assert_eq!(segment_count(&app, &token, &session).await, 0);
    assert_eq!(pending().await, Some(0));
    assert_eq!(fake.requests_to(&waiting, "live.flv").len(), 0);
    // The recording holding the slot carries on.
    assert!(!running.media_closed());

    app.shutdown().await;
}

/// When video arrives slower than it is broadcast, the stream is opened once
/// from another server to compare both, with the recording's own headers. The
/// recording goes on meanwhile, on the connection it has.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_recording_is_compared_with_another_server() {
    rust_srec::downloader::engine::speed_up_cdn_comparisons(20);
    let fake = FakePlatform::start().await;
    let cdn = FakeCdn::start().await;
    cdn.put("/other.flv", "video/x-flv", FlvLoop::tiny().stream(2));
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let room = fake.room("slow");
    room.set_live(
        room.live("slow")
            .header("x-room", "slow")
            .stream(cdn_stream(&room.flv_url(), "flv", "flv"))
            .stream(cdn_stream(&cdn.url("/other.flv"), "flv", "flv")),
    );
    let id = watch(&app, &token, "slow", &room).await;

    room.wait_for_media_connection(1).await;
    let mut media = FlvLoop::tiny();
    room.push(media.stream(1));
    // A loop holds two seconds of video. Sending it in twenty parts over four
    // seconds is half the speed, without pauses that look like silence.
    let mut unsent = Bytes::new();
    let send_slowly = async {
        let mut part = 0;
        loop {
            if unsent.is_empty() {
                unsent = media.next_loop();
                part = unsent.len().div_ceil(20);
            }
            room.push(unsent.split_to(part.min(unsent.len())));
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    tokio::select! {
        () = cdn.wait_for_requests("/other.flv", 1) => {}
        () = send_slowly => {}
    }
    room.push(unsent);
    room.set_offline();
    room.end();

    let session = app.ended_session(&token, &id).await;
    assert_eq!(segment_count(&app, &token, &session).await, 1);
    assert_eq!(fake.requests_to(&room, "live.flv").len(), 1);
    let compared = cdn.requests_to("/other.flv");
    assert_eq!(compared.len(), 1);
    assert_eq!(compared[0].header("x-room"), Some("slow"));

    app.shutdown().await;
}
