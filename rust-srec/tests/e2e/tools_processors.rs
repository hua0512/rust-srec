//! Workflow processors running the real tools on real media: ffmpeg for
//! remux, metadata, audio extraction, subtitle burn-in and thumbnails, and
//! rclone for uploads.
//!
//! Each processor's argument building and output handling are pinned by its
//! unit tests with stand-in binaries; these scenarios check that the real
//! tools accept what the processors hand them and that the results reach
//! the API. They need ffmpeg, ffprobe and rclone on `PATH`, so they are
//! ignored in the plain suite; CI's tool-gated job runs them.

use std::collections::BTreeSet;
use std::path::Path;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::support::fake_danmu::FakeDanmu;
use crate::support::tools::{codecs, duration_secs, ffmpeg, packet_times, probe};
use crate::support::{
    FakePlatform, FlvLoop, Seed, TERMINAL_DAG_STATUSES, TestApp, WAIT, eventually, files_under,
    id_of, inline, step,
};

/// A four-second FLV recording of H.264 and AAC, written to `relative`
/// under the app's output directory.
fn recording(app: &TestApp, relative: &str) -> String {
    app.write_output_file(relative, FlvLoop::tiny().stream(2))
}

fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

fn read(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|error| panic!("read {path}: {error}"))
}

/// Panics unless the MP4 at `path` has its index (`moov`) ahead of its
/// media (`mdat`), so playback can start before the download ends.
#[track_caller]
fn assert_faststart(path: &str) {
    let bytes = read(path);
    let position = |atom: &[u8]| bytes.windows(4).position(|window| window == atom);
    let (moov, mdat) = (position(b"moov"), position(b"mdat"));
    assert!(
        moov.is_some() && mdat.is_some() && moov < mdat,
        "{path}: moov at {moov:?}, mdat at {mdat:?}"
    );
}

/// Run a workflow of `steps` on `inputs` and return its detail once it has
/// settled.
async fn run_workflow(app: &TestApp, token: &str, inputs: &[&str], steps: Vec<Value>) -> Value {
    let created = app
        .post(
            "/api/pipeline/create",
            token,
            &json!({
                "session_id": "session-e2e",
                "streamer_id": "streamer-e2e",
                "input_paths": inputs,
                "dag": { "name": "tools", "steps": steps },
            }),
        )
        .await
        .expect_status(StatusCode::CREATED);
    let dag_id = created.body["pipeline_id"]
        .as_str()
        .expect("pipeline_id")
        .to_owned();
    app.settled_dag(token, &dag_id).await
}

/// Panics unless a [`probe`] result has H.264 and AAC streams lasting about
/// `secs` seconds (the fixture has one video frame a second).
#[track_caller]
fn assert_media(probed: &Value, secs: f64) {
    let mut found = codecs(probed);
    found.sort_unstable();
    assert_eq!(found, ["aac", "h264"], "{probed}");
    let duration = duration_secs(probed);
    assert!((duration - secs).abs() <= 1.0, "{duration} s: {probed}");
}

/// Record six seconds of the fixture from a fake room until the room
/// goes offline, returning the streamer's id and the session's.
async fn record(
    app: &TestApp,
    token: &str,
    fake: &FakePlatform,
    name: &str,
    config: Value,
) -> (String, String) {
    let room = fake.room(&name.to_lowercase());
    room.set_live(room.live("Processed"));
    let streamer = id_of(
        &app.create_enabled_streamer(
            token,
            json!({ "name": name, "url": room.url(), "streamer_specific_config": config }),
        )
        .await,
    );
    room.wait_for_media_connection(1).await;
    room.push(FlvLoop::tiny().stream(3));
    room.set_offline();
    room.end();
    let session = app.ended_session_id(token, &streamer).await;
    (streamer, session)
}

/// The session's workflows once they have all finished.
async fn finished_dags(app: &TestApp, token: &str, session_id: &str) -> Vec<Value> {
    eventually(WAIT, "the session's workflows to finish", || async {
        let dags = app.dags(token, session_id).await;
        (!dags.is_empty()
            && dags.iter().all(|dag| {
                TERMINAL_DAG_STATUSES.contains(&dag["status"].as_str().unwrap_or_default())
            }))
        .then_some(dags)
    })
    .await
}

/// A remux writes an MP4 next to the recording with the same streams, its
/// index moved to the front so playback can start before the download ends,
/// and removes the recording when asked to.
#[tokio::test]
#[ignore = "requires ffmpeg and ffprobe"]
async fn remux_turns_a_flv_recording_into_a_faststart_mp4_and_removes_the_source() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let source = recording(&app, "rec/show.flv");

    let dag = run_workflow(
        &app,
        &token,
        &[&source],
        vec![inline(
            "remux",
            "remux",
            json!({ "remove_input_on_success": true }),
            &[],
        )],
    )
    .await;
    assert_eq!(dag["status"], "COMPLETED", "{dag}");
    let remuxed = app.output_path("rec/show.mp4");
    assert_eq!(step(&dag, "remux")["outputs"], json!([remuxed]));
    assert!(!exists(&source));

    let probed = probe(&remuxed).await;
    assert!(
        probed["format"]["format_name"]
            .as_str()
            .is_some_and(|name| name.contains("mp4")),
        "{probed}"
    );
    assert_media(&probed, 4.0);
    assert_faststart(&remuxed);

    app.shutdown().await;
}

/// The subtitle that the burn-in scenarios render.
const ASS: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 32\nPlayResY: 32\n\n\
    [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, Alignment\n\
    Style: Default,Sans,8,&H00FFFFFF,2\n\n\
    [Events]\nFormat: Layer, Start, End, Style, Text\n\
    Dialogue: 0,0:00:00.00,0:00:04.00,Default,hi\n";

/// Every step that can replace its source: the processor, its settings with
/// removal on, the inputs besides the recording, and its result.
fn replacing_steps() -> [(&'static str, Value, &'static [&'static str], &'static str); 4] {
    [
        (
            "remux",
            json!({ "remove_input_on_success": true }),
            &[],
            "show.mp4",
        ),
        (
            "metadata",
            json!({ "title": "Live", "remove_input_on_success": true }),
            &[],
            "show_meta.flv",
        ),
        (
            "merge",
            json!({ "format": "mp4", "remove_input_on_success": true }),
            &["next.flv"],
            "show_merged.mp4",
        ),
        (
            "ass_burnin",
            json!({
                "preset": "ultrafast",
                "passthrough_inputs": false,
                "delete_source_videos_on_success": true,
                "delete_source_ass_on_success": true,
            }),
            &["show.ass"],
            "show_burnin.flv",
        ),
    ]
}

/// Writes `recording` as `show.flv`, with `others` beside it, to a folder of
/// its own, runs `processor` on them and then a step that copies the result.
/// Returns the folder, the inputs and the finished workflow.
async fn replace_source(
    app: &TestApp,
    token: &str,
    folder: &str,
    recording_bytes: &[u8],
    (processor, config, others): (&str, Value, &[&str]),
) -> (String, Vec<String>, Value) {
    let mut inputs = vec![app.write_output_file(&format!("{folder}/show.flv"), recording_bytes)];
    for other in others {
        let path = format!("{folder}/{other}");
        inputs.push(if other.ends_with(".ass") {
            app.write_output_file(&path, ASS)
        } else {
            recording(app, &path)
        });
    }
    let copies = app.output_path(&format!("{folder}/copies"));
    let dag = run_workflow(
        app,
        token,
        &inputs.iter().map(String::as_str).collect::<Vec<_>>(),
        vec![
            inline("replace", processor, config, &[]),
            inline(
                "next",
                "copy_move",
                json!({ "operation": "copy", "destination": copies }),
                &["replace"],
            ),
        ],
    )
    .await;
    (copies, inputs, dag)
}

/// Zeroes a fifth of a file in its middle, as a bad disk region does. ffmpeg
/// skips it and still exits successfully.
fn damaged(recording: &[u8]) -> Vec<u8> {
    let mut bytes = recording.to_vec();
    let len = bytes.len();
    bytes[len * 2 / 5..len * 3 / 5].fill(0);
    bytes
}

/// ffmpeg drops the damaged part of a recording and reports success. Each step
/// that replaces its source then fails, so the original stays, the short
/// result is not published and no later step takes it for a finished file.
#[tokio::test]
#[ignore = "requires ffmpeg with libx264 and libass, and ffprobe"]
async fn a_result_that_lacks_content_fails_the_step_and_keeps_the_source() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let bytes = damaged(&FlvLoop::tiny().stream(10));

    for (processor, config, others, result) in replacing_steps() {
        let folder = format!("rec/{processor}");
        let (copies, inputs, dag) =
            replace_source(&app, &token, &folder, &bytes, (processor, config, others)).await;
        assert_eq!(dag["status"], "FAILED", "{processor}: {dag}");
        assert_eq!(read(&inputs[0]), bytes, "{processor}");
        assert!(inputs.iter().all(|input| exists(input)), "{processor}");
        let result = app.output_path(&format!("{folder}/{result}"));
        assert!(!exists(&result), "{processor} published {result}");
        assert!(!exists(&copies), "{processor}: a later step ran: {dag}");
        let job_id = step(&dag, "replace")["job_id"].as_str().expect("job");
        let job = app
            .get_ok(&format!("/api/pipeline/jobs/{job_id}"), &token)
            .await;
        assert!(
            job["error_message"]
                .as_str()
                .is_some_and(|error| error.contains("does not hold all of the content")),
            "{processor}: {job}"
        );
    }

    app.shutdown().await;
}

/// The same steps remove an intact recording. The recording ends in the middle
/// of a packet, as one does after a crash.
#[tokio::test]
#[ignore = "requires ffmpeg with libx264 and libass, and ffprobe"]
async fn a_complete_result_replaces_its_source() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let bytes = FlvLoop::tiny().stream(10);
    let bytes = &bytes[..bytes.len() - 40];

    for (processor, config, others, result) in replacing_steps() {
        let folder = format!("rec/{processor}");
        let (_, inputs, dag) =
            replace_source(&app, &token, &folder, bytes, (processor, config, others)).await;
        assert_eq!(dag["status"], "COMPLETED", "{processor}: {dag}");
        let result = app.output_path(&format!("{folder}/{result}"));
        assert_eq!(step(&dag, "replace")["outputs"], json!([result]));
        assert!(exists(&result), "{processor}");
        assert!(!inputs.iter().any(|input| exists(input)), "{processor}");
    }

    app.shutdown().await;
}

/// ffmpeg looks for tracks only at the start of a file, so it leaves out audio
/// that starts later in a recording whose header does not announce it. That is
/// a failure, unless the settings choose the tracks and may not want the audio.
#[tokio::test]
#[ignore = "requires ffmpeg and ffprobe"]
async fn a_conversion_that_misses_late_audio_keeps_the_source() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let bytes = FlvLoop::tiny().stream_with_late_audio(60, 100_000);

    let config = json!({ "remove_input_on_success": true });
    let (copies, inputs, dag) =
        replace_source(&app, &token, "rec", &bytes, ("remux", config, &[])).await;
    assert_eq!(dag["status"], "FAILED", "{dag}");
    assert_eq!(read(&inputs[0]), bytes);
    assert!(!exists(&app.output_path("rec/show.mp4")) && !exists(&copies));

    for (name, choice) in [
        ("all", json!({ "map_streams": ["0"] })),
        ("optional", json!({ "map_streams": ["0:v", "0:a?"] })),
        ("option", json!({ "output_options": ["-map", "0"] })),
    ] {
        let mut config = choice;
        config["remove_input_on_success"] = json!(true);
        let folder = format!("rec/{name}");
        let (_, inputs, dag) =
            replace_source(&app, &token, &folder, &bytes, ("remux", config, &[])).await;
        assert_eq!(dag["status"], "COMPLETED", "{name}: {dag}");
        assert_eq!(read(&inputs[0]), bytes, "{name}");
    }

    app.shutdown().await;
}

/// ffmpeg names a late track of the first part only as a data track, and says
/// nothing about the audio that starts late in the second part and is lost.
#[tokio::test]
#[ignore = "requires ffmpeg and ffprobe"]
async fn a_merge_that_misses_late_audio_of_a_later_part_keeps_the_parts() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let silent = [
        FlvLoop::tiny().stream_with_late_audio(60, u32::MAX),
        FlvLoop::tiny().script_tag(130_000),
    ]
    .concat();
    let late_audio = FlvLoop::tiny().stream_with_late_audio(60, 100_000);

    for (name, options) in [("default", json!([])), ("mapped", json!(["-map", "0"]))] {
        let parts = [("one", &silent[..]), ("two", &late_audio[..])]
            .map(|(part, bytes)| app.write_output_file(&format!("rec/{name}/{part}.flv"), bytes));
        let config = json!({
            "format": "mp4",
            "remove_input_on_success": true,
            "extra_args": options,
        });
        let dag = run_workflow(
            &app,
            &token,
            &[&parts[0], &parts[1]],
            vec![inline("merge", "merge", config, &[])],
        )
        .await;
        assert_eq!(dag["status"], "COMPLETED", "{name}: {dag}");
        assert_eq!(read(&parts[0]), silent, "{name}");
        assert_eq!(read(&parts[1]), late_audio, "{name}");
    }

    // The doubt about the first part does not hide that the second is damaged.
    let late_script = [
        FlvLoop::tiny().stream(60),
        FlvLoop::tiny().script_tag(130_000),
    ]
    .concat();
    let damaged = damaged(&FlvLoop::tiny().stream(10));
    let parts = [("one", &late_script[..]), ("two", &damaged[..])]
        .map(|(part, bytes)| app.write_output_file(&format!("rec/damaged/{part}.flv"), bytes));
    let config = json!({ "format": "mp4", "remove_input_on_success": true });
    let dag = run_workflow(
        &app,
        &token,
        &[&parts[0], &parts[1]],
        vec![inline("merge", "merge", config, &[])],
    )
    .await;
    assert_eq!(dag["status"], "FAILED", "{dag}");
    assert!(parts.iter().all(|part| exists(part)));

    app.shutdown().await;
}

/// Content that the settings change or leave out is not missing: another
/// codec, frame rate or length, or no audio.
#[tokio::test]
#[ignore = "requires ffmpeg with libx264, and ffprobe"]
async fn changes_that_the_settings_ask_for_are_not_mistaken_for_lost_content() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let bytes = FlvLoop::tiny().stream(10);

    for (name, settings) in [
        (
            "encoded",
            json!({ "video_codec": "h264", "preset": "ultrafast", "audio_codec": "aac" }),
        ),
        (
            "frame-rate",
            json!({ "video_codec": "h264", "preset": "ultrafast", "fps": 10.0 }),
        ),
        ("cut", json!({ "start_time": 4.0, "duration": 6.0 })),
        (
            "encoded-cut",
            json!({ "video_codec": "h264", "preset": "ultrafast", "start_time": 5.0 }),
        ),
        ("silent", json!({ "audio_codec": "none" })),
        ("one-track", json!({ "map_streams": ["0:v:0"] })),
    ] {
        let mut config = settings;
        config["remove_input_on_success"] = json!(true);
        let folder = format!("rec/{name}");
        let (_, inputs, dag) =
            replace_source(&app, &token, &folder, &bytes, ("remux", config, &[])).await;
        assert_eq!(dag["status"], "COMPLETED", "{name}: {dag}");
        assert!(!exists(&inputs[0]), "{name}");
        assert!(exists(&app.output_path(&format!("{folder}/show.mp4"))));
    }

    app.shutdown().await;
}

/// Tags reach the file as given, including characters ffmpeg's option
/// syntax gives meaning to, while the streams are copied unchanged, a
/// faststart MP4 stays faststart and the input is kept by default.
#[tokio::test]
#[ignore = "requires ffmpeg and ffprobe"]
async fn metadata_writes_tags_into_a_copy_of_the_recording() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let flv = recording(&app, "rec/tagged.flv");
    let source = app.output_path("rec/tagged.mp4");
    ffmpeg(&[
        "-v",
        "error",
        "-i",
        &flv,
        "-c",
        "copy",
        "-movflags",
        "+faststart",
        &source,
    ])
    .await;
    let title = "Night: [live] 'special', a=b";

    let dag = run_workflow(
        &app,
        &token,
        &[&source],
        vec![inline(
            "tag",
            "metadata",
            json!({ "artist": "主播 Alice", "title": title, "comment": "100% live" }),
            &[],
        )],
    )
    .await;
    assert_eq!(dag["status"], "COMPLETED", "{dag}");
    let tagged = app.output_path("rec/tagged_meta.mp4");
    assert_eq!(step(&dag, "tag")["outputs"], json!([tagged]));
    assert!(exists(&source));

    let probed = probe(&tagged).await;
    assert_media(&probed, 4.0);
    let tags = &probed["format"]["tags"];
    assert_eq!(tags["artist"], "主播 Alice", "{probed}");
    assert_eq!(tags["title"], title, "{probed}");
    assert_eq!(tags["comment"], "100% live", "{probed}");
    assert_faststart(&tagged);

    app.shutdown().await;
}

/// Audio extraction names its output after the codec ffprobe finds and
/// copies the stream into it; a second extraction with `overwrite` off
/// fails on that output and leaves it, and the recording, as they were.
#[tokio::test]
#[ignore = "requires ffmpeg and ffprobe"]
async fn audio_extract_with_overwrite_off_keeps_the_audio_an_earlier_run_extracted() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let source = recording(&app, "rec/voice.flv");
    let audio = app.output_path("rec/voice_audio.aac");

    let first = run_workflow(
        &app,
        &token,
        &[&source],
        vec![inline("audio", "audio_extract", json!({}), &[])],
    )
    .await;
    assert_eq!(first["status"], "COMPLETED", "{first}");
    assert_eq!(step(&first, "audio")["outputs"], json!([audio]));
    let probed = probe(&audio).await;
    assert_eq!(codecs(&probed), ["aac"], "{probed}");
    let extracted = read(&audio);

    let second = run_workflow(
        &app,
        &token,
        &[&source],
        vec![inline(
            "audio",
            "audio_extract",
            json!({ "overwrite": false }),
            &[],
        )],
    )
    .await;
    assert_eq!(second["status"], "FAILED", "{second}");
    let job_id = step(&second, "audio")["job_id"]
        .as_str()
        .expect("audio job");
    let job = app
        .get_ok(&format!("/api/pipeline/jobs/{job_id}"), &token)
        .await;
    assert!(
        job["error_message"]
            .as_str()
            .is_some_and(|error| error.contains(&format!(
                "Output file already exists and overwrite is disabled: {audio}"
            ))),
        "{job}"
    );
    assert_eq!(read(&audio), extracted);
    assert!(exists(&source));

    app.shutdown().await;
}

/// ffmpeg's filter syntax gives quotes, colons, commas and brackets meaning,
/// so the path of a subtitle in a folder named with all of them has to reach
/// the subtitles filter escaped for it to be burned in. Colons cannot appear
/// in Windows file names.
#[cfg(unix)]
#[tokio::test]
#[ignore = "requires ffmpeg with libx264 and libass, and ffprobe"]
async fn ass_burnin_reads_subtitles_from_a_path_with_quotes_colons_and_brackets() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let folder = "rec/Let's [play]: part 1, take 2";
    let video = recording(&app, &format!("{folder}/show.flv"));
    let subtitles = app.write_output_file(&format!("{folder}/show.ass"), ASS);

    let dag = run_workflow(
        &app,
        &token,
        &[&video, &subtitles],
        vec![inline("burn", "ass_burnin", json!({}), &[])],
    )
    .await;
    assert_eq!(dag["status"], "COMPLETED", "{dag}");
    let burned = app.output_path(&format!("{folder}/show_burnin.flv"));
    // The inputs are passed on ahead of the result by default.
    assert_eq!(
        step(&dag, "burn")["outputs"],
        json!([video, subtitles, burned])
    );
    let probed = probe(&burned).await;
    let mut found = codecs(&probed);
    found.sort_unstable();
    assert_eq!(found, ["aac", "h264"], "{probed}");
    assert!(exists(&video) && exists(&subtitles));

    app.shutdown().await;
}

/// With automatic thumbnails on, the first segment of a recording gets a
/// JPEG thumbnail at the stream's own size, made by ffmpeg, which becomes
/// the session's cover. The recording is shorter than the preset's seek, so
/// the first frame is used.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires ffmpeg and ffprobe"]
async fn automatic_thumbnails_give_a_recorded_session_a_jpeg_cover() {
    let fake = FakePlatform::start().await;
    let app = TestApp::start_with(Seed::live().global("auto_thumbnail", 1)).await;
    let token = app.admin_token().await;
    let (_, session_id) = record(&app, &token, &fake, "Covered", Value::Null).await;

    let dags = finished_dags(&app, &token, &session_id).await;
    assert_eq!(dags.len(), 1, "{dags:?}");
    assert_eq!(dags[0]["status"], "COMPLETED", "{dags:?}");
    let outputs = app
        .get_ok(
            &format!("/api/pipeline/outputs?session_id={session_id}&file_type=THUMBNAIL"),
            &token,
        )
        .await;
    let thumbnails = outputs["items"].as_array().expect("output items");
    assert_eq!(thumbnails.len(), 1, "{outputs}");
    let path = thumbnails[0]["file_path"].as_str().expect("thumbnail path");
    assert!(path.ends_with(".jpg"), "{path}");
    let probed = probe(path).await;
    assert_eq!(codecs(&probed), ["mjpeg"], "{probed}");
    assert_eq!(probed["streams"][0]["width"], 32, "{probed}");

    let session = app
        .get_ok(&format!("/api/sessions/{session_id}"), &token)
        .await;
    let cover = session["thumbnail_url"]
        .as_str()
        .unwrap_or_else(|| panic!("no thumbnail_url: {session}"));
    let response = app
        .client()
        .get(app.url(&format!("{cover}?token={token}")))
        .send()
        .await
        .expect("fetch the cover");
    assert_eq!(response.status(), StatusCode::OK);
    let served = response.bytes().await.expect("cover bytes");
    assert_eq!(served.as_ref(), read(path).as_slice());

    app.shutdown().await;
}

/// The preset converts the videos it receives and leaves a chat file, which
/// FFmpeg cannot read, to the next step.
#[tokio::test]
#[ignore = "requires ffmpeg and ffprobe"]
async fn the_custom_ffmpeg_preset_converts_videos_beside_chat_files() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let video = recording(&app, "rec/show.flv");
    let chat = app.write_output_file("rec/show.xml", "<i></i>");

    for (inputs, converted) in [(vec![&chat], false), (vec![&chat, &video], true)] {
        let inputs: Vec<&str> = inputs.into_iter().map(String::as_str).collect();
        let preset =
            json!({ "id": "convert", "step": { "type": "preset", "name": "custom_ffmpeg" } });
        let dag = run_workflow(&app, &token, &inputs, vec![preset]).await;
        assert_eq!(dag["status"], "COMPLETED", "{dag}");
        assert_eq!(step(&dag, "convert")["outputs"], json!(inputs));
        assert_eq!(exists(&format!("{video}.mkv")), converted);
    }
    let probed = probe(&format!("{video}.mkv")).await;
    assert_eq!(codecs(&probed).len(), 2, "{probed}");

    app.shutdown().await;
}

/// The names of the files under `dir`, sorted.
fn names_under(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = files_under(dir)
        .iter()
        .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

/// Record two six-second parts with chat as `name` and run the workflows in
/// `config` on them. Afterwards the files on disk are those the simulation of
/// that stream keeps, and the actions that failed are those it says will.
/// Returns their names and the failed actions.
async fn run_as_simulated(
    app: &TestApp,
    token: &str,
    fake: &FakePlatform,
    name: &str,
    mut config: Value,
) -> (Vec<String>, BTreeSet<String>) {
    let room = fake.room(name);
    let danmu = FakeDanmu::of(&room);
    room.set_live(room.live("Simulated"));
    let folder = app.output_dir().join(name);
    config["output_folder"] = json!(folder.to_string_lossy());
    config["output_filename_template"] = json!("part-%i");
    config["max_download_duration_secs"] = json!(6);
    config["record_danmu"] = json!(true);
    let streamer = app.watch(token, name, &room, config).await;
    room.wait_for_media_connection(1).await;
    danmu.wait_for_connection(1).await;
    let mut media = FlvLoop::tiny();
    for part in 0..2 {
        if part == 0 {
            room.push(media.stream(3));
        } else {
            for _ in 0..3 {
                room.push(media.next_loop());
            }
        }
        let chat = format!("part-00{part}.xml");
        eventually(WAIT, "the part's chat file", || async {
            folder.join(&chat).exists().then_some(())
        })
        .await;
        danmu.chat("viewer", "hello");
    }
    room.set_offline();
    room.end();
    let session = app.ended_session_id(token, &streamer).await;

    let request = json!({ "streamer_id": streamer, "session_id": session });
    let simulated = app
        .post("/api/pipeline/preview", token, &request)
        .await
        .ok();
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let stages = list(&simulated["stages"]);
    let runs: u64 = stages
        .iter()
        .filter_map(|stage| stage["invocations"].as_u64())
        .sum();
    let will_fail: BTreeSet<String> = stages
        .iter()
        .flat_map(|stage| list(&stage["steps"]))
        .filter(|step| !step["failure"].is_null())
        .filter_map(|step| step["processor"].as_str().map(str::to_owned))
        .collect();
    let mut kept: Vec<String> = list(&simulated["files"])
        .iter()
        .filter(|file| file["removed_by"].is_null())
        .filter_map(|file| file["name"].as_str().map(str::to_owned))
        .collect();
    kept.sort();

    let dags = eventually(WAIT * 3, "every workflow to finish", || async {
        let dags = app.dags(token, &session).await;
        let finished = dags
            .iter()
            .all(|dag| TERMINAL_DAG_STATUSES.contains(&dag["status"].as_str().unwrap_or_default()));
        (finished && dags.len() as u64 >= runs).then_some(dags)
    })
    .await;
    assert_eq!(dags.len() as u64, runs, "{name}: {dags:?}");
    let mut failed = BTreeSet::new();
    for dag in &dags {
        let id = dag["id"].as_str().expect("workflow id");
        let jobs = app
            .get_ok(&format!("/api/pipeline/jobs?pipeline_id={id}"), token)
            .await;
        failed.extend(
            list(&jobs["items"])
                .iter()
                .filter(|job| job["status"] == "FAILED")
                .filter_map(|job| job["processor_type"].as_str().map(str::to_owned)),
        );
    }
    assert_eq!(names_under(&folder), kept, "{name}: {simulated}");
    assert_eq!(failed, will_fail, "{name}: {simulated}");
    (kept, failed)
}

/// What a simulation says about a recorded stream is what its workflows then
/// do with the files, also when one fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires ffmpeg with libx264 and libass, and ffprobe"]
async fn workflows_leave_the_files_that_their_simulation_keeps() {
    let fake = FakePlatform::start().await;
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let stage = |steps: Vec<Value>| json!({ "name": "stage", "steps": steps });
    let action = |id: &str, processor: &str, depends_on: &[&str]| {
        inline(id, processor, json!({}), depends_on)
    };
    let run =
        |name: &'static str, config: Value| run_as_simulated(&app, &token, &fake, name, config);

    // The burn-in hands on the plain parts too, but each is merged once.
    let merged = run(
        "merged",
        json!({
            "paired_segment_pipeline": stage(vec![action("subtitles", "danmaku_factory", &[])]),
            "session_complete_pipeline": stage(vec![
                action("burn", "ass_burnin", &[]),
                action("merge", "merge", &["burn"]),
            ]),
        }),
    );
    // A part's video and its chat are packed on their own under one name.
    let packed = run(
        "packed",
        json!({
            "pipeline": stage(vec![
                inline("remux", "remux", json!({ "remove_input_on_success": true }), &[]),
                action("thumbnail", "thumbnail", &["remux"]),
                inline("audio", "audio_extract", json!({ "format": "mp3" }), &["remux"]),
                action("pack", "compression", &["remux"]),
            ]),
        }),
    );
    // Nothing made subtitles, so the thumbnail after the burn-in never runs.
    let unburned = run(
        "unburned",
        json!({
            "paired_segment_pipeline": stage(vec![
                action("burn", "ass_burnin", &[]),
                action("thumbnail", "thumbnail", &["burn"]),
            ]),
        }),
    );
    // The workflow of the recipe that backs up to the cloud.
    let cleaned = run(
        "cleaned",
        json!({
            "paired_segment_pipeline": stage(vec![json!({
                "id": "burn",
                "step": { "type": "workflow", "name": "Burn Chat and Clean Up" },
            })]),
        }),
    );
    let (merged, packed, unburned, cleaned) = tokio::join!(merged, packed, unburned, cleaned);

    let video = |names: &[String]| {
        let merged = names.iter().find(|name| name.contains("merged"));
        merged.cloned().unwrap_or_else(|| panic!("{names:?}"))
    };
    let path = app.output_dir().join("merged").join(video(&merged.0));
    let frames = packet_times(&path.to_string_lossy(), "v").await;
    assert_eq!(frames.len(), 12, "one frame a second: {frames:?}");
    let archives = packed.0.iter().filter(|name| name.ends_with(".zip"));
    assert_eq!(archives.count(), 4, "{:?}", packed.0);
    assert_eq!(unburned.1, BTreeSet::from(["ass_burnin".to_owned()]));
    let ends_with = |end: &str| cleaned.0.iter().filter(|name| name.ends_with(end)).count();
    assert_eq!(ends_with("_burnin.mp4"), 2, "{:?}", cleaned.0);
    assert_eq!(ends_with(".ass"), 0, "{:?}", cleaned.0);

    app.shutdown().await;
}

/// An rclone step in the session-complete workflow copies the recording to a
/// local destination named after the streamer, and the session's output
/// lists the completed upload with where it went.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires rclone"]
async fn an_rclone_step_copies_a_session_to_a_local_destination_and_records_the_upload() {
    let fake = FakePlatform::start().await;
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    let remote = app.output_path("remote");
    let workflow = json!({
        "name": "upload",
        "steps": [inline(
            "upload",
            "rclone",
            json!({ "destination_root": format!("{remote}/{{streamer}}") }),
            &[],
        )],
    });
    let (streamer, session_id) = record(
        &app,
        &token,
        &fake,
        "Uploader",
        json!({ "session_complete_pipeline": workflow }),
    )
    .await;

    let dags = finished_dags(&app, &token, &session_id).await;
    assert_eq!(dags.len(), 1, "{dags:?}");
    assert_eq!(dags[0]["status"], "COMPLETED", "{dags:?}");
    let outputs = app
        .get_ok(
            &format!("/api/pipeline/outputs?session_id={session_id}"),
            &token,
        )
        .await;
    let items = outputs["items"].as_array().expect("output items");
    assert_eq!(items.len(), 1, "{outputs}");
    let local = items[0]["file_path"].as_str().expect("recording path");
    let name = Path::new(local)
        .file_name()
        .and_then(|name| name.to_str())
        .expect("recording file name");
    let copied = format!("{remote}/Uploader/{name}");
    assert_eq!(read(&copied), read(local));
    let uploads = items[0]["uploads"].as_array().expect("uploads");
    assert_eq!(uploads.len(), 1, "{uploads:?}");
    assert_eq!(uploads[0]["uploader"], "rclone");
    assert_eq!(uploads[0]["status"], "COMPLETED", "{uploads:?}");
    assert_eq!(uploads[0]["remote_path"], copied.as_str());
    assert_eq!(items[0]["streamer_id"], streamer.as_str());

    app.shutdown().await;
}

/// Probes host FFmpeg capabilities through the API and transcodes a 640x360
/// sample through every verified hardware encoder the host exposes (plus an
/// `ass_burnin` pass). On CPU-only hosts without a working hardware encoder,
/// falls back to verifying `libx264` so CI's tool-gated job still pins the
/// capability endpoint and transcode path.
#[tokio::test]
#[ignore = "requires ffmpeg and ffprobe"]
async fn ffmpeg_capabilities_and_detected_hardware_encoders_transcode_end_to_end() {
    const ASS: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
        [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, Alignment\n\
        Style: Default,Sans,20,&H00FFFFFF,2\n\n\
        [Events]\nFormat: Layer, Start, End, Style, Text\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,hw-test\n";

    let app = TestApp::start().await;
    let token = app.admin_token().await;

    let caps = app.get_ok("/api/tools/ffmpeg/capabilities", &token).await;
    assert_eq!(caps["available"], true, "{caps}");
    assert!(
        caps["version"].as_str().is_some_and(|v| !v.is_empty()),
        "{caps}"
    );
    let sw_encoders: Vec<&str> = caps["software_encoders"]
        .as_array()
        .expect("software_encoders")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(sw_encoders.contains(&"libx264"), "{caps}");

    let hw_encoders: Vec<String> = caps["hardware_encoders"]
        .as_array()
        .expect("hardware_encoders")
        .iter()
        .filter_map(Value::as_str)
        .map(ToOwned::to_owned)
        .collect();

    // 640x360 satisfies minimum frame dimensions across NVENC, QSV, VA-API,
    // VideoToolbox, AMF (including HEVC/AV1), and Vulkan Video.
    let source = app.output_path("rec/hw_source.mp4");
    std::fs::create_dir_all(Path::new(&source).parent().expect("parent dir"))
        .expect("create output dir");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=640x360:rate=25:duration=1",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=1",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        &source,
    ])
    .await;

    let targets: Vec<(&str, &str, &str, u8, &str, &str)> = if hw_encoders.is_empty() {
        vec![("h264", "none", "veryfast", 23, "mp4", "h264")]
    } else {
        hw_encoders
            .iter()
            .filter_map(|enc| {
                let (hwaccel, preset, crf) = if enc.ends_with("_nvenc") {
                    ("cuda", "p4", 23)
                } else if enc.ends_with("_qsv") {
                    ("qsv", "fast", 23)
                } else if enc.ends_with("_vaapi") {
                    ("vaapi", "", 23)
                } else if enc.ends_with("_videotoolbox") {
                    ("videotoolbox", "", 65)
                } else if enc.ends_with("_amf") {
                    (
                        "d3d11va",
                        "balanced",
                        if enc.starts_with("av1_") { 100 } else { 23 },
                    )
                } else if enc.ends_with("_vulkan") {
                    ("vulkan", "", 23)
                } else {
                    return None;
                };
                let (format, expected_codec) = if enc.starts_with("h264_") {
                    ("mp4", "h264")
                } else if enc.starts_with("hevc_") {
                    ("mp4", "hevc")
                } else if enc.starts_with("av1_") {
                    ("mp4", "av1")
                } else if enc.starts_with("vp9_") {
                    ("mkv", "vp9")
                } else {
                    return None;
                };
                Some((enc.as_str(), hwaccel, preset, crf, format, expected_codec))
            })
            .collect()
    };

    for (idx, (codec, hwaccel, preset, crf, format, expected_codec)) in targets.iter().enumerate() {
        let input_copy = app.output_path(&format!("rec/hw_in_{idx}_{codec}.mp4"));
        std::fs::copy(&source, &input_copy).expect("copy sample input");
        let mut config = json!({
            "video_codec": codec,
            "audio_codec": "copy",
            "hwaccel": hwaccel,
            "crf": crf,
            "format": format,
            "overwrite": true,
        });
        if !preset.is_empty() {
            config["preset"] = json!(preset);
        }
        let dag = run_workflow(
            &app,
            &token,
            &[&input_copy],
            vec![inline("transcode", "remux", config, &[])],
        )
        .await;
        assert_eq!(dag["status"], "COMPLETED", "encoder {codec}: {dag}");
        let output_path = step(&dag, "transcode")["outputs"][0]
            .as_str()
            .expect("remux output path");
        let probed = probe(output_path).await;
        assert!(
            codecs(&probed).contains(expected_codec),
            "encoder {codec} expected {expected_codec}, got {probed}"
        );
    }

    // Verify `ass_burnin` on one representative encoder per detected hardware
    // family (or `libx264` on CPU-only hosts).
    let mut tested_families = std::collections::HashSet::new();
    for (idx, (burn_codec, burn_hwaccel, burn_preset, burn_crf, _, burn_expected)) in
        targets.iter().enumerate()
    {
        if !tested_families.insert(*burn_hwaccel) {
            continue;
        }
        let burn_video = app.output_path(&format!("rec/hw_burn_{idx}.mp4"));
        std::fs::copy(&source, &burn_video).expect("copy burn-in input");
        let burn_sub = app.write_output_file(&format!("rec/hw_burn_{idx}.ass"), ASS);
        let mut burn_config = json!({
            "video_codec": if *burn_codec == "h264" { "libx264" } else { *burn_codec },
            "hwaccel": burn_hwaccel,
            "crf": burn_crf,
            "overwrite": true,
        });
        if !burn_preset.is_empty() {
            burn_config["preset"] = json!(burn_preset);
        }
        let burn_dag = run_workflow(
            &app,
            &token,
            &[&burn_video, &burn_sub],
            vec![inline("burn", "ass_burnin", burn_config, &[])],
        )
        .await;
        assert_eq!(
            burn_dag["status"], "COMPLETED",
            "burnin {burn_codec}: {burn_dag}"
        );
        let burned = step(&burn_dag, "burn")["outputs"]
            .as_array()
            .and_then(|arr| arr.last())
            .and_then(Value::as_str)
            .expect("burnin output path");
        let probed_burn = probe(burned).await;
        assert!(
            codecs(&probed_burn).contains(burn_expected),
            "burnin {burn_codec} expected {burn_expected}, got {probed_burn}"
        );
    }

    app.shutdown().await;
}
