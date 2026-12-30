//! Monitoring: what the scheduler does with each answer a platform gives.
//!
//! Every app here is seeded with [`Seed::live`]: checks every 200 ms (the E2E
//! launcher lifts the platform's production rate limit, so checks are not
//! paced by it), and a global route that ends at a recorder answering 502.

use serde_json::{Value, json};

use crate::download_progress::ws_message::Payload;
use crate::sockets::{next_payload, query_socket};
use crate::support::{
    FakePlatform, Seed, TestApp, WAIT, eventually, id_of, millis, now_ms, seeded_streamer,
};

/// Checks of a control streamer that a "no further checks" window waits for.
/// At the 200 ms cadence (10% jitter) eight checks span at least 1.44 s, longer
/// than the 1 s offline-check floor a wrongly scheduled re-check would use.
const QUIET_WINDOW_CHECKS: usize = 8;

async fn watch(app: &TestApp, token: &str, name: &str, url: &str) -> String {
    id_of(
        &app.create_enabled_streamer(token, json!({ "name": name, "url": url }))
            .await,
    )
}

/// Each case needs a different fix from the user, so a restricted room says how
/// the account figured in its check.
#[tokio::test]
async fn a_restricted_room_reports_how_the_account_was_used() {
    let fake = FakePlatform::start().await;
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let disabled = app.select_disabled_account(&token, "platform-fake").await;
    app.select_account(&token, "platform-fake", "session=member")
        .await;
    let mut socket = query_socket(&app, "/api/downloads/ws", &token).await;

    let unused = json!({"extraction": false, "media": true, "danmu": true});
    for (account, selection) in [
        ("none", json!({"mode": "none"})),
        ("unused", json!({"mode": "inherit", "usage": unused})),
        (
            "unavailable",
            json!({"mode": "pool", "credential_ids": [disabled], "anonymous_fallback": true}),
        ),
        ("used", json!({"mode": "inherit"})),
    ] {
        let room = fake.room(account);
        room.set_unrecordable(true, "permission_restricted", None);
        let config = json!({"credential_selection": selection});
        let id = app.watch(&token, account, &room, config).await;
        let sent = next_payload(&mut socket, "a restricted check", |payload| match payload {
            Payload::StreamerCheckRecorded(check)
                if check.streamer_id == id && !check.unrecordable_reason.is_empty() =>
            {
                Some(check.unrecordable_account)
            }
            _ => None,
        })
        .await;
        assert_eq!(sent, account);
        assert_eq!(
            app.streamer(&token, &id).await["unrecordable"],
            json!({"reason": "permission_restricted", "account": account})
        );
    }

    app.shutdown().await;
}

async fn clear_error(app: &TestApp, token: &str, id: &str) -> Value {
    let path = format!("/api/streamers/{id}/clear-error");
    app.post(&path, token, &json!({})).await.ok()
}

/// Fatal answers stop monitoring and are recorded in the check history;
/// clearing the error resumes monitoring. A streamer a previous run stopped
/// after such an answer stays stopped the same way, and a row a crash left
/// marked for deletion is reaped at startup without being checked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fatal_platform_answers_stop_monitoring_until_the_error_is_cleared() {
    let fake = FakePlatform::start().await;
    let removed_room = fake.room("removed");
    let marked_room = fake.room("marked");
    let marked_at = now_ms().to_string();
    let seed = Seed::live()
        .rows(&seeded_streamer("removed", &removed_room, "NOT_FOUND", &[]))
        .rows(&seeded_streamer(
            "marked",
            &marked_room,
            "NOT_LIVE",
            &[("deleted_at", &marked_at)],
        ));
    let app = TestApp::start_with(seed).await;
    let token = app.admin_token().await;
    let cases = [
        (
            "not_found",
            "NOT_FOUND",
            "NotFound",
            "Streamer not found on platform",
        ),
        (
            "banned",
            "FATAL_ERROR",
            "Banned",
            "Streamer is banned on platform",
        ),
        (
            "age_restricted",
            "FATAL_ERROR",
            "AgeRestricted",
            "Content is age-restricted",
        ),
        (
            "region_locked",
            "FATAL_ERROR",
            "RegionLocked",
            "Content is region-locked",
        ),
        ("private", "FATAL_ERROR", "Private", "Content is private"),
    ];
    let control = fake.room("control");
    let control_id = watch(&app, &token, "Control", control.url()).await;
    let mut socket = query_socket(&app, "/api/downloads/ws", &token).await;
    next_payload(&mut socket, "initial downloads snapshot", |payload| {
        matches!(payload, Payload::Snapshot(_)).then_some(())
    })
    .await;

    // Non-fatal unrecordable rooms stay NOT_LIVE, keep polling, surface their
    // diagnostic on REST/check-history/WS, and clear once the restriction lifts.
    let locked_until_ms = now_ms() + 3_600_000;
    let locked_room = fake.room("unrecordable-locked");
    locked_room.set_unrecordable(false, "banned", Some(locked_until_ms));
    let locked_id = watch(&app, &token, "Locked", locked_room.url()).await;

    let drm_room = fake.room("unrecordable-drm");
    drm_room.set_unrecordable(true, "drm_protected", None);
    let drm_id = watch(&app, &token, "Drm", drm_room.url()).await;

    let mut watched = Vec::new();
    for (kind, ..) in cases {
        let room = fake.room(kind);
        room.set_error(kind, "the platform says no");
        watched.push((room.clone(), watch(&app, &token, kind, room.url()).await));
    }

    let (mut locked_ws, mut drm_ws) = (None, None);
    tokio::time::timeout(WAIT, async {
        while locked_ws.is_none() || drm_ws.is_none() {
            next_payload(&mut socket, "unrecordable check frame", |payload| {
                let Payload::StreamerCheckRecorded(recorded) = payload else {
                    return None;
                };
                if recorded.streamer_id == locked_id && !recorded.unrecordable_reason.is_empty() {
                    locked_ws = Some(recorded);
                    return Some(());
                }
                if recorded.streamer_id == drm_id && !recorded.unrecordable_reason.is_empty() {
                    drm_ws = Some(recorded);
                    return Some(());
                }
                None
            })
            .await;
        }
    })
    .await
    .expect("timed out waiting for unrecordable StreamerCheckRecorded frames");
    let locked_ws = locked_ws.expect("locked ws frame");
    assert_eq!(locked_ws.outcome, "offline");
    assert_eq!(locked_ws.unrecordable_reason, "banned");
    assert_eq!(locked_ws.unrecordable_until_ms, locked_until_ms);
    let drm_ws = drm_ws.expect("drm ws frame");
    assert_eq!(drm_ws.outcome, "offline");
    assert_eq!(drm_ws.unrecordable_reason, "drm_protected");
    assert_eq!(drm_ws.unrecordable_until_ms, 0);

    for ((kind, state, _, last_error), (_, id)) in cases.iter().zip(&watched) {
        let stopped = eventually(WAIT, &format!("{kind} to stop monitoring"), || async {
            let streamer = app.streamer(&token, id).await;
            (streamer["state"] != "NOT_LIVE").then_some(streamer)
        })
        .await;
        assert_eq!(stopped["state"], *state, "{kind}: {stopped}");
        assert_eq!(stopped["last_error"], *last_error, "{kind}");
        assert_eq!(stopped["consecutive_error_count"], 0, "{kind}");
        assert!(stopped["disabled_until"].is_null(), "{kind}: {stopped}");
    }

    // The scheduler keeps checking the control streamer, but never again the
    // fatal ones. History rows are written in check order, so the control's
    // later rows mean the fatal checks' rows are in too.
    app.wait_for_more_checks(&token, &control_id, QUIET_WINDOW_CHECKS)
        .await;
    assert!(fake.requests_to(&removed_room, "status").is_empty());
    assert!(fake.requests_to(&marked_room, "status").is_empty());
    eventually(WAIT, "the marked row to be reaped", || async {
        (app.query_i64("SELECT COUNT(*) FROM streamers WHERE id = 'marked'")
            .await
            == 0)
            .then_some(())
    })
    .await;
    for ((kind, _, fatal_kind, _), (room, id)) in cases.iter().zip(&watched) {
        assert_eq!(fake.requests_to(room, "status").len(), 1, "{kind}");
        let history = app.checks(&token, id).await;
        assert_eq!(history.len(), 1, "{kind}: {history:?}");
        assert_eq!(history[0]["outcome"], "fatal_error", "{kind}");
        assert_eq!(history[0]["fatal_kind"], *fatal_kind, "{kind}");
        assert!(history[0]["error_message"].is_null(), "{kind}");
    }

    // Unlike fatal rooms, unrecordable rooms kept polling in NOT_LIVE and
    // expose their diagnostic on both streamer REST responses and check history.
    assert!(fake.requests_to(&locked_room, "status").len() >= 2);
    assert!(fake.requests_to(&drm_room, "status").len() >= 2);

    let locked = app.streamer(&token, &locked_id).await;
    assert_eq!(locked["state"], "NOT_LIVE");
    assert_eq!(locked["group"], "attention");
    assert_eq!(locked["unrecordable"]["reason"], "banned");
    assert_eq!(millis(&locked["unrecordable"]["until"]), locked_until_ms);
    let locked_history = app.checks(&token, &locked_id).await;
    assert_eq!(locked_history[0]["outcome"], "offline");
    assert_eq!(locked_history[0]["unrecordable_reason"], "banned");
    assert_eq!(
        millis(&locked_history[0]["unrecordable_until"]),
        locked_until_ms
    );

    let drm = app.streamer(&token, &drm_id).await;
    assert_eq!(drm["state"], "NOT_LIVE");
    assert_eq!(drm["unrecordable"]["reason"], "drm_protected");
    assert!(drm["unrecordable"]["until"].is_null());
    let drm_history = app.checks(&token, &drm_id).await;
    assert_eq!(drm_history[0]["outcome"], "offline");
    assert_eq!(drm_history[0]["unrecordable_reason"], "drm_protected");
    assert!(drm_history[0]["unrecordable_until"].is_null());

    // Lifting the restriction clears `unrecordable` on the next poll, and
    // disabling an unrecordable streamer clears it immediately.
    locked_room.set_offline();
    eventually(WAIT, "lifted restriction to clear unrecordable", || async {
        let streamer = app.streamer(&token, &locked_id).await;
        (streamer["unrecordable"].is_null() && streamer["group"] == "waiting").then_some(())
    })
    .await;
    let disabled_drm = app
        .put(
            &format!("/api/streamers/{drm_id}"),
            &token,
            &json!({ "enabled": false }),
        )
        .await
        .ok();
    assert!(disabled_drm["unrecordable"].is_null());

    // Clearing the error of a fatally stopped streamer monitors it again. The
    // monitor shares one result between checks of a streamer that start
    // within 100 ms of each other; the control's checks above let that window
    // pass, so only a check made after clear-error can see the room offline.
    let (gone, gone_id) = &watched[0];
    gone.set_offline();
    clear_error(&app, &token, gone_id).await;
    // Clearing an error stored by a previous run resets that streamer as well.
    clear_error(&app, &token, "removed").await;
    eventually(WAIT, "a check after clear-error", || async {
        let history = app.checks(&token, gone_id).await;
        history
            .iter()
            .any(|check| check["outcome"] == "offline")
            .then_some(())
    })
    .await;
    assert_eq!(app.streamer(&token, gone_id).await["state"], "NOT_LIVE");
    // Waking a cleared streamer is the path `gone` took above; only the reset
    // of the stored state is left to check.
    eventually(WAIT, "the cleared streamer to read NOT_LIVE", || async {
        (app.streamer(&token, "removed").await["state"] == "NOT_LIVE").then_some(())
    })
    .await;

    app.shutdown().await;
}

/// Start an app watching a room whose checks fail, and return it with the
/// streamer's id once the streamer has backed off and the scheduler, still
/// checking a control streamer, has stopped checking it. The last id is the
/// control streamer's.
async fn backing_off(fake: &FakePlatform) -> (TestApp, String, String, String) {
    let flaky = fake.room("flaky");
    flaky.set_error("http", "upstream unavailable");
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let id = watch(&app, &token, "Flaky", flaky.url()).await;
    let control_id = watch(&app, &token, "Control", fake.room("control").url()).await;
    eventually(WAIT, "the backoff", || async {
        (!app.streamer(&token, &id).await["disabled_until"].is_null()).then_some(())
    })
    .await;
    app.wait_for_more_checks(&token, &control_id, QUIET_WINDOW_CHECKS)
        .await;
    assert_eq!(fake.requests_to(&flaky, "status").len(), 2);
    assert_eq!(app.checks(&token, &id).await.len(), 2);
    (app, token, id, control_id)
}

/// Two failed checks in a row back the streamer off. Clearing the error
/// resets its error fields and checks it again right away instead of at the
/// end of its 60 s backoff.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn consecutive_check_failures_back_off_and_clear_error_resets_and_resumes_monitoring() {
    let fake = FakePlatform::start().await;
    let (app, token, id, _) = backing_off(&fake).await;

    // With offline_check_count 1 the threshold is its floor of two failures,
    // and the first backoff lasts 60 s.
    let backing_off = app.streamer(&token, &id).await;
    assert_eq!(backing_off["state"], "TEMPORAL_DISABLED", "{backing_off}");
    assert_eq!(backing_off["consecutive_error_count"], 2);
    assert_eq!(backing_off["last_error"], "Extraction failed (http)");
    let history = app.checks(&token, &id).await;
    for check in &history {
        assert_eq!(check["outcome"], "transient_error", "{check}");
        assert_eq!(check["error_message"], "Extraction failed (http)");
    }
    let backoff = millis(&backing_off["disabled_until"]) - millis(&history[1]["checked_at"]);
    assert!((60_000..65_000).contains(&backoff), "{backoff} ms");

    // Only a check made after clear-error can see the room offline.
    fake.room("flaky").set_offline();
    let cleared = clear_error(&app, &token, &id).await;
    let stored = app.streamer(&token, &id).await;
    for streamer in [&cleared, &stored] {
        assert_eq!(streamer["state"], "NOT_LIVE", "{streamer}");
        assert_eq!(streamer["consecutive_error_count"], 0);
        assert!(streamer["disabled_until"].is_null(), "{streamer}");
        assert!(streamer["last_error"].is_null(), "{streamer}");
    }
    let history = eventually(WAIT, "a check after clear-error", || async {
        let history = app.checks(&token, &id).await;
        (history.len() > 2).then_some(history)
    })
    .await;
    assert_eq!(history[2]["outcome"], "offline", "{history:?}");
    assert_eq!(app.streamer(&token, &id).await["state"], "NOT_LIVE");

    app.shutdown().await;
}

/// Clearing the error of a disabled streamer resets its error fields but
/// leaves it disabled and unmonitored.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clear_error_leaves_a_disabled_streamer_disabled() {
    let fake = FakePlatform::start().await;
    let (app, token, id, control_id) = backing_off(&fake).await;
    let flaky = fake.room("flaky");
    flaky.set_offline();
    let disabled = app
        .put(
            &format!("/api/streamers/{id}"),
            &token,
            &json!({ "enabled": false }),
        )
        .await
        .ok();
    assert_eq!(disabled["state"], "DISABLED", "{disabled}");

    let cleared = clear_error(&app, &token, &id).await;
    let stored = app.streamer(&token, &id).await;
    for streamer in [&cleared, &stored] {
        assert_eq!(streamer["state"], "DISABLED", "{streamer}");
        assert_eq!(streamer["enabled"], false, "{streamer}");
        assert_eq!(streamer["consecutive_error_count"], 0);
        assert!(streamer["disabled_until"].is_null(), "{streamer}");
        assert!(streamer["last_error"].is_null(), "{streamer}");
    }
    app.wait_for_more_checks(&token, &control_id, QUIET_WINDOW_CHECKS)
        .await;
    assert_eq!(fake.requests_to(&flaky, "status").len(), 2);

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enabled_streamers_on_every_built_in_platform_fail_through_a_dead_end_route() {
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    // A page per platform and the domains its extractor's first requests go
    // to.
    let platforms: [(&str, &[&str]); 14] = [
        ("https://www.huya.com/660000", &["huya.com"]),
        (
            "https://live.douyin.com/123456789",
            &["douyin.com", "bytedance.com"],
        ),
        ("https://www.douyu.com/9999", &["douyu.com"]),
        (
            "https://www.pandalive.co.kr/play/someone",
            &["pandalive.co.kr"],
        ),
        ("https://weibo.com/u/1234567890", &["weibo.com", "weibo.cn"]),
        ("https://www.twitch.tv/someone", &["twitch.tv"]),
        (
            "https://xhslink.com/m/844vKmW30jz",
            &["xhslink.com", "xiaohongshu.com"],
        ),
        ("https://live.bilibili.com/4063253", &["bilibili.com"]),
        ("https://picarto.tv/someone", &["picarto.tv"]),
        ("https://www.tiktok.com/@someone/live", &["tiktok.com"]),
        ("https://twitcasting.tv/someone", &["twitcasting.tv"]),
        ("https://live.acfun.cn/live/123456", &["acfun.cn"]),
        (
            "https://play.sooplive.co.kr/someone/123",
            &["sooplive.co.kr", "sooplive.com"],
        ),
        ("https://www.bigo.tv/123456", &["bigo.tv"]),
    ];
    let mut ids = Vec::new();
    for (url, _) in platforms {
        ids.push(watch(&app, &token, url, url).await);
    }

    for ((url, _), id) in platforms.iter().zip(&ids) {
        let failed = eventually(WAIT, &format!("{url} to back off"), || async {
            let streamer = app.streamer(&token, id).await;
            (!streamer["disabled_until"].is_null()).then_some(streamer)
        })
        .await;
        assert_eq!(failed["state"], "TEMPORAL_DISABLED", "{url}: {failed}");
        assert_eq!(failed["consecutive_error_count"], 2, "{url}");
        assert_eq!(failed["last_error"], "Extraction failed (http)", "{url}");
    }

    // Every request asked the recorder for a tunnel, so none resolved a name
    // or left the machine, and every platform's requests took that route.
    let attempts = app.dead_end().attempts();
    let hosts: Vec<&str> = attempts
        .iter()
        .map(|attempt| {
            assert_eq!(attempt.method, "CONNECT", "{attempt:?}");
            attempt
                .target
                .strip_suffix(":443")
                .unwrap_or_else(|| panic!("not an HTTPS tunnel: {attempt:?}"))
        })
        .collect();
    for (url, domains) in platforms {
        assert!(
            hosts.iter().any(|host| domains
                .iter()
                .any(|domain| host == domain || host.ends_with(&format!(".{domain}")))),
            "no request for {url} reached the route: {hosts:?}"
        );
    }

    app.shutdown().await;
}

/// Platform, template, and streamer `streamer_check_delay_ms` overrides govern
/// each streamer's routine polling interval in order (streamer > template >
/// platform > global), and updating a template's interval applies live.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streamer_check_delay_overrides_pace_polling_across_layers_and_hot_reload() {
    let fake = FakePlatform::start().await;
    let by_platform = fake.room("by-platform");
    let by_template = fake.room("by-template");
    let by_streamer = fake.room("by-streamer");
    let app = TestApp::start_with(Seed::live().global("streamer_check_delay_ms", 60_000)).await;
    let token = app.admin_token().await;

    let mut platform = app
        .get_ok("/api/config/platforms/platform-fake", &token)
        .await;
    platform["streamer_check_delay_ms"] = json!(1_000);
    app.put("/api/config/platforms/platform-fake", &token, &platform)
        .await
        .ok();

    let slow_template = app
        .post(
            "/api/templates",
            &token,
            &json!({ "name": "Slow checks", "streamer_check_delay_ms": 60_000 }),
        )
        .await
        .created();
    let template_id = id_of(&slow_template);

    watch(&app, &token, "By platform", by_platform.url()).await;
    app.create_enabled_streamer(
        &token,
        json!({
            "name": "By template",
            "url": by_template.url(),
            "template_id": template_id,
        }),
    )
    .await;
    app.create_enabled_streamer(
        &token,
        json!({
            "name": "By streamer",
            "url": by_streamer.url(),
            "template_id": template_id,
            "streamer_specific_config": { "streamer_check_delay_ms": 1_000 },
        }),
    )
    .await;

    // Three polls span two 1_000 ms intervals (>= 1_800 ms with ±10% jitter),
    // outlasting a single jittered 1_000 ms interval (<= 1_100 ms) so
    // `by_template` would have polled a second time if the template override
    // were ignored.
    eventually(
        WAIT,
        "platform and streamer overrides to poll three times",
        || async {
            (fake.requests_to(&by_platform, "status").len() >= 3
                && fake.requests_to(&by_streamer, "status").len() >= 3
                && !fake.requests_to(&by_template, "status").is_empty())
            .then_some(())
        },
    )
    .await;
    assert_eq!(fake.requests_to(&by_template, "status").len(), 1);

    app.put(
        &format!("/api/templates/{template_id}"),
        &token,
        &json!({ "streamer_check_delay_ms": 1_000 }),
    )
    .await
    .ok();

    eventually(
        WAIT,
        "template override hot reload to poll again",
        || async { (fake.requests_to(&by_template, "status").len() >= 2).then_some(()) },
    )
    .await;

    app.shutdown().await;
}
