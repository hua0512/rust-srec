//! HEVC recordings and live streams converted to H.264 for the web player, by
//! the real ffmpeg.
//!
//! The arguments, the segment arithmetic and the end of a process with its
//! viewer are pinned by unit tests; these scenarios check that ffmpeg accepts
//! what it is given and that a player gets a continuous video. They need
//! ffmpeg with `libx265` and ffprobe on `PATH`.

use std::ffi::OsStr;
use std::path::Path;

use bytes::Bytes;
use futures::StreamExt;
use reqwest::StatusCode;
use serde_json::json;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::support::tools::{codecs, ffmpeg, packet_times, probe};
use crate::support::{FakePlatform, Seed, TestApp, WAIT, eventually, sql_text, with_query};

/// Frame rate and keyframe interval of the generated video. The keyframes are
/// further apart than a segment boundary is from the nearest one.
const FPS: usize = 10;
const KEYINT: &str = "log-level=error:keyint=35:min-keyint=35:scenecut=0:bframes=3";

/// Write `secs` seconds of test video with tone to `path`, whose extension
/// names the container. Hardware encoders refuse much smaller pictures.
async fn write_media(path: &str, secs: &str, codec: &[&str]) {
    let size = format!("testsrc2=size=320x180:rate={FPS}");
    let mut args = vec!["-v", "error", "-f", "lavfi", "-i", &size];
    args.extend(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]);
    args.extend(["-t", secs, "-map", "0:v", "-map", "1:a"]);
    args.extend(["-pix_fmt", "yuv420p", "-preset", "ultrafast"]);
    args.extend(codec);
    args.extend(["-c:a", "aac", path]);
    ffmpeg(&args).await;
}

/// Rewrite enhanced HEVC FLV, the form ffmpeg writes, to codec ID 12, the one
/// CDNs send.
fn with_legacy_hevc(flv: &[u8]) -> Vec<u8> {
    let (header, mut rest) = flv.split_at(13);
    let mut out = header.to_vec();
    while let Some((tag_header, _)) = rest.split_first_chunk::<11>() {
        let size = u32::from_be_bytes([0, tag_header[1], tag_header[2], tag_header[3]]) as usize;
        let data = &rest[11..11 + size];
        let data = match data {
            [first, b'h', b'v', b'c', b'1', body @ ..] if tag_header[0] == 9 => {
                let legacy = (first & 0x70) | 12;
                // Packet type 3 is a frame without composition time.
                match first & 0x0F {
                    1 => [&[legacy, 1], body].concat(),
                    3 => [&[legacy, 1, 0, 0, 0], body].concat(),
                    packet_type => [&[legacy, packet_type, 0, 0, 0], body].concat(),
                }
            }
            data => data.to_vec(),
        };
        out.push(tag_header[0]);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(&tag_header[4..]);
        out.extend_from_slice(&data);
        out.extend_from_slice(&(data.len() as u32 + 11).to_be_bytes());
        rest = &rest[11 + size + 4..];
    }
    out
}

/// Panics unless `times` are `count` steps of `step` seconds.
#[track_caller]
fn assert_continuous(times: &[f64], step: f64, count: usize) {
    assert_eq!(times.len(), count, "{times:?}");
    for pair in times.windows(2) {
        let gap = pair[1] - pair[0];
        assert!((gap - step).abs() < 0.002, "{pair:?} are {gap} s apart");
    }
}

/// Whether this process, which hosts the backend, has an ffmpeg child.
fn ffmpeg_runs() -> bool {
    let mut system = System::new().expect("read the system's processes");
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let parent = Pid::from_u32(std::process::id());
    system.processes().values().any(|process| {
        // Windows includes `.exe` in the name.
        process.parent() == Some(parent)
            && Path::new(process.name()).file_stem() == Some(OsStr::new("ffmpeg"))
    })
}

/// MPEG-TS is the hardest container to cut: it has no index of keyframes.
#[tokio::test]
#[ignore = "requires ffmpeg and ffprobe"]
async fn a_hevc_recording_plays_as_continuous_h264_segments() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let hevc = app.output_path("hevc.ts");
    write_media(&hevc, "13", &["-c:v", "libx265", "-x265-params", KEYINT]).await;
    let encoder = ["-c:v", "libx265", "-x265-params", KEYINT];
    // Nothing from 2 to 15 s, as after a lost connection. MPEG-TS files can
    // be joined byte by byte.
    let holed = app.output_path("holed.ts");
    let mut joined = Vec::new();
    for (secs, offset) in [("2", "0"), ("3", "15")] {
        let part = app.output_path("part.ts");
        let args = [&encoder[..], &["-output_ts_offset", offset, "-y"]].concat();
        write_media(&part, secs, &args).await;
        joined.extend(std::fs::read(&part).expect("read a part"));
    }
    std::fs::write(&holed, joined).expect("write the joined parts");
    // Only sound from 2 to 15 s, as when a phone app goes to the background.
    let unseen = app.output_path("unseen.ts");
    let select = ["-fps_mode", "vfr", "-vf", "select='lt(t,2)+gt(t,15)'"];
    write_media(&unseen, "18", &[&encoder[..], &select].concat()).await;
    let h264 = app.output_path("h264.mp4");
    write_media(&h264, "1", &["-c:v", "libx264"]).await;
    let output = |id, path| {
        format!(
            "INSERT INTO media_outputs (id, session_id, file_path, file_type, size_bytes, \
                 created_at) VALUES ('{id}', 's', {}, 'VIDEO', 1, 1);",
            sql_text(path)
        )
    };
    let sql = format!(
        "INSERT INTO live_sessions (id, start_time, end_time) VALUES ('s', 1, 2);{}{}{}{}",
        output("hevc", &hevc),
        output("holed", &holed),
        output("unseen", &unseen),
        output("h264", &h264),
    );
    app.run_sql(&sql).await;

    let base = "/api/media/hevc/h264";
    let read_key = app.create_api_key(&token, "player", "read_only").await.raw;
    let playlist = app
        .send(
            reqwest::Method::GET,
            &format!("{base}/playlist.m3u8?token={read_key}"),
            None,
            None,
        )
        .await
        .expect_status(StatusCode::OK);
    assert_eq!(
        playlist.header("content-type"),
        Some("application/vnd.apple.mpegurl")
    );
    let segments: Vec<_> = playlist
        .text
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    let expected: Vec<_> = (0..3)
        .map(|index| format!("segments/{index}?token={read_key}"))
        .collect();
    assert_eq!(segments, expected);
    assert!(playlist.text.ends_with("#EXT-X-ENDLIST\n"));

    let mut joined = Vec::new();
    for segment in segments {
        let response = app
            .client()
            .get(app.url(&format!("{base}/{segment}")))
            .send()
            .await
            .expect("fetch a segment");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "video/mp2t");
        joined.extend(response.bytes().await.expect("segment"));
    }
    let joined = app.write_output_file("joined.ts", joined);
    assert_eq!(codecs(&probe(&joined).await), ["h264", "aac"]);
    assert_continuous(
        &packet_times(&joined, "v:0").await,
        1.0 / FPS as f64,
        13 * FPS,
    );
    let source = packet_times(&hevc, "a:0").await.len();
    assert_continuous(
        &packet_times(&joined, "a:0").await,
        1024.0 / 48_000.0,
        source,
    );

    // Their second segment has no video of its own.
    for id in ["holed", "unseen"] {
        let blank = app
            .client()
            .get(app.url(&format!("/api/media/{id}/h264/segments/1?token={read_key}")))
            .send()
            .await
            .expect("fetch a segment");
        assert_eq!(blank.status(), StatusCode::OK, "{id}");
        let blank = blank.bytes().await.expect("segment").to_vec();
        let blank = app.write_output_file("blank.ts", blank);
        assert_eq!(codecs(&probe(&blank).await), ["h264", "aac"], "{id}");
        assert_continuous(&packet_times(&blank, "v:0").await, 0.1, 60);
    }

    app.get(&format!("{base}/segments/3"), &token)
        .await
        .assert_error(StatusCode::NOT_FOUND, "NOT_FOUND");
    app.get("/api/media/h264/h264/playlist.m3u8", &token)
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "MEDIA_NOT_HEVC");

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires ffmpeg and ffprobe"]
async fn a_live_hevc_stream_is_converted_until_its_viewer_leaves() {
    let fake = FakePlatform::start().await;
    let room = fake.room("hevc");
    room.set_live(room.live("HEVC show"));
    let app = TestApp::start_with(Seed::live()).await;
    let token = app.admin_token().await;
    app.patch(
        "/api/config/global",
        &token,
        &json!({ "stream_proxy_allow_private_targets": true }),
    )
    .await
    .expect_status(StatusCode::OK);
    app.select_account(&token, "platform-fake", "session=hevc")
        .await;
    let parsed = app
        .post("/api/parse", &token, &json!({ "url": room.url() }))
        .await
        .ok();
    let handle = parsed["playback"]["handle"].as_str().expect("handle");
    let path = with_query(
        "/api/stream-proxy",
        &[
            ("url", &room.flv_url()),
            ("playback_handle", handle),
            ("stream", "0"),
            ("convert", "h264"),
            ("token", &token),
        ],
    );
    let media = app.output_path("live.flv");
    write_media(&media, "4", &["-c:v", "libx265", "-x265-params", KEYINT]).await;
    let media = with_legacy_hevc(&std::fs::read(&media).expect("read the live media"));

    let (response, ()) = tokio::join!(app.client().get(app.url(&path)).send(), async {
        room.wait_for_media_connection(1).await;
        room.push(Bytes::from(media));
    });
    let response = response.expect("fetch the converted stream");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "video/x-flv");
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    let mut body = response.bytes_stream();
    let mut converted = Vec::new();
    while converted.len() < 20_000 {
        let chunk = tokio::time::timeout(WAIT, body.next()).await;
        let chunk = chunk.expect("converted media in time").expect("more media");
        converted.extend(chunk.expect("converted media"));
    }
    let converted = app.write_output_file("converted.flv", converted);
    assert_eq!(codecs(&probe(&converted).await), ["h264", "aac"]);

    assert!(ffmpeg_runs(), "the broadcast is still going");
    drop(body);
    eventually(WAIT, "the conversion to stop", || async {
        (room.media_closed() && !ffmpeg_runs()).then_some(())
    })
    .await;

    let (refused, ()) = tokio::join!(app.get(&path, &token), async {
        room.wait_for_media_connection(2).await;
        room.push(Bytes::from_static(b"<html>this is no video</html>"));
        room.end();
    });
    refused.assert_error(StatusCode::BAD_GATEWAY, "PLAYBACK_UPSTREAM_UNAVAILABLE");

    app.shutdown().await;
}
