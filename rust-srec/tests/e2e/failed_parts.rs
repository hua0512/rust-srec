//! What a session-complete workflow may remove when the workflow of one
//! recording part failed: the files of that part stay, because they may be
//! the only good copy, and those of the other parts go.

use std::path::Path;

use serde_json::{Value, json};

use crate::support::{
    FakePlatform, FlvLoop, Seed, TestApp, WAIT, eventually, file_name, files_under, inline, now_ms,
    seeded_streamer, sql_text,
};

/// A folder and the name of a file in it that a copy step fails on.
type Obstacle = (&'static str, &'static str);

/// Sessions of two parts, each with what fails a copy step of part 1 and the
/// reason the job log gives for keeping that part's files.
const SESSIONS: [(&str, Option<Obstacle>, Option<&str>); 4] = [
    (
        "video-failed",
        Some(("backup", "part1.flv")),
        Some("the video workflow of this recording part failed"),
    ),
    (
        "chat-failed",
        Some(("backup", "part1.xml")),
        Some("the chat workflow of this recording part failed"),
    ),
    (
        "paired-failed",
        Some(("paired", "part1.flv")),
        Some("the video and chat workflow of this recording part failed"),
    ),
    ("none-failed", None, None),
];

fn write(path: &Path, contents: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("create the folder");
    std::fs::write(path, contents).expect("write the file");
}

/// Write both parts of `session` with their chat into its folder.
fn write_parts(root: &Path, session: &str) {
    let folder = root.join("recordings").join(session);
    for part in ["part1", "part2"] {
        write(
            &folder.join(part).with_extension("flv"),
            FlvLoop::tiny().stream(2),
        );
        write(&folder.join(part).with_extension("xml"), "<i></i>");
    }
}

/// An ended session with two stored parts and their chat, whose workflows
/// startup recovery still has to run.
fn owed_session(root: &Path, id: &str, streamer_id: &str) -> String {
    let ended = now_ms() - 60_000;
    let started = ended - 600_000;
    let mut sql = format!(
        "INSERT INTO live_sessions (id, streamer_id, streamer_name, start_time, end_time, \
             titles, total_size_bytes, session_complete_dispatched) \
         VALUES ('{id}', '{streamer_id}', '{streamer_id}', {started}, {ended}, '[]', 18, 0);\n"
    );
    for index in 0..2 {
        let part = root
            .join("recordings")
            .join(id)
            .join(format!("part{}", index + 1));
        let video = sql_text(&part.with_extension("flv").to_string_lossy());
        let chat = sql_text(&part.with_extension("xml").to_string_lossy());
        sql.push_str(&format!(
            "INSERT INTO session_segments (id, session_id, segment_index, file_path, \
                 duration_secs, size_bytes, created_at, completed_at, persisted_at) \
             VALUES ('{id}-{index}', '{id}', {index}, {video}, 10.0, 9, {ended}, {ended}, \
                 {ended});\n\
             INSERT INTO media_outputs (id, session_id, file_path, file_type, size_bytes, \
                 created_at) \
             VALUES ('{id}-{index}-chat', '{id}', {chat}, 'DANMU_XML', 9, {ended});\n"
        ));
    }
    sql
}

/// A `copy_move` copy into `root/{folder}/{session_id}` that fails on a file
/// that is already there.
fn copy_into(root: &Path, folder: &str) -> Value {
    let destination = root.join(folder).join("{session_id}");
    inline(
        "copy",
        "copy_move",
        json!({
            "operation": "copy",
            "destination": destination.to_string_lossy(),
            "exclude_patterns": ["backup"],
        }),
        &[],
    )
}

/// A seed whose parts are copied to a backup folder by the segment workflow
/// and to another one by the paired workflow, before `session_complete` runs.
fn seed(root: &Path, fake: &FakePlatform, session_complete: &Value) -> Seed {
    let room = fake.room("parts");
    let mut rows = seeded_streamer(
        "parts",
        &room,
        "DISABLED",
        &[(
            "streamer_specific_config",
            &sql_text(r#"{"record_danmu":true}"#),
        )],
    );
    for (session, obstacle, _) in SESSIONS {
        write_parts(root, session);
        if let Some((folder, name)) = obstacle {
            write(&root.join(folder).join(session).join(name), "earlier file");
        }
        rows.push_str(&owed_session(root, session, "parts"));
    }
    let segment = json!({
        "name": "segment",
        // The first step hands the recorded file itself to the later stages.
        "steps": [
            inline("pass", "execute", json!({ "command": "exit 0" }), &[]),
            copy_into(root, "backup"),
        ],
    });
    let paired = json!({ "name": "paired", "steps": [copy_into(root, "paired")] });
    Seed::live()
        .platform("pipeline", sql_text(&segment.to_string()))
        .platform("paired_segment_pipeline", sql_text(&paired.to_string()))
        .session_complete_pipeline(session_complete)
        .rows(&rows)
}

/// Wait for the session-complete workflow of `session` and return its detail.
async fn session_complete(app: &TestApp, token: &str, session: &str) -> Value {
    let dag_id = eventually(WAIT, "the session-complete workflow", || async {
        app.dags(token, session)
            .await
            .iter()
            .find(|dag| dag["name"] == "session-complete")
            .map(|dag| dag["id"].as_str().expect("id").to_owned())
    })
    .await;
    app.settled_dag(token, &dag_id).await
}

/// The names left in the recording folder of `session`.
fn recordings_left(root: &Path, session: &str) -> Vec<String> {
    let mut names: Vec<String> = files_under(&root.join("recordings").join(session))
        .iter()
        .map(|path| file_name(path).to_owned())
        .collect();
    names.sort();
    names
}

/// Every session finished `step_id` with only the files of its failed part
/// left, and its job log names each of them with the workflow that failed.
async fn assert_only_failed_parts_are_kept(app: &TestApp, token: &str, root: &Path, step_id: &str) {
    for (session, _, reason) in SESSIONS {
        let dag = session_complete(app, token, session).await;
        assert_eq!(dag["status"], "COMPLETED", "{session}: {dag}");
        let kept = recordings_left(root, session);
        let job_id = crate::support::step(&dag, step_id)["job_id"]
            .as_str()
            .expect("job id");
        let logs = app
            .get_items(
                &format!("/api/pipeline/jobs/{job_id}/logs?limit=1000"),
                token,
            )
            .await;
        let messages: Vec<&str> = logs
            .iter()
            .filter_map(|entry| entry["message"].as_str())
            .filter(|message| message.starts_with("Keeping "))
            .collect();
        let Some(reason) = reason else {
            assert_eq!(kept, Vec::<String>::new(), "{session}");
            assert_eq!(messages, Vec::<&str>::new(), "{session}");
            continue;
        };
        assert_eq!(kept, ["part1.flv", "part1.xml"], "{session}");
        for name in kept {
            let path = root.join("recordings").join(session).join(name);
            let expected = format!("Keeping {}: {reason}", path.display());
            assert!(
                messages.contains(&expected.as_str()),
                "{expected}: {messages:?}"
            );
        }
    }
}

/// The failure is found again after a restart, when the coordinator rebuilds
/// the session from its stored workflows, and also when the backend stopped
/// before it stored the workflow that fails, or while that workflow was queued
/// and chat recording has been switched off since.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delete_after_the_stream_keeps_the_files_of_parts_whose_workflow_failed() {
    let fake = FakePlatform::start().await;
    // Kept outside the app's data directory, which is created at boot.
    let files = tempfile::tempdir().expect("create the files directory");
    let root = files.path();
    let delete = json!({
        "name": "session-complete",
        "steps": [inline("delete", "delete", json!({ "include_paired_outputs": true }), &[])],
    });
    let app = TestApp::start_with(seed(root, &fake, &delete)).await;
    let token = app.admin_token().await;
    assert_only_failed_parts_are_kept(&app, &token, root, "delete").await;

    // As if the backend had stopped before the stream ended: with every part
    // done, then with the chat workflow of a part not created yet, then with it
    // queued.
    const CHAT: &str =
        "session_id = 'chat-failed' AND segment_source = 'danmu' AND segment_index = 0";
    let mut app = app;
    for left_undone in [
        String::new(),
        format!("DELETE FROM dag_execution WHERE {CHAT};"),
        format!(
            "UPDATE streamers SET streamer_specific_config = '{{\"record_danmu\":false}}'; \
             UPDATE job SET status = 'PENDING', started_at = NULL, completed_at = NULL, \
                 error = NULL \
             WHERE id IN (SELECT job_id FROM dag_step_execution \
                 WHERE dag_id IN (SELECT id FROM dag_execution WHERE {CHAT})); \
             UPDATE dag_step_execution SET status = 'PENDING' \
             WHERE dag_id IN (SELECT id FROM dag_execution WHERE {CHAT}); \
             UPDATE dag_execution SET status = 'PROCESSING', completed_steps = 0, \
                 failed_steps = 0, completed_at = NULL, error = NULL \
             WHERE {CHAT};"
        ),
    ] {
        app.run_sql(&format!(
            "DELETE FROM dag_execution WHERE segment_source = 'session_complete'; \
             UPDATE live_sessions SET session_complete_dispatched = 0; {left_undone}"
        ))
        .await;
        for (session, ..) in SESSIONS {
            write_parts(root, session);
        }
        app = app.restart().await;
        assert_only_failed_parts_are_kept(&app, &token, root, "delete").await;
    }

    app.shutdown().await;
}

/// A move leaves the kept files where they are and hands them on, so that a
/// later step still gets them, and that step keeps them too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_after_the_stream_leaves_the_files_of_failed_parts_in_place() {
    let fake = FakePlatform::start().await;
    let files = tempfile::tempdir().expect("create the files directory");
    let root = files.path();
    let archive = root.join("archive").join("{session_id}");
    let workflow = json!({
        "name": "session-complete",
        "steps": [
            inline(
                "move",
                "copy_move",
                json!({
                    "operation": "move",
                    "destination": archive.to_string_lossy(),
                    "exclude_patterns": ["backup"],
                }),
                &[],
            ),
            inline("delete", "delete", json!({}), &["move"]),
        ],
    });
    let app = TestApp::start_with(seed(root, &fake, &workflow)).await;
    let token = app.admin_token().await;
    assert_only_failed_parts_are_kept(&app, &token, root, "move").await;
    assert_only_failed_parts_are_kept(&app, &token, root, "delete").await;
    // The delete step got what the move step handed on: the moved files.
    assert_eq!(
        files_under(&root.join("archive")),
        Vec::<std::path::PathBuf>::new()
    );

    app.shutdown().await;
}

/// A job stored without the list of failed parts, as releases before it did,
/// still runs and removes everything it was given.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_delete_that_does_not_say_which_parts_failed_removes_every_file() {
    let fake = FakePlatform::start().await;
    let files = tempfile::tempdir().expect("create the files directory");
    let root = files.path();
    let delete = json!({
        "name": "session-complete",
        "steps": [inline("delete", "delete", json!({}), &[])],
    });
    let app = TestApp::start_with(seed(root, &fake, &delete)).await;
    let token = app.admin_token().await;
    for (session, ..) in SESSIONS {
        session_complete(&app, &token, session).await;
    }
    assert_eq!(
        app.query_i64(
            "SELECT COUNT(*) FROM job \
             WHERE json_extract(state, '$.manifest.failed_segments') IS NOT NULL"
        )
        .await,
        3
    );

    // Queued again, without the list.
    app.run_sql(
        "UPDATE dag_execution SET status = 'PROCESSING', completed_steps = 0, \
             completed_at = NULL, \
             input_manifest = json_remove(input_manifest, '$.failed_segments') \
         WHERE segment_source = 'session_complete'; \
         UPDATE dag_step_execution SET status = 'PENDING', outputs = NULL, outcome = NULL \
         WHERE step_id = 'delete'; \
         UPDATE job SET status = 'PENDING', started_at = NULL, completed_at = NULL, \
             execution_info = NULL, state = json_remove(state, '$.manifest.failed_segments') \
         WHERE job_type = 'delete';",
    )
    .await;
    let app = app.restart().await;
    for (session, ..) in SESSIONS {
        let dag = session_complete(&app, &token, session).await;
        assert_eq!(dag["status"], "COMPLETED", "{session}: {dag}");
        assert_eq!(
            recordings_left(root, session),
            Vec::<String>::new(),
            "{session}"
        );
    }

    app.shutdown().await;
}

/// Every option that removes a video after ffmpeg or rclone used it leaves
/// the video of a failed part, and removes the others.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires ffmpeg with libx264 and libass, and rclone"]
async fn steps_that_remove_their_input_after_the_stream_keep_the_videos_of_failed_parts() {
    const ASS: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 32\nPlayResY: 32\n\n\
        [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, Alignment\n\
        Style: Default,Sans,8,&H00FFFFFF,2\n\n\
        [Events]\nFormat: Layer, Start, End, Style, Text\n\
        Dialogue: 0,0:00:00.00,0:00:04.00,Default,hi\n";
    for processor in ["remux", "merge", "metadata", "ass_burnin", "rclone"] {
        let fake = FakePlatform::start().await;
        let files = tempfile::tempdir().expect("create the files directory");
        let root = files.path();
        let uploads = root.join("uploads");
        let config = match processor {
            "ass_burnin" => json!({ "delete_source_videos_on_success": true }),
            "rclone" => json!({
                "operation": "move",
                "destination_root": uploads.join("{session_id}").to_string_lossy(),
                "args": ["--delete-empty-src-dirs"],
            }),
            "merge" => json!({
                "remove_input_on_success": true,
                "delete_source_xml_on_success": true,
            }),
            _ => json!({ "remove_input_on_success": true }),
        };
        let workflow = json!({
            "name": "session-complete",
            "steps": [inline("step", processor, config, &[])],
        });
        let seed = seed(root, &fake, &workflow);
        for (session, ..) in SESSIONS {
            for name in ["part1.ass", "part2.ass"] {
                write(&root.join("recordings").join(session).join(name), ASS);
            }
        }
        let app = TestApp::start_with(seed).await;
        let token = app.admin_token().await;

        for (session, _, reason) in SESSIONS {
            let dag = session_complete(&app, &token, session).await;
            assert_eq!(dag["status"], "COMPLETED", "{processor} {session}: {dag}");
            let left = recordings_left(root, session);
            let has = |name: &str| left.iter().any(|left| left == name);
            assert_eq!(
                (has("part1.flv"), has("part2.flv")),
                (reason.is_some(), false),
                "{processor} {session}: {left:?}"
            );
            if processor == "merge" {
                assert_eq!(
                    (has("part1.xml"), has("part2.xml")),
                    (reason.is_some(), false),
                    "{session}: {left:?}"
                );
            }
            if processor == "rclone" {
                let uploaded = files_under(&uploads.join(session));
                for name in ["part1.flv", "part2.flv"] {
                    assert!(
                        uploaded.iter().any(|path| file_name(path) == name),
                        "{session}: {uploaded:?}"
                    );
                }
            }
        }
        app.shutdown().await;
    }
}
