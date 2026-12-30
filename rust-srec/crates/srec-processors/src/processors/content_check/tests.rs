use std::path::PathBuf;

use tokio::process::Command;

use super::*;

async fn ffmpeg(args: &[&str]) {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .kill_on_drop(true)
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Recordings of one 12-second broadcast in the containers that sites use.
struct Media {
    dir: tempfile::TempDir,
}

impl Media {
    async fn new() -> Self {
        let media = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        // B-frames, and a keyframe every two seconds.
        #[rustfmt::skip]
        ffmpeg(&[
            "-f", "lavfi", "-i", "testsrc2=size=160x120:rate=25:duration=12",
            "-f", "lavfi", "-i", "sine=sample_rate=44100:duration=12",
            "-c:v", "libx264", "-preset", "veryfast", "-g", "50", "-b:v", "1M",
            "-c:a", "aac", &media.path("show.mkv"),
        ])
        .await;
        for container in ["flv", "ts", "mp4"] {
            let copy = media.path(&format!("show.{container}"));
            ffmpeg(&["-i", &media.path("show.mkv"), "-c", "copy", &copy]).await;
        }
        media
    }

    fn path(&self, name: &str) -> String {
        self.dir.path().join(name).to_string_lossy().into_owned()
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.path(name)).unwrap()
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.path(name), bytes).unwrap();
    }

    /// Copies `source` to MP4 as the processors do and checks the result.
    async fn verdict_after_copy(&self, source: &str) -> Verdict {
        let (source, result) = (self.path(source), self.path("result.mp4"));
        ffmpeg(&["-i", &source, "-c:v", "copy", "-c:a", "copy", &result]).await;
        self.verdict(&source, &result).await
    }

    async fn verdict(&self, source: &str, result: &str) -> Verdict {
        ContentCheck::of_copy("ffprobe", &[source.to_owned()], Path::new(result))
            .verdict()
            .await
    }
}

#[tokio::test]
#[ignore = "requires ffmpeg with libx264, and ffprobe"]
async fn damage_that_ffmpeg_skips_is_found_in_every_container() {
    let media = Media::new().await;
    for container in ["flv", "ts", "mkv"] {
        let intact = media.read(&format!("show.{container}"));
        // The smaller region leaves an MPEG-TS file with all its packets and
        // no error message.
        for damage in [8_000, 200_000] {
            let mut bytes = intact.clone();
            let start = bytes.len() * 2 / 5;
            bytes[start..start + damage].fill(0);
            let name = format!("damaged.{container}");
            media.write(&name, &bytes);
            let verdict = media.verdict_after_copy(&name).await;
            // Only messages of ffprobe tell of damage in a Matroska file.
            let expected = match container {
                "mkv" => matches!(&verdict, Verdict::Unknown(why) if why.contains("skipped")),
                _ => matches!(&verdict, Verdict::Incomplete(why) if why.contains("damaged")),
            };
            assert!(expected, "{damage} bytes of {name}: {verdict:?}");
        }
    }
}

/// Recordings end anywhere, start between two keyframes and lack what the
/// network lost. That must not keep every source.
#[tokio::test]
#[ignore = "requires ffmpeg with libx264, and ffprobe"]
async fn the_usual_flaws_of_recordings_are_accepted() {
    let media = Media::new().await;
    let mut names = Vec::new();
    let mut add = |name: &str, bytes: &[u8]| {
        media.write(name, bytes);
        names.push(name.to_owned());
    };
    for container in ["flv", "ts", "mkv"] {
        let bytes = media.read(&format!("show.{container}"));
        add(&format!("whole.{container}"), &bytes);
        for cut_off in [40, 3_000] {
            add(
                &format!("cut-off-{cut_off}.{container}"),
                &bytes[..bytes.len() - cut_off],
            );
        }
    }
    let ts = media.read("show.ts");
    let packets = ts.len() / 188;
    let part = |from: usize, to: usize| &ts[from * 188..to * 188];
    add("starts-between-keyframes.ts", part(packets / 10, packets));
    // A lost segment, once with the rest of its last packet.
    let (first, rest) = (part(0, packets / 3), part(packets / 2, packets));
    add("lost-segment.ts", &[first, rest].concat());
    add("torn-packet.ts", &[first, &ts[..77], rest].concat());
    #[rustfmt::skip]
    ffmpeg(&[
        "-i", &media.path("show.mkv"), "-c", "copy",
        "-movflags", "frag_keyframe+empty_moov", &media.path("fragments.mp4"),
    ])
    .await;
    let fragments = media.read("fragments.mp4");
    add(
        "cut-off-fragments.mp4",
        &fragments[..fragments.len() - 3_000],
    );

    for name in &names {
        let verdict = media.verdict_after_copy(name).await;
        assert_eq!(verdict, Verdict::Complete, "{name}");
    }
}

#[tokio::test]
#[ignore = "requires ffmpeg with libx264, and ffprobe"]
async fn missing_video_and_missing_audio_are_both_found() {
    let media = Media::new().await;
    let (source, result) = (media.path("show.flv"), media.path("result.mp4"));
    let encode = ["-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac"];
    // Audio without its middle third, which leaves its length as it is.
    let gap = "aselect='not(between(t,4,8))'";
    for (options, copied, encoded) in [
        (&["-an"][..], "its audio is missing", "its audio is missing"),
        (&["-vn"], "its video is missing", "its video is missing"),
        (&["-t", "9"], "its video has", "its video has"),
        (&["-af", gap], "its audio has", "its audio has"),
    ] {
        let mut args = vec!["-i", &source];
        args.extend(encode);
        args.extend(options);
        args.push(&result);
        ffmpeg(&args).await;
        let sources = [source.clone()];
        let check = ContentCheck::of_copy("ffprobe", &sources, Path::new(&result));
        let verdict = check.verdict().await;
        assert!(
            matches!(&verdict, Verdict::Incomplete(reason) if reason.starts_with(copied)),
            "{options:?} copied: {verdict:?}"
        );
        let check = check.with_tracks(TrackHandling::Encoded, TrackHandling::Encoded);
        let verdict = check.verdict().await;
        assert!(
            matches!(&verdict, Verdict::Incomplete(reason) if reason.starts_with(encoded)),
            "{options:?} encoded: {verdict:?}"
        );
        // The same options from the user explain the difference.
        let options: Vec<String> = options.iter().map(|&option| option.to_owned()).collect();
        let verdict = check.with_output_options(&options).verdict().await;
        assert!(
            !matches!(verdict, Verdict::Incomplete(_)),
            "{options:?} chosen: {verdict:?}"
        );
    }
}

/// Several tracks of a kind are compared one by one, and a chosen track with
/// the one it came from.
#[tokio::test]
#[ignore = "requires ffmpeg with libx264, and ffprobe"]
async fn a_track_that_ffmpeg_leaves_out_by_default_is_missing_unless_tracks_were_chosen() {
    let media = Media::new().await;
    let (source, result) = (media.path("two.mkv"), media.path("result.mp4"));
    #[rustfmt::skip]
    ffmpeg(&[
        "-i", &media.path("show.mkv"), "-map", "0:v", "-map", "0:a", "-map", "0:a",
        "-c", "copy", &source,
    ])
    .await;
    assert_eq!(
        media.verdict_after_copy("two.mkv").await,
        Verdict::Incomplete("it has 1 of the 2 audio tracks".to_owned())
    );
    let sources = [source];
    let check = ContentCheck::of_copy("ffprobe", &sources, Path::new(&result));
    let check = check.with_chosen_tracks(true);
    assert_eq!(check.verdict().await, Verdict::Complete);
    let check = check.with_cut(Some(100.0..f64::INFINITY));
    assert!(matches!(check.verdict().await, Verdict::Unknown(_)));
}

fn script(dir: &Path, name: &str, unix: &str, windows: &str) -> String {
    let path: PathBuf = if cfg!(windows) {
        let path = dir.join(format!("{name}.cmd"));
        std::fs::write(&path, format!("@echo off\r\n{windows}\r\n")).unwrap();
        path
    } else {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{unix}\n")).unwrap();
        path
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path.to_string_lossy().into_owned()
}

#[tokio::test]
async fn a_check_that_cannot_run_keeps_the_source_and_says_why() {
    use srec_core::domain::processor::LogLevel;

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("show.flv");
    std::fs::write(&source, b"source").unwrap();
    let sources = [source.to_string_lossy().into_owned()];
    let failing = script(
        dir.path(),
        "failing",
        "echo broken >&2; exit 1",
        "echo broken>&2\r\nexit /b 1",
    );
    let silent = script(dir.path(), "silent", "exit 0", "exit /b 0");
    let hanging = script(
        dir.path(),
        "hanging",
        "exec sleep 30",
        "powershell.exe -NoProfile -Command \"Start-Sleep -Seconds 30\"",
    );
    for (ffprobe, reason) in [
        ("/nonexistent/ffprobe", "ffprobe"),
        (&failing, "broken"),
        (&silent, "no media was found"),
        (&hanging, "timed out"),
    ] {
        let (log, mut logged) = tokio::sync::mpsc::channel(8);
        let ctx = ProcessorContext::new(
            "check",
            srec_core::domain::processor::ProgressReporter::noop("check"),
            super::super::JobLogSink::new(log, Arc::default()),
            tokio_util::sync::CancellationToken::new(),
        );
        let mut check = ContentCheck::of_copy(ffprobe, &sources, Path::new("unused.mp4"));
        check.idle_timeout = Duration::from_millis(500);
        assert!(
            !check.sources_may_be_removed(&ctx).await.unwrap(),
            "{ffprobe}"
        );
        let mut warnings = Vec::new();
        while let Ok(entry) = logged.try_recv() {
            if entry.level == LogLevel::Warn {
                warnings.push(entry.message);
            }
        }
        assert_eq!(warnings.len(), 1, "{ffprobe}: {warnings:?}");
        assert!(
            warnings[0].starts_with(&format!("Keeping {}", sources[0]))
                && warnings[0].contains(reason),
            "{ffprobe}: {warnings:?}"
        );
    }
}

/// A data track that starts late, as in FLV files that repeat their script
/// tag, is no loss, but audio is. Whether chosen tracks include the audio
/// cannot be told, and neither can which of several sources a message is about.
#[test]
fn late_tracks_matter_by_what_ffmpeg_says_they_are() {
    let one = ["show.flv".to_owned()];
    let several = ["show.flv".to_owned(), "next.flv".to_owned()];
    let check_of = |sources: &[String], chosen, messages: &[&str], late_tracks| {
        let logs: Vec<_> = messages
            .iter()
            .map(|message| JobLogEntry::info(format!("[in#0/flv @ 0x5a5b] {message}")))
            .collect();
        ContentCheck::of_copy("ffprobe", sources, Path::new("unused.mp4"))
            .with_chosen_tracks(chosen)
            .with_run_logs(&logs)
            .check_late_tracks("show.flv", late_tracks)
    };
    let check = |messages: &[&str], late_tracks| check_of(&one, false, messages, late_tracks);
    let audio = "[warning] New audio stream with index 1 at pos:2893673 and DTS:12.002s";
    let data = "New data stream with index 2 at pos:2893673 and DTS:12.002s";
    assert_eq!(check(&[data], 1), Ok(()));
    assert!(matches!(
        check(&[data, audio], 2),
        Err(Verdict::Incomplete(_))
    ));
    assert!(matches!(
        check_of(&one, true, &[data, audio], 2),
        Err(Verdict::Unknown(_))
    ));
    assert_eq!(check_of(&one, true, &[data], 1), Ok(()));
    assert!(matches!(
        check_of(&several, false, &[data], 1),
        Err(Verdict::Unknown(_))
    ));
    assert!(matches!(
        check_of(&several, false, &[data, audio], 1),
        Err(Verdict::Incomplete(_))
    ));
    assert!(matches!(check(&[data], 2), Err(Verdict::Unknown(_))));
    assert!(matches!(check(&[], 1), Err(Verdict::Unknown(_))));
}

#[test]
fn a_break_in_the_chain_of_flv_tags_is_told_from_a_cut_off_end() {
    let tag = |kind: u8, len: usize| {
        let mut tag = vec![kind, 0, (len >> 8) as u8, len as u8, 0, 0, 0, 0, 0, 0, 0];
        tag.resize(FLV_TAG_HEADER_LEN + len, 0xaf);
        let total = tag.len() as u32;
        tag.extend(total.to_be_bytes());
        tag
    };
    let mut intact = b"FLV\x01\x05\0\0\0\x09\0\0\0\0".to_vec();
    let mut starts = Vec::new();
    for _ in 0..10 {
        for (kind, len) in [(18, 40), (9, 500), (8, 100)] {
            starts.push(intact.len());
            intact.extend(tag(kind, len));
        }
    }
    let changed = |at: usize, bytes: &[u8]| {
        let mut file = intact.clone();
        file[at..at + bytes.len()].copy_from_slice(bytes);
        file
    };
    let video = starts[13];
    for (what, file, broken) in [
        ("intact", intact.clone(), false),
        ("cut off in a tag", intact[..video + 200].to_vec(), false),
        ("cut off in a header", intact[..video + 5].to_vec(), false),
        ("damage inside a tag", changed(video + 50, &[0; 100]), false),
        (
            "wrong length after a tag",
            changed(starts[14] - 4, &[0; 4]),
            false,
        ),
        ("unknown tag", changed(video, &[15]), false),
        ("damage over a header", changed(video - 50, &[0; 100]), true),
        ("length beyond the end", changed(video + 1, &[0xff]), true),
        ("zeroed end", [intact.clone(), vec![0; 100]].concat(), true),
        ("not FLV", vec![1; 5000], false),
    ] {
        for chunk_len in [700, file.len()] {
            let mut tags = FlvTags::default();
            let mut chunks = file.chunks(chunk_len).peekable();
            while let Some(chunk) = chunks.next() {
                tags.add(chunk, chunks.peek().is_none());
            }
            assert_eq!(tags.broken, broken, "{what}, chunks of {chunk_len}");
        }
    }
}

#[test]
fn bytes_between_mpegts_packets_are_counted_across_chunks_and_packet_lengths() {
    for packet_len in TS_PACKET_LENGTHS {
        let packet = {
            let mut packet = vec![0xff; packet_len];
            packet[0] = TS_SYNC_BYTE;
            packet
        };
        let packets = |count| packet.repeat(count);
        let lost = |file: &[u8], chunk_len: usize| {
            let mut state = TsPackets::default();
            let mut chunks = file.chunks(chunk_len).peekable();
            while let Some(chunk) = chunks.next() {
                state.add(chunk, chunks.peek().is_none());
            }
            state.lost_bytes
        };
        let zeroes = vec![0; 1000];
        let torn = &packet[..packet_len / 2];
        for (file, expected) in [
            (packets(40), 0),
            ([packets(20), zeroes.clone(), packets(20)].concat(), 1000),
            ([packets(20), torn.to_vec(), packets(20)].concat(), 0),
            ([packets(20), torn.to_vec()].concat(), 0),
            ([packets(20), zeroes.clone()].concat(), 1000),
        ] {
            for chunk_len in [packet_len * 6 + 1, file.len()] {
                assert_eq!(lost(&file, chunk_len), expected, "{packet_len} {chunk_len}");
            }
        }
    }
}
