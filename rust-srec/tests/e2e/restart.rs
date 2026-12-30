//! What a restart keeps: [`TestApp::restart`] shuts the backend down and
//! starts a new one on the same data directory, as restarting the process
//! does.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::support::{
    BackendProcess, FakePlatform, FlvLoop, Seed, TestApp, WAIT, eventually, files_under, id_of,
    now_ms, seeded_streamer, sql_text, succeed,
};

/// A restart in the middle of a recording keeps its session: the stopped
/// part is stored, the new backend's first check finds the room still live
/// and records on into the same session, and the session-complete workflow
/// runs once, when the broadcast ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_during_a_recording_continues_the_same_session() {
    let fake = FakePlatform::start().await;
    let room = fake.room("restarted");
    room.set_live(room.live("Through a restart"));
    let app =
        TestApp::start_with(Seed::live().session_complete_pipeline(&succeed("after-restart")))
            .await;
    let token = app.admin_token().await;
    let id = id_of(
        &app.create_enabled_streamer(&token, json!({ "name": "Restarted", "url": room.url() }))
            .await,
    );

    let mut flv = FlvLoop::tiny();
    room.wait_for_media_connection(1).await;
    room.push(flv.stream(1));
    eventually(WAIT, "the recording to be opened", || async {
        (!files_under(app.output_dir()).is_empty()).then_some(())
    })
    .await;
    let sessions_path = format!("/api/sessions?streamer_id={id}&include_empty=true");
    let before = app.get_ok(&sessions_path, &token).await["items"].clone();
    let session_id = id_of(&before[0]);

    let app = app
        .restart_with(|| async {
            eventually(WAIT, "the old backend to stop recording", || async {
                room.media_closed().then_some(())
            })
            .await;
        })
        .await;
    room.wait_for_media_connection(2).await;
    room.push(flv.stream(1));
    room.set_offline();
    room.end();

    let session = eventually(WAIT, "the session to end", || async {
        let sessions = app.get_ok(&sessions_path, &token).await["items"].clone();
        let sessions = sessions.as_array().expect("session items");
        assert_eq!(sessions.len(), 1, "{sessions:?}");
        (sessions[0]["is_live"] == false).then(|| sessions[0].clone())
    })
    .await;
    assert_eq!(id_of(&session), session_id);
    let detail = app
        .get_ok(&format!("/api/sessions/{session_id}"), &token)
        .await;
    let ends: Vec<&Value> = detail["events"]
        .as_array()
        .expect("session events")
        .iter()
        .filter(|event| event["kind"] == "session_ended")
        .collect();
    assert_eq!(ends.len(), 1, "{detail}");
    assert_eq!(
        ends[0]["payload"]["cause"],
        json!({ "type": "streamer_offline" })
    );

    let page = app
        .get_ok(&format!("/api/sessions/{session_id}/segments"), &token)
        .await;
    let mut parts: Vec<PathBuf> = page["items"]
        .as_array()
        .expect("segment items")
        .iter()
        .map(|segment| PathBuf::from(segment["file_path"].as_str().expect("file path")))
        .collect();
    parts.sort();
    assert_eq!(parts.len(), 2, "{page}");
    assert_eq!(files_under(app.output_dir()), parts);

    let dags = eventually(WAIT, "the session-complete workflow", || async {
        let dags = app
            .get_ok(
                &format!("/api/pipeline/dags?session_id={session_id}"),
                &token,
            )
            .await["dags"]
            .clone();
        let dags = dags.as_array().expect("dags").clone();
        (dags.iter().any(|dag| dag["status"] == "COMPLETED")).then_some(dags)
    })
    .await;
    assert_eq!(dags.len(), 1, "{dags:?}");
    assert_eq!(dags[0]["name"], "after-restart");

    app.shutdown().await;
}

/// A backend killed in the middle of a recording gets no chance to store
/// anything. The next one finds the room still live and records on into the
/// session the first one opened, and leaves the interrupted file where it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_during_a_recording_continues_the_same_session() {
    BackendProcess::serve_if_requested().await;
    let fake = FakePlatform::start().await;
    let room = fake.room("crashed");
    room.set_live(room.live("Through a crash"));
    let backend = BackendProcess::start(
        "restart::a_crash_during_a_recording_continues_the_same_session",
        &seeded_streamer("crashed", &room, "NOT_LIVE", &[]),
    );
    let mut flv = FlvLoop::tiny();
    room.wait_for_media_connection(1).await;
    room.push(flv.stream(1));
    let interrupted = eventually(WAIT, "the recording to be opened", || async {
        files_under(&backend.output_dir()).pop()
    })
    .await;

    let app = backend.kill_and_restart().await;
    let token = app.admin_token().await;
    room.wait_for_media_connection(2).await;
    room.push(flv.stream(1));
    room.set_offline();
    room.end();

    // The first backend opened a session before its recording, so this fails
    // on a second one if the new backend did not take that session over.
    let session = app.ended_session(&token, "crashed").await;
    let ends: Vec<&Value> = session["events"]
        .as_array()
        .expect("session events")
        .iter()
        .filter(|event| event["kind"] == "session_ended")
        .collect();
    assert_eq!(ends.len(), 1, "{session}");
    assert_eq!(
        ends[0]["payload"]["cause"],
        json!({ "type": "streamer_offline" })
    );
    // A segment is listed once it is finished, which nothing did for the
    // interrupted file.
    let segments = app.segments(&token, &id_of(&session)).await;
    assert_eq!(segments.len(), 1, "{segments:?}");
    let recorded = PathBuf::from(segments[0]["file_path"].as_str().expect("file path"));
    let mut files = vec![interrupted, recorded];
    files.sort();
    assert_eq!(files_under(app.output_dir()), files);

    app.shutdown().await;
}

/// A job still running when the backend stops is run again by the next one,
/// and a job that was waiting for a worker still runs; both workflows
/// complete.
///
/// Runs only on Unix: it needs a job that keeps running (`sleep`) the first
/// time and succeeds the second.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_runs_again_the_job_it_interrupted_and_the_jobs_still_queued() {
    // The shutdown lets a running job finish for 10 s before stopping it;
    // this job would run 30 s, so the wait proves nothing.
    rust_srec::pipeline::override_shutdown_drain_grace(std::time::Duration::from_millis(100));
    // One CPU worker, so the second workflow waits behind the first.
    let app = TestApp::start_seeded("UPDATE global_config SET max_concurrent_cpu_jobs = 1;").await;
    let token = app.admin_token().await;
    let input = app.write_output_file("restart/clip.flv", "clip");
    let marker = app.output_path("restart/started");
    let create = async |name: &str, command: &str| {
        let created = app
            .post(
                "/api/pipeline/create",
                &token,
                &json!({
                    "session_id": "session-e2e",
                    "streamer_id": "streamer-e2e",
                    "input_paths": [input],
                    "dag": {
                        "name": name,
                        "steps": [{
                            "id": "run",
                            "step": {
                                "type": "inline",
                                "processor": "execute",
                                "config": { "command": command },
                            },
                            "depends_on": [],
                        }],
                    },
                }),
            )
            .await
            .expect_status(reqwest::StatusCode::CREATED);
        created.body["pipeline_id"]
            .as_str()
            .expect("pipeline_id")
            .to_owned()
    };
    let dag_job = async |app: &TestApp, dag_id: &str| {
        eventually(WAIT, &format!("a job for workflow {dag_id}"), || async {
            let dag = app
                .get_ok(&format!("/api/pipeline/dag/{dag_id}"), &token)
                .await;
            dag["steps"][0]["job_id"].as_str().map(str::to_owned)
        })
        .await
    };
    let job_status = async |app: &TestApp, job_id: &str| {
        app.get_ok(&format!("/api/pipeline/jobs/{job_id}"), &token)
            .await["status"]
            .clone()
    };

    let interrupted = create(
        "interrupted",
        &format!("test -e '{marker}' || (touch '{marker}' && sleep 30)"),
    )
    .await;
    let queued = create("queued", "exit 0").await;
    let interrupted_job = dag_job(&app, &interrupted).await;
    let queued_job = dag_job(&app, &queued).await;
    eventually(WAIT, "the first job to start", || async {
        (job_status(&app, &interrupted_job).await == "PROCESSING"
            && std::path::Path::new(&marker).exists())
        .then_some(())
    })
    .await;
    assert_eq!(job_status(&app, &queued_job).await, "PENDING");

    let app = app.restart().await;
    for dag_id in [&interrupted, &queued] {
        let status = app.settled_dag(&token, dag_id).await["status"].clone();
        assert_eq!(status, "COMPLETED", "{dag_id}");
    }
    for job_id in [&interrupted_job, &queued_job] {
        assert_eq!(job_status(&app, job_id).await, "COMPLETED", "{job_id}");
    }

    app.shutdown().await;
}

/// An ended session with `session_complete_dispatched` and one recorded part.
fn ended_session(id: &str, streamer_id: &str, dispatched: bool) -> String {
    let ended = now_ms() - 60_000;
    let started = ended - 600_000;
    format!(
        "INSERT INTO live_sessions (id, streamer_id, streamer_name, start_time, end_time, \
             titles, total_size_bytes, session_complete_dispatched) \
         VALUES ('{id}', '{streamer_id}', '{streamer_id}', {started}, {ended}, '[]', 1000, {});\n\
         INSERT INTO session_segments (id, session_id, segment_index, file_path, duration_secs, \
             size_bytes, created_at, completed_at, persisted_at) \
         VALUES ('{id}-part', '{id}', 0, '/recordings/{id}.flv', 10.0, 1000, {ended}, {ended}, \
             {ended});\n",
        i32::from(dispatched),
    )
}

/// Startup recovery runs what an ended session still owes, once: a part that was
/// stored without its segment workflow gets one, and the session-complete workflow
/// follows it. A session whose end was already dispatched gets nothing, and the next
/// start finds nothing owed. The streamer is disabled, so nothing but recovery acts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_recovery_runs_what_an_ended_session_still_owes_exactly_once() {
    let fake = FakePlatform::start().await;
    let room = fake.room("owed");
    let app = TestApp::start_with(
        Seed::live()
            .platform("pipeline", sql_text(&succeed("segment").to_string()))
            .session_complete_pipeline(&succeed("after-recovery"))
            .rows(&format!(
                "{}{}{}",
                seeded_streamer("owed", &room, "DISABLED", &[]),
                ended_session("owed-session", "owed", false),
                ended_session("old-session", "owed", true),
            )),
    )
    .await;
    let token = app.admin_token().await;

    let names = |dags: &[Value]| {
        let mut names: Vec<String> = dags
            .iter()
            .map(|dag| dag["name"].as_str().expect("name").to_owned())
            .collect();
        names.sort();
        names
    };
    let owed = eventually(WAIT, "the owed workflows to complete", || async {
        let dags = app.dags(&token, "owed-session").await;
        (dags.len() == 2 && dags.iter().all(|dag| dag["status"] == "COMPLETED")).then_some(dags)
    })
    .await;
    assert_eq!(names(&owed), ["after-recovery", "segment"]);
    assert_eq!(
        app.query_i64(
            "SELECT segment_index FROM dag_execution \
             WHERE session_id = 'owed-session' AND segment_source = 'video'"
        )
        .await,
        0
    );
    assert_eq!(
        app.query_i64(
            "SELECT session_complete_dispatched FROM live_sessions WHERE id = 'owed-session'"
        )
        .await,
        1
    );
    assert_eq!(app.dags(&token, "old-session").await, Vec::<Value>::new());

    // Startup recovery has finished when the restarted backend answers.
    let app = app.restart().await;
    assert_eq!(names(&app.dags(&token, "owed-session").await), names(&owed));
    assert_eq!(app.dags(&token, "old-session").await, Vec::<Value>::new());

    app.shutdown().await;
}

/// Streamers that a previous run stopped because their output folder was full
/// or unavailable are monitored again after a restart with a folder that can
/// be written, live or not, and lose the stored error. A streamer whose folder
/// still fails keeps its state and message without a request to the platform,
/// and one stopped for another reason or disabled stays that way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_resumes_streamers_whose_output_folder_works_again() {
    const BLOCKED: &str = "output-root blocked: /recordings (storage_full)";
    let fake = FakePlatform::start().await;
    let expired = (now_ms() - 60_000).to_string();
    let blocked = sql_text(BLOCKED);
    let stopped_by_folder = [("last_error", &*blocked), ("disabled_until", &*expired)];
    // No test directory can share this folder's first two components, which
    // group folders for the write check.
    let unavailable = if cfg!(windows) {
        r"C:\\srec-e2e-unavailable\\recordings"
    } else {
        "/srec-e2e-unavailable/recordings"
    };
    let unavailable = sql_text(&format!(r#"{{"output_folder":"{unavailable}"}}"#));
    let removed = sql_text("Streamer not found on platform");

    let offline = fake.room("offline");
    let live = fake.room("live");
    live.set_live(live.live("Back again"));
    // A check that found the streamer offline could clear the message alone.
    let unexplained = fake.room("unexplained");
    let still_failing = fake.room("still-failing");
    let not_found = fake.room("not-found");
    let fatal = fake.room("fatal");
    let disabled = fake.room("disabled");
    let mut seed = Seed::live();
    for row in [
        seeded_streamer("offline", &offline, "OUT_OF_SPACE", &stopped_by_folder),
        seeded_streamer("live", &live, "OUT_OF_SPACE", &stopped_by_folder),
        seeded_streamer("unexplained", &unexplained, "OUT_OF_SPACE", &[]),
        seeded_streamer(
            "still-failing",
            &still_failing,
            "OUT_OF_SPACE",
            &[
                stopped_by_folder[0],
                stopped_by_folder[1],
                ("streamer_specific_config", &unavailable),
            ],
        ),
        seeded_streamer(
            "not-found",
            &not_found,
            "NOT_FOUND",
            &[("last_error", &removed)],
        ),
        seeded_streamer("fatal", &fatal, "FATAL_ERROR", &stopped_by_folder),
        seeded_streamer("disabled", &disabled, "DISABLED", &stopped_by_folder),
    ] {
        seed = seed.rows(&row);
    }
    let app = TestApp::start_with(seed).await;
    let token = app.admin_token().await;

    for id in ["offline", "unexplained"] {
        let resumed = eventually(WAIT, &format!("{id} to resume"), || async {
            let streamer = app.streamer(&token, id).await;
            (streamer["state"] == "NOT_LIVE").then_some(streamer)
        })
        .await;
        assert!(resumed["last_error"].is_null(), "{id}: {resumed}");
        assert!(resumed["disabled_until"].is_null(), "{id}: {resumed}");
        app.wait_for_more_checks(&token, id, 2).await;
    }
    live.wait_for_media_connection(1).await;
    live.push(FlvLoop::tiny().stream(1));
    eventually(WAIT, "the live streamer's error to clear", || async {
        let streamer = app.streamer(&token, "live").await;
        (streamer["state"] == "LIVE" && streamer["last_error"].is_null()).then_some(())
    })
    .await;

    for (id, room, state) in [
        ("still-failing", &still_failing, "OUT_OF_SPACE"),
        ("fatal", &fatal, "FATAL_ERROR"),
        ("disabled", &disabled, "DISABLED"),
        ("not-found", &not_found, "NOT_FOUND"),
    ] {
        let streamer = app.streamer(&token, id).await;
        assert_eq!(streamer["state"], state, "{id}: {streamer}");
        assert!(streamer["last_error"].is_string(), "{id}: {streamer}");
        assert!(fake.requests_to(room, "status").is_empty(), "{id}");
    }
    assert_eq!(
        app.streamer(&token, "still-failing").await["last_error"],
        BLOCKED
    );

    live.set_offline();
    live.end();
    app.shutdown().await;
}
