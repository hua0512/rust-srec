//! Danmu recorded from the fake platform's rooms: the XML written beside each
//! video segment, its media output, and the paired-segment workflow that gets
//! both.
//!
//! Every app here is seeded with [`Seed::live`], whose fake platform row has
//! `record_danmu` off; streamers turn it on in their own config. The danmu
//! runner writes only into an open segment, so tests chat after the segment's
//! XML exists, and switch the room offline before ending its body (see
//! `recording.rs`).

use std::path::{Path, PathBuf};

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::control::{downloads_socket, next_frame};
use crate::download_progress::{StreamerDanmuLink, ws_message::Payload};
use crate::support::fake_danmu::FakeDanmu;
use crate::support::{
    FakePlatform, FakeRoom, FlvLoop, Seed, TERMINAL_DAG_STATUSES, TestApp, WAIT, eventually,
    succeed,
};

/// Wait until the session has `count` media outputs and return them sorted by
/// file type.
async fn outputs(app: &TestApp, token: &str, session_id: &str, count: usize) -> Vec<Value> {
    let path = format!("/api/pipeline/outputs?session_id={session_id}");
    let mut outputs = eventually(WAIT, "the session's outputs", || async {
        let page = app.get_ok(&path, token).await;
        let items = page["items"].as_array().expect("output items").clone();
        assert!(items.len() <= count, "unexpected outputs: {items:?}");
        (items.len() == count).then_some(items)
    })
    .await;
    outputs.sort_by(|a, b| a["format"].as_str().cmp(&b["format"].as_str()));
    outputs
}

/// Every `.xml` file directly in `dir`.
fn xml_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("read the output directory")
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "xml"))
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

/// Watch the live `room` with `config` as the streamer's own config, record
/// three loops of FLV with `chat` sent while the segment's danmu XML is open,
/// and end the session. Returns the session id.
async fn record(
    app: &TestApp,
    token: &str,
    room: &FakeRoom,
    danmu: &FakeDanmu,
    config: Value,
    chat: &[(&str, &str)],
) -> String {
    let id = app.watch(token, "Chatty", room, config).await;
    room.wait_for_media_connection(1).await;
    if !chat.is_empty() {
        // The collector is registered before it connects, so once connected a
        // new segment opens its XML.
        danmu.wait_for_connection(1).await;
    }
    room.push(FlvLoop::tiny().stream(3));
    if !chat.is_empty() {
        eventually(WAIT, "the segment's danmu XML", || async {
            (!xml_files(app.output_dir()).is_empty()).then_some(())
        })
        .await;
        for (user, content) in chat {
            danmu.chat(user, content);
        }
    }
    room.set_offline();
    room.end();
    app.ended_session_id(token, &id).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disabled_account_used_only_for_chat_does_not_stop_the_recording() {
    let fake = FakePlatform::start().await;
    let room = fake.room("signed-out-chat");
    let danmu = FakeDanmu::of(&room);
    room.set_live(room.live("Signed out"));
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;

    app.select_disabled_account(&token, "platform-fake").await;
    let mut socket = downloads_socket(&app, &token).await;
    let first = next_frame(&mut socket).await.payload;
    assert!(matches!(first, Some(Payload::Snapshot(_))), "{first:?}");
    let mut next_signed_out = async || loop {
        if let Some(Payload::StreamerDanmuLink(link)) = next_frame(&mut socket).await.payload {
            return link.signed_out;
        }
    };
    let id = app
        .watch(
            &token,
            "Signed out",
            &room,
            json!({
                "record_danmu": true,
                "credential_selection": {
                    "mode": "inherit",
                    "usage": {"extraction": false, "media": false, "danmu": true},
                },
            }),
        )
        .await;
    room.wait_for_media_connection(1).await;
    danmu.wait_for_connection(1).await;
    assert_eq!(danmu.cookies(), None);
    assert!(next_signed_out().await);
    assert_eq!(
        app.streamer(&token, &id).await["danmu_signed_out"],
        Value::Bool(true)
    );

    room.push(FlvLoop::tiny().stream(3));
    eventually(WAIT, "the segment's danmu XML", || async {
        (!xml_files(app.output_dir()).is_empty()).then_some(())
    })
    .await;
    danmu.chat("viewer-1", "hello");
    room.set_offline();
    room.end();
    let session_id = app.ended_session_id(&token, &id).await;
    assert!(!next_signed_out().await);
    assert_eq!(
        app.streamer(&token, &id).await["danmu_signed_out"],
        Value::Bool(false)
    );
    let outputs = outputs(&app, &token, &session_id, 2).await;
    assert_eq!(outputs[0]["format"], "DANMU_XML", "{outputs:?}");
    assert_eq!(outputs[1]["format"], "VIDEO", "{outputs:?}");

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn danmu_chat_is_recorded_beside_the_video_as_a_danmu_output() {
    let fake = FakePlatform::start().await;
    let room = fake.room("chatty");
    let danmu = FakeDanmu::of(&room);
    room.set_live(room.live("Chat night"));
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;

    app.select_account(&token, "platform-fake", "session=recorded-chat")
        .await;
    let session_id = record(
        &app,
        &token,
        &room,
        &danmu,
        json!({
            "record_danmu": true,
            "credential_selection": {
                "mode": "inherit",
                "usage": {"extraction": false, "media": false, "danmu": true},
            },
        }),
        &[("viewer-1", "hello"), ("viewer-2", "fish & <chips>")],
    )
    .await;

    assert_eq!(danmu.cookies().as_deref(), Some("session=recorded-chat"));
    for resource in ["status", "live.flv"] {
        let requests = fake.requests_to(&room, resource);
        assert!(!requests.is_empty(), "missing {resource} request");
        for request in requests {
            assert_eq!(request.header("cookie"), None, "{resource}");
        }
    }

    // Even with no final workflow, a restart must not replay this recording.
    app.wait_for_session_complete_decision(&session_id).await;
    let outputs = outputs(&app, &token, &session_id, 2).await;
    assert_eq!(outputs[0]["format"], "DANMU_XML", "{outputs:?}");
    assert_eq!(outputs[1]["format"], "VIDEO", "{outputs:?}");
    let video = outputs[1]["file_path"].as_str().expect("video path");
    let xml = outputs[0]["file_path"].as_str().expect("danmu path");
    assert_eq!(
        Path::new(xml),
        Path::new(video).with_extension("xml"),
        "{outputs:?}"
    );
    assert_eq!(xml_files(app.output_dir()), [xml]);

    let contents = std::fs::read_to_string(xml).expect("read the danmu XML");
    assert_eq!(
        outputs[0]["file_size_bytes"],
        contents.len() as u64,
        "{outputs:?}"
    );
    assert!(contents.ends_with("</i>\n"), "{contents}");
    let chat: Vec<&str> = contents
        .lines()
        .filter(|line| line.trim_start().starts_with("<d "))
        .map(|line| line.split_once("\" user=").expect("a user attribute").1)
        .collect();
    assert_eq!(
        chat,
        [
            "\"viewer-1\">hello</d>",
            "\"viewer-2\">fish &amp; &lt;chips&gt;</d>"
        ],
        "{contents}"
    );
    assert_eq!(danmu.connections(), 1);

    // The session's statistics count the chat the recording collected. The
    // collector saves them as it stops, which can be after the outputs appear.
    let path = format!("/api/sessions/{session_id}/danmu-statistics");
    let stats = eventually(WAIT, "the session's danmu statistics", || async {
        let response = app.get(&path, &token).await;
        (response.status == StatusCode::OK).then_some(response.body)
    })
    .await;
    assert_eq!(stats["total_danmus"], 2, "{stats}");
    assert_eq!(stats["chat_count"], 2, "{stats}");
    assert_eq!(stats["unique_talkers"], 2, "{stats}");

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_chat_connection_is_shown_until_it_holds_again_while_recording_continues() {
    let fake = FakePlatform::start().await;
    let room = fake.room("flaky");
    let danmu = FakeDanmu::of(&room);
    room.set_live(room.live("Flaky chat"));
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;

    let id = app
        .watch(&token, "Flaky", &room, json!({ "record_danmu": true }))
        .await;
    room.wait_for_media_connection(1).await;
    danmu.wait_for_connection(1).await;
    room.push(FlvLoop::tiny().stream(3));
    eventually(WAIT, "the segment's danmu XML", || async {
        (!xml_files(app.output_dir()).is_empty()).then_some(())
    })
    .await;
    danmu.chat("viewer-1", "before");
    assert_eq!(
        app.streamer(&token, &id).await["danmu_down_since"],
        Value::Null
    );

    // The socket follows changes from its first snapshot on.
    let mut socket = downloads_socket(&app, &token).await;
    let first = next_frame(&mut socket).await.payload;
    assert!(matches!(first, Some(Payload::Snapshot(_))), "{first:?}");
    let mut next_link_change = async || -> StreamerDanmuLink {
        loop {
            if let Some(Payload::StreamerDanmuLink(link)) = next_frame(&mut socket).await.payload {
                return link;
            }
        }
    };
    danmu.drop_connection();
    let down = next_link_change().await;
    assert_eq!(down.streamer_id, id);
    let since: jiff::Timestamp = app.streamer(&token, &id).await["danmu_down_since"]
        .as_str()
        .expect("the streamer shows the outage")
        .parse()
        .expect("a timestamp");
    assert_eq!(down.down_since_ms, Some(since.as_millisecond()));

    danmu.wait_for_connection(2).await;
    danmu.chat("viewer-1", "after");
    danmu.establish();
    let restored = next_link_change().await;
    assert_eq!(restored.streamer_id, id);
    assert_eq!(restored.down_since_ms, None);
    assert_eq!(
        app.streamer(&token, &id).await["danmu_down_since"],
        Value::Null
    );

    room.set_offline();
    room.end();
    let session_id = app.ended_session_id(&token, &id).await;
    let outputs = outputs(&app, &token, &session_id, 2).await;
    let xml = outputs[0]["file_path"].as_str().expect("danmu path");
    let contents = std::fs::read_to_string(xml).expect("read the danmu XML");
    assert!(
        contents.contains(">before</d>") && contents.contains(">after</d>"),
        "{contents}"
    );

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_paired_segment_pipeline_receives_the_segments_video_and_danmu() {
    let fake = FakePlatform::start().await;
    let room = fake.room("paired");
    let danmu = FakeDanmu::of(&room);
    room.set_live(room.live("Paired"));
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;

    let session_id = record(
        &app,
        &token,
        &room,
        &danmu,
        json!({ "record_danmu": true, "paired_segment_pipeline": succeed("paired") }),
        &[("viewer-1", "hello")],
    )
    .await;

    let outputs = outputs(&app, &token, &session_id, 2).await;
    let xml = outputs[0]["file_path"].as_str().expect("danmu path");
    let video = outputs[1]["file_path"].as_str().expect("video path");

    let dag = eventually(WAIT, "the paired workflow to finish", || async {
        let dags = app.dags(&token, &session_id).await;
        assert!(dags.len() <= 1, "unexpected workflows: {dags:?}");
        dags.into_iter()
            .find(|dag| TERMINAL_DAG_STATUSES.contains(&dag["status"].as_str().unwrap_or_default()))
    })
    .await;
    assert_eq!(dag["name"], "paired", "{dag}");
    assert_eq!(dag["status"], "COMPLETED", "{dag}");

    let dag_id = dag["id"].as_str().expect("dag id");
    let jobs = app
        .get_ok(&format!("/api/pipeline/jobs?pipeline_id={dag_id}"), &token)
        .await;
    let jobs = jobs["items"].as_array().expect("job items");
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert_eq!(jobs[0]["input_path"], json!([video, xml]), "{jobs:?}");

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_record_danmu_no_danmu_is_collected_and_no_paired_pipeline_runs() {
    let fake = FakePlatform::start().await;
    let room = fake.room("quiet");
    let danmu = FakeDanmu::of(&room);
    room.set_live(room.live("Quiet"));
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;

    let session_id = record(
        &app,
        &token,
        &room,
        &danmu,
        json!({ "record_danmu": false, "paired_segment_pipeline": succeed("paired") }),
        &[],
    )
    .await;

    // The backend decides on the session-complete workflow only after the
    // segment's own work, so nothing is added for the session after it.
    app.wait_for_session_complete_decision(&session_id).await;
    let outputs = outputs(&app, &token, &session_id, 1).await;
    assert_eq!(outputs[0]["format"], "VIDEO", "{outputs:?}");
    assert_eq!(xml_files(app.output_dir()), Vec::<String>::new());
    let dags = app
        .get_ok(
            &format!("/api/pipeline/dags?session_id={session_id}"),
            &token,
        )
        .await;
    assert_eq!(dags["dags"], json!([]), "{dags}");
    assert_eq!(danmu.connections(), 0);

    // The session says why its paired-segment pipeline never ran.
    let notes = eventually(WAIT, "the session's pipeline notes", || async {
        let session = app
            .get_ok(&format!("/api/sessions/{session_id}"), &token)
            .await;
        let notes = session["pipeline_notes"].clone();
        (!notes.is_null()).then_some(notes)
    })
    .await;
    let skipped = &notes["paired_skipped"];
    assert_eq!(skipped["reason"], "danmu_disabled", "{notes}");
    assert_eq!(skipped["total"], 1, "{notes}");
    assert_eq!(
        skipped["segments"].as_array().map(Vec::len),
        Some(1),
        "{notes}"
    );

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_streamer_that_turns_off_end_stream_on_danmu_close_keeps_recording() {
    let fake = FakePlatform::start().await;
    let kept_room = fake.room("kept");
    let kept_danmu = FakeDanmu::of(&kept_room);
    kept_room.set_live(kept_room.live("Kept"));
    let ended_room = fake.room("ended");
    let ended_danmu = FakeDanmu::of(&ended_room);
    ended_room.set_live(ended_room.live("Ended"));
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;

    // The platform leaves the option unset, which ends a recording on the signal.
    let kept = app
        .watch(
            &token,
            "Kept",
            &kept_room,
            json!({
                "record_danmu": true,
                "platform_extras": { "end_stream_on_danmu_stream_closed": false },
            }),
        )
        .await;
    let ended = app
        .watch(
            &token,
            "Ended",
            &ended_room,
            json!({ "record_danmu": true }),
        )
        .await;
    for (room, danmu) in [(&kept_room, &kept_danmu), (&ended_room, &ended_danmu)] {
        room.wait_for_media_connection(1).await;
        danmu.wait_for_connection(1).await;
        room.push(FlvLoop::tiny().stream(1));
    }

    // Danmu events are handled one at a time in the order they are sent, and a
    // collector passes the signal on before it disconnects. So once the second
    // session has ended, the first signal has been handled too.
    kept_danmu.close_stream();
    eventually(WAIT, "the kept room's collector to stop", || async {
        kept_danmu.is_released().then_some(())
    })
    .await;
    // Offline, so the next check does not start a new session.
    ended_room.set_offline();
    ended_danmu.close_stream();
    app.ended_session_id(&token, &ended).await;

    assert!(!kept_room.media_closed(), "the kept recording was stopped");
    let sessions = app.sessions(&token, &kept).await;
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(sessions[0]["is_live"], true, "{sessions:?}");

    kept_room.broadcast_ends(1);
    app.ended_session_id(&token, &kept).await;
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn title_change_splits_segment_with_new_filename_only_when_enabled() {
    let fake = FakePlatform::start().await;
    let split_room = fake.room("split-title");
    let split_danmu = FakeDanmu::of(&split_room);
    split_room.set_live(split_room.live("Part One"));

    let ctrl_room = fake.room("keep-title");
    let ctrl_danmu = FakeDanmu::of(&ctrl_room);
    ctrl_room.set_live(ctrl_room.live("Part One"));

    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;

    let split_streamer = app
        .watch(
            &token,
            "Splitter",
            &split_room,
            json!({
                "record_danmu": true,
                "output_filename_template": "{streamer}-{title}-%i",
                "platform_extras": { "split_on_title_change": true },
            }),
        )
        .await;
    let ctrl_streamer = app
        .watch(
            &token,
            "Keeper",
            &ctrl_room,
            json!({
                "record_danmu": true,
                "output_filename_template": "{streamer}-{title}-%i",
            }),
        )
        .await;

    let mut split_flv = FlvLoop::tiny();
    let mut ctrl_flv = FlvLoop::tiny();
    for (room, danmu, flv) in [
        (&split_room, &split_danmu, &mut split_flv),
        (&ctrl_room, &ctrl_danmu, &mut ctrl_flv),
    ] {
        room.wait_for_media_connection(1).await;
        danmu.wait_for_connection(1).await;
        room.push(flv.stream(1));
    }

    eventually(WAIT, "initial danmu XML files for both rooms", || async {
        let xmls = xml_files(app.output_dir());
        let has_split = xmls.iter().any(|p| p.contains("Splitter-Part One"));
        let has_ctrl = xmls.iter().any(|p| p.contains("Keeper-Part One"));
        (has_split && has_ctrl).then_some(())
    })
    .await;

    split_danmu.chat("viewer-1", "first part");
    ctrl_danmu.chat("viewer-1", "first part");

    split_danmu.change_title("Part Two");
    ctrl_danmu.change_title("Part Two");

    // `AddSessionTitle` commits right after `SplitOnTitleChange` is dispatched,
    // so once both sessions report "Part Two", the split request is queued.
    eventually(WAIT, "both sessions to record Part Two", || async {
        let split_sessions = app.sessions(&token, &split_streamer).await;
        let ctrl_sessions = app.sessions(&token, &ctrl_streamer).await;
        let split_updated = split_sessions
            .first()
            .is_some_and(|s| s["title"] == "Part Two");
        let ctrl_updated = ctrl_sessions
            .first()
            .is_some_and(|s| s["title"] == "Part Two");
        (split_updated && ctrl_updated).then_some(())
    })
    .await;

    split_room.push(split_flv.next_loop());
    ctrl_room.push(ctrl_flv.next_loop());

    eventually(WAIT, "second danmu XML file with Part Two", || async {
        xml_files(app.output_dir())
            .iter()
            .any(|p| p.contains("Splitter-Part Two"))
            .then_some(())
    })
    .await;

    split_danmu.chat("viewer-2", "second part");
    ctrl_danmu.chat("viewer-2", "second part");
    split_room.push(split_flv.next_loop());
    ctrl_room.push(ctrl_flv.next_loop());

    for room in [&split_room, &ctrl_room] {
        room.set_offline();
        room.end();
    }

    let split_session_id = app.ended_session_id(&token, &split_streamer).await;
    let ctrl_session_id = app.ended_session_id(&token, &ctrl_streamer).await;

    let split_outputs = outputs(&app, &token, &split_session_id, 4).await;
    assert_eq!(
        split_outputs
            .iter()
            .filter(|o| o["format"] == "VIDEO")
            .count(),
        2,
        "{split_outputs:?}"
    );
    assert_eq!(
        split_outputs
            .iter()
            .filter(|o| o["format"] == "DANMU_XML")
            .count(),
        2,
        "{split_outputs:?}"
    );

    let split_segments = app.segments(&token, &split_session_id).await;
    assert_eq!(split_segments.len(), 2, "{split_segments:?}");
    assert_eq!(split_segments[0]["segment_index"], 0);
    assert_eq!(split_segments[0]["split_reason_code"], "title_change");
    assert_eq!(
        split_segments[0]["split_reason_details"],
        json!({ "from": "Part One", "to": "Part Two" })
    );
    let seg0_path = split_segments[0]["file_path"]
        .as_str()
        .expect("segment 0 path");
    assert!(seg0_path.contains("Part One"), "{seg0_path}");
    assert!(split_segments[0]["size_bytes"].as_u64().unwrap_or(0) > 0);
    let seg0_xml = Path::new(seg0_path).with_extension("xml");
    let seg0_xml_body = std::fs::read_to_string(&seg0_xml).expect("read segment 0 XML");
    assert!(seg0_xml_body.contains("first part"), "{seg0_xml_body}");
    assert!(!seg0_xml_body.contains("second part"), "{seg0_xml_body}");

    assert_eq!(split_segments[1]["segment_index"], 1);
    assert!(
        split_segments[1]["split_reason_code"].is_null(),
        "{split_segments:?}"
    );
    let seg1_path = split_segments[1]["file_path"]
        .as_str()
        .expect("segment 1 path");
    assert!(seg1_path.contains("Part Two"), "{seg1_path}");
    assert!(split_segments[1]["size_bytes"].as_u64().unwrap_or(0) > 0);
    let seg1_xml = Path::new(seg1_path).with_extension("xml");
    let seg1_xml_body = std::fs::read_to_string(&seg1_xml).expect("read segment 1 XML");
    assert!(seg1_xml_body.contains("second part"), "{seg1_xml_body}");
    assert!(!seg1_xml_body.contains("first part"), "{seg1_xml_body}");

    let persisted_xml_paths: Vec<_> = split_outputs
        .iter()
        .filter(|o| o["format"] == "DANMU_XML")
        .filter_map(|o| o["file_path"].as_str())
        .map(PathBuf::from)
        .collect();
    assert!(persisted_xml_paths.contains(&seg0_xml), "{split_outputs:?}");
    assert!(persisted_xml_paths.contains(&seg1_xml), "{split_outputs:?}");

    // Control streamer with split_on_title_change disabled stays on one segment
    // while still persisting the updated session title and keeping all chat in one XML.
    let ctrl_outputs = outputs(&app, &token, &ctrl_session_id, 2).await;
    assert_eq!(ctrl_outputs[0]["format"], "DANMU_XML", "{ctrl_outputs:?}");
    assert_eq!(ctrl_outputs[1]["format"], "VIDEO", "{ctrl_outputs:?}");
    let ctrl_xml_path = ctrl_outputs[0]["file_path"]
        .as_str()
        .expect("control XML path");
    let ctrl_xml_body = std::fs::read_to_string(ctrl_xml_path).expect("read control XML");
    assert!(ctrl_xml_body.contains("first part"), "{ctrl_xml_body}");
    assert!(ctrl_xml_body.contains("second part"), "{ctrl_xml_body}");
    let ctrl_segments = app.segments(&token, &ctrl_session_id).await;
    assert_eq!(ctrl_segments.len(), 1, "{ctrl_segments:?}");
    assert!(
        ctrl_segments[0]["split_reason_code"].is_null(),
        "{ctrl_segments:?}"
    );
    let ctrl_session = app.session(&token, &ctrl_session_id).await;
    assert_eq!(ctrl_session["title"], "Part Two", "{ctrl_session}");

    app.shutdown().await;
}
