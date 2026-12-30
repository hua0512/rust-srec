use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

use super::resolution::{
    VideoDimensions, parse_ffprobe_video_dimensions, resolve_canvas_dimensions,
};
use super::*;
use crate::processors::test_utils::context_with_failed_part;
use crate::processors::traits::JobLogSink;
use srec_core::domain::processor::{LogLevel, ManifestScope, ManifestSegment, ProgressReporter};

fn manifest(danmu: &[&str]) -> PipelineInputManifest {
    PipelineInputManifest::new(
        "session",
        "streamer",
        ManifestScope::Segment { index: 0 },
        vec![ManifestSegment {
            segment_index: 0,
            video: vec!["/rec/a.mp4".to_string()],
            danmu: danmu.iter().map(|path| path.to_string()).collect(),
            paired: Vec::new(),
        }],
    )
}

fn strings(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|path| path.to_string()).collect()
}

#[test]
fn session_pairing_selects_recorded_danmu_by_spelling_then_stem() {
    let inputs = strings(&["/rec/a.mp4", "/rec/a.xml", "/rec/b.xml", "/rec/c.ass"]);
    assert_eq!(
        DanmakuFactoryProcessor::select_danmu_xml_inputs(
            &inputs,
            Some(&manifest(&["/rec/a.xml"])),
            true
        ),
        vec!["/rec/a.xml"]
    );

    // An upstream step moved the recording: the stem still resolves it.
    let relocated = strings(&["/archive/a.mp4", "/archive/A.xml", "/archive/b.xml"]);
    assert_eq!(
        DanmakuFactoryProcessor::select_danmu_xml_inputs(
            &relocated,
            Some(&manifest(&["/rec/a.xml", "/rec/a.xml"])),
            true
        ),
        vec!["/archive/A.xml"]
    );

    // Relocated `_danmaku` variant also resolves to its recorded segment.
    let suffixed = strings(&["/archive/a_danmaku.xml", "/archive/b.xml"]);
    assert_eq!(
        DanmakuFactoryProcessor::select_danmu_xml_inputs(
            &suffixed,
            Some(&manifest(&["/rec/a.xml"])),
            true
        ),
        vec!["/archive/a_danmaku.xml"]
    );

    // A merge joined the other parts, and this one had no place in it.
    let merged = strings(&["/rec/a_merged.mp4", "/rec/a_merged.xml", "/rec/z.xml"]);
    assert_eq!(
        DanmakuFactoryProcessor::select_danmu_xml_inputs(
            &merged,
            Some(&manifest(&["/rec/a.xml", "/rec/z.xml"])),
            true
        ),
        vec!["/rec/z.xml", "/rec/a_merged.xml"]
    );

    // Nothing recorded is present, no pairing, or pairing disabled: every `.xml` input.
    for (manifest, prefer) in [
        (Some(manifest(&["/rec/zzz.xml"])), true),
        (None, true),
        (Some(manifest(&["/rec/a.xml"])), false),
    ] {
        assert_eq!(
            DanmakuFactoryProcessor::select_danmu_xml_inputs(&inputs, manifest.as_ref(), prefer),
            vec!["/rec/a.xml", "/rec/b.xml"]
        );
    }
}

/// A stand-in DanmakuFactory that writes its `-o` argument; an input named
/// `fail*` writes and then exits non-zero, one named `nothing*` exits zero
/// without writing anything.
fn fake_danmaku_factory(dir: &Path) -> String {
    #[cfg(windows)]
    let (name, script) = (
        "DanmakuFactory.cmd",
        concat!(
            "@echo off\r\nsetlocal\r\n:args\r\nif \"%~1\"==\"\" goto run\r\n",
            "if \"%~1\"==\"-o\" set \"output=%~2\"\r\n",
            "if \"%~1\"==\"-i\" set \"input=%~2\"\r\n",
            "shift\r\ngoto args\r\n:run\r\n",
            "if not \"%input:nothing=%\"==\"%input%\" exit /b 0\r\n",
            "echo [Script Info]> \"%output%\"\r\n",
            "if not \"%input:fail=%\"==\"%input%\" exit /b 3\r\nexit /b 0\r\n",
        ),
    );
    #[cfg(not(windows))]
    let (name, script) = (
        "DanmakuFactory.sh",
        concat!(
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n",
            "    -o) output=\"$2\"; shift;;\n",
            "    -i) input=\"$2\"; shift;;\n",
            "  esac\n  shift\ndone\n",
            "case \"$input\" in *nothing*) exit 0;; esac\n",
            "printf '[Script Info]' > \"$output\"\n",
            "case \"$input\" in *fail*) exit 3;; esac\nexit 0\n",
        ),
    );
    let path = dir.join(name);
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    path.to_string_lossy().into_owned()
}

#[tokio::test]
async fn staged_subtitles_are_published_together_or_not_at_all() {
    let temp = TempDir::new().unwrap();
    let binary = fake_danmaku_factory(temp.path());
    let good = temp.path().join("good.xml");
    let fail = temp.path().join("fail.xml");
    tokio::fs::write(&good, "<i></i>").await.unwrap();
    tokio::fs::write(&fail, "<i></i>").await.unwrap();
    let processor = DanmakuFactoryProcessor::new();
    let ctx = ProcessorContext::noop("test");

    let failing = ProcessorInput {
        inputs: strings(&[&good.to_string_lossy(), &fail.to_string_lossy()]),
        config: Some(serde_json::json!({ "binary_path": binary }).to_string()),
        ..Default::default()
    };
    let error = processor.process(&failing, &ctx).await.unwrap_err();
    assert!(error.to_string().contains("exit code"), "{error}");
    assert!(!good.with_extension("ass").exists());
    assert!(!fail.with_extension("ass").exists());

    let succeeding = ProcessorInput {
        inputs: strings(&[&good.to_string_lossy()]),
        config: Some(serde_json::json!({ "binary_path": binary }).to_string()),
        ..Default::default()
    };
    let output = processor.process(&succeeding, &ctx).await.unwrap();
    let ass = good.with_extension("ass");
    // The Windows stand-in writes through `echo`, which appends CRLF.
    assert_eq!(
        tokio::fs::read_to_string(&ass).await.unwrap().trim_end(),
        "[Script Info]"
    );
    assert_eq!(output.items_produced, vec![ass.to_string_lossy()]);
    assert_eq!(
        output.outputs,
        vec![
            good.to_string_lossy().into_owned(),
            ass.to_string_lossy().into_owned()
        ]
    );
    let leftovers: Vec<_> = std::fs::read_dir(temp.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// With output verification off, an XML whose conversion wrote nothing is
/// reported as skipped and passed through; only converted XMLs are deleted.
#[tokio::test]
async fn source_xml_is_deleted_only_when_its_subtitle_was_published() {
    let temp = TempDir::new().unwrap();
    let binary = fake_danmaku_factory(temp.path());
    let good = temp.path().join("good.xml");
    let nothing = temp.path().join("nothing.xml");
    tokio::fs::write(&good, "<i></i>").await.unwrap();
    tokio::fs::write(&nothing, "<i></i>").await.unwrap();
    let input = ProcessorInput {
        inputs: strings(&[&good.to_string_lossy(), &nothing.to_string_lossy()]),
        config: Some(
            serde_json::json!({
                "binary_path": binary,
                "verify_output_exists": false,
                "delete_source_xml_on_success": true,
            })
            .to_string(),
        ),
        ..Default::default()
    };

    let output = DanmakuFactoryProcessor::new()
        .process(&input, &ProcessorContext::noop("test"))
        .await
        .unwrap();
    let ass = good.with_extension("ass");
    assert!(!good.exists(), "a converted XML is deleted");
    assert!(nothing.exists(), "an XML that produced nothing is kept");
    assert!(!nothing.with_extension("ass").exists());
    assert_eq!(output.succeeded_inputs, vec![good.to_string_lossy()]);
    assert_eq!(
        output.skipped_inputs,
        vec![SkippedInput::new(
            nothing.to_string_lossy(),
            SkipReason::NoOutputProduced,
            true
        )]
    );
    assert_eq!(
        output.outputs,
        vec![
            nothing.to_string_lossy().into_owned(),
            ass.to_string_lossy().into_owned()
        ]
    );
}

/// The removal shared by the media processors spares a failed part's file.
#[tokio::test]
async fn source_xml_of_a_failed_part_is_kept_after_its_conversion() {
    let temp = TempDir::new().unwrap();
    let binary = fake_danmaku_factory(temp.path());
    let paths = ["good.xml", "kept.xml"].map(|name| temp.path().join(name));
    for path in &paths {
        tokio::fs::write(path, "<i></i>").await.unwrap();
    }
    let [good, kept] = paths.each_ref().map(|path| path.to_string_lossy());
    let input = ProcessorInput {
        inputs: strings(&[&good, &kept]),
        config: Some(
            serde_json::json!({
                "binary_path": binary,
                "delete_source_xml_on_success": true,
            })
            .to_string(),
        ),
        ..Default::default()
    };

    let output = DanmakuFactoryProcessor::new()
        .process(&input, &context_with_failed_part(&[&kept]))
        .await
        .unwrap();
    assert!(!paths[0].exists());
    assert!(paths[1].exists());
    let subtitles = paths
        .each_ref()
        .map(|path| path.with_extension("ass").to_string_lossy().into_owned());
    assert!(Path::new(&subtitles[1]).exists());
    let [good_ass, kept_ass] = subtitles;
    assert_eq!(output.outputs, [kept.into_owned(), good_ass, kept_ass]);
}

#[test]
fn tool_command_is_none_by_default_and_some_when_binary_path_or_env_is_set() {
    let processor = DanmakuFactoryProcessor::new();

    assert_eq!(
        processor.tool_command_with_env(Tool::DanmakuFactory, None, None),
        None
    );
    assert_eq!(
        processor.tool_command_with_env(
            Tool::DanmakuFactory,
            Some(r#"{"binary_path": "   "}"#),
            Some("   ")
        ),
        None
    );
    assert_eq!(
        processor.tool_command_with_env(
            Tool::DanmakuFactory,
            None,
            Some(" /usr/local/bin/DanmakuFactory ")
        ),
        Some("/usr/local/bin/DanmakuFactory".to_string())
    );
    assert_eq!(
        processor.tool_command_with_env(
            Tool::DanmakuFactory,
            Some(r#"{"binary_path": " /opt/bin/DanmakuFactory "}"#),
            Some("/usr/local/bin/DanmakuFactory")
        ),
        Some("/opt/bin/DanmakuFactory".to_string())
    );
    assert_eq!(
        processor.tool_command_with_env(
            Tool::Ffmpeg,
            Some(r#"{"binary_path": "/opt/bin/DanmakuFactory"}"#),
            Some("/usr/local/bin/DanmakuFactory")
        ),
        None
    );
}

#[tokio::test]
async fn native_in_process_conversion_applies_extra_args_and_handles_empty_xml() {
    let temp = TempDir::new().unwrap();
    let xml = temp.path().join("chat.xml");
    let empty = temp.path().join("quiet.xml");
    tokio::fs::write(
        &xml,
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><i>",
            "<d p=\"1.5,1,25,16777215,1700000000,0,12345,0\" user=\"Alice\">hello world</d>",
            "</i>"
        ),
    )
    .await
    .unwrap();
    tokio::fs::write(&empty, "<?xml version=\"1.0\" encoding=\"UTF-8\"?><i></i>")
        .await
        .unwrap();

    let processor = DanmakuFactoryProcessor::new();
    let ctx = ProcessorContext::noop("native-test");

    // 1. Native conversion with structured visual settings + extra_args override precedence.
    let input = ProcessorInput {
        inputs: strings(&[&xml.to_string_lossy()]),
        config: Some(
            serde_json::json!({
                "width": 1280,
                "height": 720,
                "font_name": "SimHei",
                "font_size": 36,
                "bold": true,
                "opacity": 204,
                "outline": 1.0,
                "shadow": 0.0,
                "display_area": 0.75,
                "density": -1,
                "block_modes": ["REPEAT"],
                "show_msgbox": false,
                "width_mode": "proportional",
                "scroll_speed": "constant",
                "extra_args": [
                    "--fontsize", "48",
                    "-N", "CustomFont",
                    "--giftmergetolerance", "5"
                ]
            })
            .to_string(),
        ),
        ..Default::default()
    };
    let output = processor
        .process_with_env(&input, &ctx, None)
        .await
        .unwrap();
    let ass = xml.with_extension("ass");
    assert!(ass.exists(), "native conversion should publish ASS file");
    let content = tokio::fs::read_to_string(&ass).await.unwrap();
    assert!(content.contains("[Script Info]"), "{content}");
    assert!(content.contains("PlayResX: 1280"), "{content}");
    assert!(content.contains("PlayResY: 720"), "{content}");
    // `extra_args` overrides structured `font_name`/`font_size`, while structured `bold`, `opacity`, and `outline` apply.
    assert!(
        content.contains("Style: R2L,CustomFont,48,&H33FFFFFF,&H00FFFFFF,&H00000000,&H00000000,1,"),
        "{content}"
    );
    assert!(content.contains("hello\\hworld"), "{content}");
    assert_eq!(output.items_produced, vec![ass.to_string_lossy()]);
    assert!(
        output
            .logs
            .iter()
            .any(|entry| entry.message.contains("giftmergetolerance")),
        "deprecated flag warning should be recorded in job logs"
    );
    assert!(
        !output
            .logs
            .iter()
            .any(|entry| entry.message.contains("External DanmakuFactory CLI")),
        "native conversion should not emit external CLI deprecation warning"
    );

    // 2. Empty XML with default verify_output_exists=true writes valid header-only ASS.
    let empty_keep = ProcessorInput {
        inputs: strings(&[&empty.to_string_lossy()]),
        ..Default::default()
    };
    let keep_out = processor
        .process_with_env(&empty_keep, &ctx, None)
        .await
        .unwrap();
    let empty_ass = empty.with_extension("ass");
    assert!(empty_ass.exists());
    let empty_content = tokio::fs::read_to_string(&empty_ass).await.unwrap();
    assert!(empty_content.contains("[Events]"), "{empty_content}");
    assert_eq!(keep_out.items_produced, vec![empty_ass.to_string_lossy()]);
    tokio::fs::remove_file(&empty_ass).await.unwrap();

    // 3. Empty XML with verify_output_exists=false skips publishing.
    let empty_skip = ProcessorInput {
        inputs: strings(&[&empty.to_string_lossy()]),
        config: Some(serde_json::json!({ "verify_output_exists": false }).to_string()),
        ..Default::default()
    };
    let skip_out = processor
        .process_with_env(&empty_skip, &ctx, None)
        .await
        .unwrap();
    assert!(!empty_ass.exists());
    assert!(skip_out.items_produced.is_empty());
    assert_eq!(
        skip_out.skipped_inputs,
        vec![SkippedInput::new(
            empty.to_string_lossy(),
            SkipReason::NoOutputProduced,
            true
        )]
    );
}

#[tokio::test]
async fn external_binary_emits_single_deprecation_warning_to_logs_and_sink() {
    let temp = TempDir::new().unwrap();
    let binary = fake_danmaku_factory(temp.path());
    let first = temp.path().join("first.xml");
    let second = temp.path().join("second.xml");
    tokio::fs::write(&first, "<i></i>").await.unwrap();
    tokio::fs::write(&second, "<i></i>").await.unwrap();

    let processor = DanmakuFactoryProcessor::new();
    let cases = [
        (
            "config",
            Some(serde_json::json!({ "binary_path": binary }).to_string()),
            None,
            "binary_path",
            "DANMAKU_FACTORY_PATH",
        ),
        (
            "env",
            None,
            Some(binary.as_str()),
            "DANMAKU_FACTORY_PATH",
            "binary_path",
        ),
        (
            "config_overrides_env",
            Some(serde_json::json!({ "binary_path": binary }).to_string()),
            Some("/ignored/env/DanmakuFactory"),
            "binary_path",
            "DANMAKU_FACTORY_PATH",
        ),
    ];

    for (label, config, env_binary, expected_source, unexpected_source) in cases {
        let (log_tx, mut log_rx) = tokio::sync::mpsc::channel(32);
        let ctx = ProcessorContext::new(
            format!("deprecation-{label}"),
            ProgressReporter::noop(format!("deprecation-{label}")),
            JobLogSink::new(log_tx, Arc::new(AtomicUsize::new(0))),
            CancellationToken::new(),
        );
        let input = ProcessorInput {
            inputs: strings(&[&first.to_string_lossy(), &second.to_string_lossy()]),
            config,
            ..Default::default()
        };

        let output = processor
            .process_with_env(&input, &ctx, env_binary)
            .await
            .unwrap();

        let mut sink_logs = Vec::new();
        while let Ok(entry) = log_rx.try_recv() {
            sink_logs.push(entry);
        }

        for (channel_name, entries) in [("output.logs", &output.logs), ("log_sink", &sink_logs)] {
            let warnings: Vec<_> = entries
                .iter()
                .filter(|entry| {
                    entry.level == LogLevel::Warn
                        && entry.message.contains("External DanmakuFactory CLI")
                        && entry.message.contains("deprecated")
                })
                .collect();
            assert_eq!(
                warnings.len(),
                1,
                "{label}/{channel_name} should record exactly one deprecation warning per job: {entries:?}"
            );
            assert!(
                warnings[0].message.contains(expected_source),
                "{label}/{channel_name} should identify {expected_source}: {}",
                warnings[0].message
            );
            assert!(
                !warnings[0].message.contains(unexpected_source),
                "{label}/{channel_name} should not name {unexpected_source}: {}",
                warnings[0].message
            );
        }
    }
}

#[test]
fn ffprobe_dimension_parsing_and_aspect_baseline_handle_sar_rotation_and_single_axis() {
    let portrait = r#"{
        "streams": [{ "width": 1080, "height": 1920, "sample_aspect_ratio": "1:1" }]
    }"#;
    assert_eq!(
        parse_ffprobe_video_dimensions(portrait).unwrap(),
        VideoDimensions {
            width: 1080,
            height: 1920
        }
    );

    let anamorphic = r#"{
        "streams": [{ "width": 1440, "height": 1080, "sample_aspect_ratio": "4:3" }]
    }"#;
    assert_eq!(
        parse_ffprobe_video_dimensions(anamorphic).unwrap(),
        VideoDimensions {
            width: 1920,
            height: 1080
        }
    );

    let side_rotated = r#"{
        "streams": [{
            "width": 1920,
            "height": 1080,
            "sample_aspect_ratio": "1:1",
            "side_data_list": [{ "rotation": -90 }]
        }]
    }"#;
    assert_eq!(
        parse_ffprobe_video_dimensions(side_rotated).unwrap(),
        VideoDimensions {
            width: 1080,
            height: 1920
        }
    );

    let tag_rotated = r#"{
        "streams": [{
            "width": 1280,
            "height": 720,
            "tags": { "rotate": "270" }
        }]
    }"#;
    assert_eq!(
        parse_ffprobe_video_dimensions(tag_rotated).unwrap(),
        VideoDimensions {
            width: 720,
            height: 1280
        }
    );

    // Side-data rotation (0°) takes precedence over a stale rotate tag.
    let side_overrides_tag = r#"{
        "streams": [{
            "width": 1920,
            "height": 1080,
            "tags": { "rotate": "90" },
            "side_data_list": [{ "rotation": 0 }]
        }]
    }"#;
    assert_eq!(
        parse_ffprobe_video_dimensions(side_overrides_tag).unwrap(),
        VideoDimensions {
            width: 1920,
            height: 1080
        }
    );

    assert!(parse_ffprobe_video_dimensions(r#"{"streams":[]}"#).is_err());
    assert!(parse_ffprobe_video_dimensions(r#"{"streams":[{"width":0,"height":1080}]}"#).is_err());

    // Setting only height = 2160 under MatchAspect uses 2160 as the short-edge baseline.
    assert_eq!(
        resolve_canvas_dimensions(
            DanmakuResolutionMode::MatchAspect,
            VideoDimensions {
                width: 1920,
                height: 1080
            },
            None,
            Some(2160)
        ),
        danmaku::Resolution::new(3840, 2160)
    );
    assert_eq!(
        resolve_canvas_dimensions(
            DanmakuResolutionMode::MatchAspect,
            VideoDimensions {
                width: 720,
                height: 1280
            },
            None,
            Some(2160)
        ),
        danmaku::Resolution::new(2160, 3840)
    );
}

/// Stand-in `ffprobe` whose JSON output is keyed on the `-i <file>` argument:
/// `*landscape*` -> 1280x720, `*portrait*` -> 720x1280, `*rotated*` -> 1920x1080 rotated -90°,
/// `*broken*` -> exits non-zero.
fn fake_ffprobe(dir: &Path) -> String {
    #[cfg(windows)]
    let (name, script) = (
        "ffprobe_fake.cmd",
        concat!(
            "@echo off\r\nsetlocal\r\n:next\r\nif \"%~2\"==\"\" goto done\r\n",
            "shift\r\ngoto next\r\n:done\r\nset \"file=%~1\"\r\n",
            "if not \"%file:broken=%\"==\"%file%\" (echo probe error 1>&2 & exit /b 1)\r\n",
            "if not \"%file:portrait=%\"==\"%file%\" (echo {\"streams\":[{\"width\":720,\"height\":1280,\"sample_aspect_ratio\":\"1:1\"}]} & exit /b 0)\r\n",
            "if not \"%file:rotated=%\"==\"%file%\" (echo {\"streams\":[{\"width\":1920,\"height\":1080,\"side_data_list\":[{\"rotation\":-90}]}]} & exit /b 0)\r\n",
            "echo {\"streams\":[{\"width\":1280,\"height\":720,\"sample_aspect_ratio\":\"1:1\"}]}\r\n",
            "exit /b 0\r\n",
        ),
    );
    #[cfg(not(windows))]
    let (name, script) = (
        "ffprobe_fake.sh",
        concat!(
            "#!/bin/sh\nfile=\"\"\nfor arg in \"$@\"; do file=\"$arg\"; done\n",
            "case \"$file\" in\n",
            "  *broken*) echo 'probe error' >&2; exit 1;;\n",
            "  *portrait*) printf '%s\\n' '{\"streams\":[{\"width\":720,\"height\":1280,\"sample_aspect_ratio\":\"1:1\"}]}';;\n",
            "  *rotated*) printf '%s\\n' '{\"streams\":[{\"width\":1920,\"height\":1080,\"side_data_list\":[{\"rotation\":-90}]}]}';;\n",
            "  *) printf '%s\\n' '{\"streams\":[{\"width\":1280,\"height\":720,\"sample_aspect_ratio\":\"1:1\"}]}';;\n",
            "esac\n",
        ),
    );
    let path = dir.join(name);
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    path.to_string_lossy().into_owned()
}

#[tokio::test]
async fn auto_resolution_handles_mixed_segments_derivatives_circuit_breaker_and_overrides() {
    let temp = TempDir::new().unwrap();
    let ffprobe = fake_ffprobe(temp.path());

    let xml_body = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><i>",
        "<d p=\"1.0,1,25,16777215,1700000000,0,1,0\" user=\"Alice\">hello</d>",
        "<sc ts=\"2.0\" uid=\"42\" user=\"Bob\" price=\"30\" time=\"30\">nice stream</sc>",
        "</i>"
    );

    // Segment 0 remuxed in same container (`_remux.mp4` replacing `.mp4`), segment 1 portrait `.flv`.
    let seg0_video = temp.path().join("landscape_seg0_remux.mp4");
    let seg0_xml = temp.path().join("landscape_seg0.xml");
    let seg1_video = temp.path().join("portrait_seg1.flv");
    let seg1_xml = temp.path().join("portrait_seg1.xml");
    for path in [&seg0_video, &seg1_video] {
        tokio::fs::write(path, b"video").await.unwrap();
    }
    for path in [&seg0_xml, &seg1_xml] {
        tokio::fs::write(path, xml_body).await.unwrap();
    }

    let session_manifest = Arc::new(PipelineInputManifest::new(
        "session-mixed",
        "streamer-1",
        ManifestScope::Session,
        vec![
            ManifestSegment {
                segment_index: 0,
                video: vec![
                    temp.path()
                        .join("landscape_seg0.mp4")
                        .to_string_lossy()
                        .into_owned(),
                ],
                danmu: vec![seg0_xml.to_string_lossy().into_owned()],
                paired: Vec::new(),
            },
            ManifestSegment {
                segment_index: 1,
                video: vec![seg1_video.to_string_lossy().into_owned()],
                danmu: vec![seg1_xml.to_string_lossy().into_owned()],
                paired: Vec::new(),
            },
        ],
    ));

    let processor = DanmakuFactoryProcessor::new();
    let ctx = ProcessorContext::noop("auto-res-test");

    // 1. Default config (resolution_mode omitted, width/height unset) -> MatchAspect (1080p short edge),
    //    matching `_remux` derivative video on segment 0 and portrait video on segment 1.
    let aspect_input = ProcessorInput {
        inputs: strings(&[
            &seg0_video.to_string_lossy(),
            &seg0_xml.to_string_lossy(),
            &seg1_video.to_string_lossy(),
            &seg1_xml.to_string_lossy(),
        ]),
        manifest: Some(session_manifest.clone()),
        ..Default::default()
    };
    let aspect_out = processor
        .process_with_tools(&aspect_input, &ctx, None, &ffprobe)
        .await
        .unwrap();
    let seg0_ass = tokio::fs::read_to_string(seg0_xml.with_extension("ass"))
        .await
        .unwrap();
    let seg1_ass = tokio::fs::read_to_string(seg1_xml.with_extension("ass"))
        .await
        .unwrap();
    assert!(seg0_ass.contains("PlayResX: 1920"), "{seg0_ass}");
    assert!(seg0_ass.contains("PlayResY: 1080"), "{seg0_ass}");
    assert!(seg1_ass.contains("PlayResX: 1080"), "{seg1_ass}");
    assert!(seg1_ass.contains("PlayResY: 1920"), "{seg1_ass}");
    assert!(seg1_ass.contains(" 1920)"), "{seg1_ass}");
    assert!(
        aspect_out
            .metadata
            .as_deref()
            .is_some_and(|m| m.contains(r#""resolution_mode":"match_aspect""#))
    );

    // 2. MatchVideo applies exact probed display dimensions per segment and adapts MsgBox height.
    let video_input = ProcessorInput {
        inputs: aspect_input.inputs.clone(),
        manifest: Some(session_manifest.clone()),
        config: Some(serde_json::json!({ "resolution_mode": "match_video" }).to_string()),
        ..Default::default()
    };
    processor
        .process_with_tools(&video_input, &ctx, None, &ffprobe)
        .await
        .unwrap();
    let seg0_ass = tokio::fs::read_to_string(seg0_xml.with_extension("ass"))
        .await
        .unwrap();
    let seg1_ass = tokio::fs::read_to_string(seg1_xml.with_extension("ass"))
        .await
        .unwrap();
    assert!(seg0_ass.contains("PlayResX: 1280"), "{seg0_ass}");
    assert!(seg0_ass.contains("PlayResY: 720"), "{seg0_ass}");
    assert!(seg0_ass.contains(" 720)"), "{seg0_ass}");
    assert!(seg1_ass.contains("PlayResX: 720"), "{seg1_ass}");
    assert!(seg1_ass.contains("PlayResY: 1280"), "{seg1_ass}");
    assert!(seg1_ass.contains(" 1280)"), "{seg1_ass}");

    // 3. Explicit Fixed mode and implicit Fixed (width/height without resolution_mode) skip probing
    //    AND still adapt default MsgBox to the fixed non-1080p canvas.
    let missing_probe = temp
        .path()
        .join("no_such_ffprobe")
        .to_string_lossy()
        .into_owned();
    for cfg in [
        serde_json::json!({ "resolution_mode": "fixed", "width": 1600, "height": 900 }),
        serde_json::json!({ "width": 1600, "height": 900 }),
    ] {
        let fixed_input = ProcessorInput {
            inputs: aspect_input.inputs.clone(),
            manifest: Some(session_manifest.clone()),
            config: Some(cfg.to_string()),
            ..Default::default()
        };
        let out = processor
            .process_with_tools(&fixed_input, &ctx, None, &missing_probe)
            .await
            .unwrap();
        let seg1_ass = tokio::fs::read_to_string(seg1_xml.with_extension("ass"))
            .await
            .unwrap();
        assert!(seg1_ass.contains("PlayResX: 1600"), "{seg1_ass}");
        assert!(seg1_ass.contains("PlayResY: 900"), "{seg1_ass}");
        assert!(seg1_ass.contains(" 900)"), "{seg1_ass}");
        assert!(
            !out.logs.iter().any(|entry| entry.level == LogLevel::Warn),
            "fixed mode should not invoke ffprobe or log warnings: {:?}",
            out.logs
        );
    }

    // 4. Missing ffprobe binary triggers a single circuit-breaker warning across a multi-segment job.
    let missing_probe_out = processor
        .process_with_tools(&aspect_input, &ctx, None, &missing_probe)
        .await
        .unwrap();
    let unavailable_warnings: Vec<_> = missing_probe_out
        .logs
        .iter()
        .filter(|entry| entry.level == LogLevel::Warn && entry.message.contains("FFprobe binary"))
        .collect();
    assert_eq!(
        unavailable_warnings.len(),
        1,
        "missing ffprobe should warn once per job: {:?}",
        missing_probe_out.logs
    );

    // 5. Segment-stage XML-only job finds same-stem sibling video on disk (including `_DANMAKU` suffix)
    //    and respects rotation metadata.
    let rotated_video = temp.path().join("rotated_seg.flv");
    let rotated_xml = temp.path().join("rotated_seg_DANMAKU.xml");
    tokio::fs::write(&rotated_video, b"video").await.unwrap();
    tokio::fs::write(&rotated_xml, xml_body).await.unwrap();
    let sibling_input = ProcessorInput {
        inputs: strings(&[&rotated_xml.to_string_lossy()]),
        ..Default::default()
    };
    processor
        .process_with_tools(&sibling_input, &ctx, None, &ffprobe)
        .await
        .unwrap();
    let rotated_ass = tokio::fs::read_to_string(rotated_xml.with_extension("ass"))
        .await
        .unwrap();
    assert!(rotated_ass.contains("PlayResX: 1080"), "{rotated_ass}");
    assert!(rotated_ass.contains("PlayResY: 1920"), "{rotated_ass}");

    // 6. Probe failure logs a warning and falls back to configured dimensions (adapting MsgBox).
    let broken_video = temp.path().join("broken_seg.mp4");
    let broken_xml = temp.path().join("broken_seg.xml");
    tokio::fs::write(&broken_video, b"corrupt").await.unwrap();
    tokio::fs::write(&broken_xml, xml_body).await.unwrap();
    let fallback_input = ProcessorInput {
        inputs: strings(&[
            &broken_video.to_string_lossy(),
            &broken_xml.to_string_lossy(),
        ]),
        config: Some(
            serde_json::json!({
                "resolution_mode": "match_aspect",
                "width": 1280,
                "height": 720,
            })
            .to_string(),
        ),
        ..Default::default()
    };
    let fallback_out = processor
        .process_with_tools(&fallback_input, &ctx, None, &ffprobe)
        .await
        .unwrap();
    let broken_ass = tokio::fs::read_to_string(broken_xml.with_extension("ass"))
        .await
        .unwrap();
    assert!(broken_ass.contains("PlayResX: 1280"), "{broken_ass}");
    assert!(broken_ass.contains("PlayResY: 720"), "{broken_ass}");
    assert!(broken_ass.contains(" 720)"), "{broken_ass}");
    assert!(
        fallback_out.logs.iter().any(|entry| {
            entry.level == LogLevel::Warn
                && entry.message.contains("Failed to probe video resolution")
        }),
        "probe failure should record a warning log: {:?}",
        fallback_out.logs
    );

    // 7. Full resolution override in `extra_args` skips ffprobe altogether (no spurious spawn or info log).
    let override_input = ProcessorInput {
        inputs: strings(&[&rotated_xml.to_string_lossy()]),
        config: Some(
            serde_json::json!({
                "resolution_mode": "match_video",
                "extra_args": ["-r", "1600x900"]
            })
            .to_string(),
        ),
        ..Default::default()
    };
    let override_out = processor
        .process_with_tools(&override_input, &ctx, None, &missing_probe)
        .await
        .unwrap();
    let override_ass = tokio::fs::read_to_string(rotated_xml.with_extension("ass"))
        .await
        .unwrap();
    assert!(override_ass.contains("PlayResX: 1600"), "{override_ass}");
    assert!(override_ass.contains("PlayResY: 900"), "{override_ass}");
    assert!(
        !override_out
            .logs
            .iter()
            .any(|entry| entry.message.contains("Resolved canvas resolution")),
        "unconditional extra_args resolution should skip probing and resolved log: {:?}",
        override_out.logs
    );
}

fn build_test_flv_metadata_only(width: f64, height: f64) -> Vec<u8> {
    // Minimal AMF0 onMetaData script tag with width/height numbers.
    let mut script = Vec::new();
    // AMF0 string "onMetaData"
    script.push(0x02);
    script.extend_from_slice(&(10u16).to_be_bytes());
    script.extend_from_slice(b"onMetaData");
    // AMF0 object
    script.push(0x03);
    for (key, val) in [("width", width), ("height", height)] {
        script.extend_from_slice(&(key.len() as u16).to_be_bytes());
        script.extend_from_slice(key.as_bytes());
        script.push(0x00); // Number
        script.extend_from_slice(&val.to_be_bytes());
    }
    script.extend_from_slice(&[0x00, 0x00, 0x09]); // Object end marker

    let mut cursor = std::io::Cursor::new(Vec::new());
    let mut writer = flv::writer::FlvWriter::new(&mut cursor).unwrap();
    writer
        .write_header(&flv::FlvHeader::new(false, true))
        .unwrap();
    writer
        .write_tag(flv::FlvTagType::ScriptData, &script, 0)
        .unwrap();
    cursor.into_inner()
}

fn build_test_rotated_sar_mp4() -> Vec<u8> {
    fn mp4_box(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(fourcc);
        out.extend_from_slice(body);
        out
    }

    // VisualSampleEntry ("vp09") coded 1440x1080 + pasp 4:3 -> 1920x1080 before rotation.
    let pasp = mp4_box(b"pasp", &[0, 0, 0, 4, 0, 0, 0, 3]);
    let mut visual_body = vec![0u8; 78];
    visual_body[24..26].copy_from_slice(&1440u16.to_be_bytes());
    visual_body[26..28].copy_from_slice(&1080u16.to_be_bytes());
    visual_body.extend_from_slice(&pasp);
    let sample_entry = mp4_box(b"vp09", &visual_body);

    let mut stsd_body = vec![0u8; 8];
    stsd_body[4..8].copy_from_slice(&1u32.to_be_bytes());
    stsd_body.extend_from_slice(&sample_entry);
    let stsd = mp4_box(b"stsd", &stsd_body);
    let stbl = mp4_box(b"stbl", &stsd);
    let minf = mp4_box(b"minf", &stbl);
    let mut hdlr_body = vec![0u8; 24];
    hdlr_body[8..12].copy_from_slice(b"vide");
    let hdlr = mp4_box(b"hdlr", &hdlr_body);
    let mut mdia_body = hdlr;
    mdia_body.extend_from_slice(&minf);
    let mdia = mp4_box(b"mdia", &mdia_body);

    // tkhd v0 with enabled=1 and 90° CW rotation matrix -> display 1080x1920.
    const ONE: i32 = 1 << 16;
    let mut tkhd_body = Vec::with_capacity(84);
    tkhd_body.extend_from_slice(&1u32.to_be_bytes()); // version=0, flags=1 (enabled)
    tkhd_body.extend_from_slice(&[0u8; 36]);
    for v in [0, ONE, 0, -ONE, 0, 0, 0, 0, 1 << 30] {
        tkhd_body.extend_from_slice(&v.to_be_bytes());
    }
    tkhd_body.extend_from_slice(&(1920u32 << 16).to_be_bytes());
    tkhd_body.extend_from_slice(&(1080u32 << 16).to_be_bytes());
    let tkhd = mp4_box(b"tkhd", &tkhd_body);

    let mut trak_body = tkhd;
    trak_body.extend_from_slice(&mdia);
    let moov = mp4_box(b"moov", &mp4_box(b"trak", &trak_body));

    // Non-faststart layout: ftyp -> mdat -> moov at EOF.
    let mut file = mp4_box(b"ftyp", b"isom\0\0\x02\0isommp41");
    file.extend_from_slice(&mp4_box(b"mdat", &[0u8; 1024]));
    file.extend_from_slice(&moov);
    file
}

fn build_test_hevc_ts() -> Vec<u8> {
    fn ts_pkt(pid: u16, pusi: bool, cc: u8, payload: &[u8]) -> Vec<u8> {
        let mut pkt = vec![0xFFu8; 188];
        let af_len = 184 - payload.len();
        pkt[0] = 0x47;
        pkt[1] = (if pusi { 0x40 } else { 0 }) | ((pid >> 8) as u8 & 0x1F);
        pkt[2] = pid as u8;
        if af_len == 0 {
            pkt[3] = 0x10 | (cc & 0x0F);
            pkt[4..].copy_from_slice(payload);
        } else {
            pkt[3] = 0x30 | (cc & 0x0F);
            pkt[4] = (af_len - 1) as u8;
            if af_len > 1 {
                pkt[5] = 0x00;
            }
            pkt[4 + af_len..].copy_from_slice(payload);
        }
        pkt
    }

    let mut pat = vec![
        0x00, 0x00, 0xB0, 0x0D, 0x00, 0x01, 0xC1, 0x00, 0x00, 0x00, 0x01, 0xF0, 0x00,
    ];
    pat.extend_from_slice(&ts::mpeg2_crc32(&pat[1..]).to_be_bytes());
    let mut pmt = vec![
        0x00, 0x02, 0xB0, 0x12, 0x00, 0x01, 0xC1, 0x00, 0x00, 0xE1, 0x00, 0xF0, 0x00, 0x24, 0xE1,
        0x00, 0xF0, 0x00,
    ];
    pmt.extend_from_slice(&ts::mpeg2_crc32(&pmt[1..]).to_be_bytes());

    // Real OBS 1920x1080 HEVC SPS (cropped from 1920x1088).
    let hevc_sps = b"\x42\x01\x01\x01\x40\x00\x00\x03\x00\x90\x00\x00\x03\x00\x00\x03\x00\x78\xa0\x03\xc0\x80\x11\x07\xcb\x96\xb4\xa4\x25\x92\xe3\x01\x6a\x02\x02\x02\x08\x00\x00\x03\x00\x08\x00\x00\x03\x00\xf3\x00\x2e\xf2\x88\x00\x02\x62\x5a\x00\x00\x13\x12\xd0\x20";
    let mut pes = vec![
        0x00, 0x00, 0x01, 0xE0, 0x00, 0x00, 0x80, 0x00, 0x00, 0, 0, 0, 1,
    ];
    pes.extend_from_slice(hevc_sps);

    let mut out = Vec::with_capacity(188 * 3);
    out.extend_from_slice(&ts_pkt(0x0000, true, 0, &pat));
    out.extend_from_slice(&ts_pkt(0x1000, true, 0, &pmt));
    out.extend_from_slice(&ts_pkt(0x0100, true, 0, &pes));
    out
}

#[tokio::test]
async fn native_probing_resolves_flv_mp4_and_ts_without_ffprobe_even_after_mkv_fallback() {
    let temp = TempDir::new().unwrap();
    let xml_body = r#"<?xml version="1.0" encoding="UTF-8"?><i><d p="1.0,1,25,16777215,0,0,0,0">hello</d></i>"#;

    // Place an unsupported MKV first to prove `ffprobe_unavailable` warns once without
    // poisoning subsequent native FLV, rotated MP4, and HEVC TS probes in the same job.
    let seg0_mkv = temp.path().join("seg0.mkv");
    let seg0_xml = temp.path().join("seg0.xml");
    let seg1_flv = temp.path().join("seg1.flv");
    let seg1_xml = temp.path().join("seg1.xml");
    let seg2_mp4 = temp.path().join("seg2.mp4");
    let seg2_xml = temp.path().join("seg2.xml");
    let seg3_ts = temp.path().join("seg3.ts");
    let seg3_xml = temp.path().join("seg3.xml");

    tokio::fs::write(&seg0_mkv, b"\x1A\x45\xDF\xA3matroska")
        .await
        .unwrap();
    tokio::fs::write(&seg1_flv, build_test_flv_metadata_only(720.0, 1280.0))
        .await
        .unwrap();
    tokio::fs::write(&seg2_mp4, build_test_rotated_sar_mp4())
        .await
        .unwrap();
    tokio::fs::write(&seg3_ts, build_test_hevc_ts())
        .await
        .unwrap();
    for xml in [&seg0_xml, &seg1_xml, &seg2_xml, &seg3_xml] {
        tokio::fs::write(xml, xml_body).await.unwrap();
    }

    let manifest = PipelineInputManifest::new(
        "native-session",
        "streamer",
        ManifestScope::Session,
        vec![
            ManifestSegment {
                segment_index: 0,
                video: strings(&[&seg0_mkv.to_string_lossy()]),
                danmu: strings(&[&seg0_xml.to_string_lossy()]),
                paired: Vec::new(),
            },
            ManifestSegment {
                segment_index: 1,
                video: strings(&[&seg1_flv.to_string_lossy()]),
                danmu: strings(&[&seg1_xml.to_string_lossy()]),
                paired: Vec::new(),
            },
            ManifestSegment {
                segment_index: 2,
                video: strings(&[&seg2_mp4.to_string_lossy()]),
                danmu: strings(&[&seg2_xml.to_string_lossy()]),
                paired: Vec::new(),
            },
            ManifestSegment {
                segment_index: 3,
                video: strings(&[&seg3_ts.to_string_lossy()]),
                danmu: strings(&[&seg3_xml.to_string_lossy()]),
                paired: Vec::new(),
            },
        ],
    );

    let missing_ffprobe = temp
        .path()
        .join("no_such_ffprobe")
        .to_string_lossy()
        .into_owned();
    let input = ProcessorInput {
        inputs: strings(&[
            &seg0_mkv.to_string_lossy(),
            &seg0_xml.to_string_lossy(),
            &seg1_flv.to_string_lossy(),
            &seg1_xml.to_string_lossy(),
            &seg2_mp4.to_string_lossy(),
            &seg2_xml.to_string_lossy(),
            &seg3_ts.to_string_lossy(),
            &seg3_xml.to_string_lossy(),
        ]),
        manifest: Some(Arc::new(manifest)),
        config: Some(serde_json::json!({ "resolution_mode": "match_video" }).to_string()),
        ..Default::default()
    };

    let processor = DanmakuFactoryProcessor::new();
    let ctx = ProcessorContext::noop("job-native");
    let out = processor
        .process_with_tools(&input, &ctx, None, &missing_ffprobe)
        .await
        .unwrap();

    // MKV fell back to default 1920x1080 with a single FFprobe unavailable warning.
    let seg0_ass = tokio::fs::read_to_string(seg0_xml.with_extension("ass"))
        .await
        .unwrap();
    assert!(seg0_ass.contains("PlayResX: 1920"), "{seg0_ass}");
    assert!(seg0_ass.contains("PlayResY: 1080"), "{seg0_ass}");
    assert_eq!(
        out.logs
            .iter()
            .filter(|e| e.level == LogLevel::Warn && e.message.contains("FFprobe binary"))
            .count(),
        1,
        "missing ffprobe should warn once only for unsupported MKV: {:?}",
        out.logs
    );

    // Portrait FLV (720x1280), rotated+SAR non-faststart MP4 (1080x1920), and HEVC TS (1920x1080)
    // all resolved natively without invoking ffprobe.
    let seg1_ass = tokio::fs::read_to_string(seg1_xml.with_extension("ass"))
        .await
        .unwrap();
    assert!(seg1_ass.contains("PlayResX: 720"), "{seg1_ass}");
    assert!(seg1_ass.contains("PlayResY: 1280"), "{seg1_ass}");

    let seg2_ass = tokio::fs::read_to_string(seg2_xml.with_extension("ass"))
        .await
        .unwrap();
    assert!(seg2_ass.contains("PlayResX: 1080"), "{seg2_ass}");
    assert!(seg2_ass.contains("PlayResY: 1920"), "{seg2_ass}");

    let seg3_ass = tokio::fs::read_to_string(seg3_xml.with_extension("ass"))
        .await
        .unwrap();
    assert!(seg3_ass.contains("PlayResX: 1920"), "{seg3_ass}");
    assert!(seg3_ass.contains("PlayResY: 1080"), "{seg3_ass}");
}
