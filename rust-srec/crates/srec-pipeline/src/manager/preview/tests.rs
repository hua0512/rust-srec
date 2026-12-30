use serde_json::json;

use super::super::lint::StepProcessor;
use super::*;

/// A step as the processor registered for it describes it.
fn step(
    id: &str,
    processor: &str,
    config: serde_json::Value,
    depends_on: &[&str],
) -> ResolvedPreviewStep {
    let registered = crate::manager::built_in_processors(60, None);
    let runner = registered
        .iter()
        .find(|runner| runner.can_process(processor))
        .unwrap();
    ResolvedPreviewStep {
        id: id.to_owned(),
        submitted_id: id.to_owned(),
        processor: processor.to_owned(),
        preset_name: None,
        info: StepProcessor::of(runner.as_ref(), &config),
        depends_on: depends_on.iter().map(|&id| id.to_owned()).collect(),
        pass_to_next_stage: false,
        continue_on_failure: false,
    }
}

/// Simulate the steps of the three stages, in order.
fn simulate(
    stages: [Vec<ResolvedPreviewStep>; 3],
    session: &PreviewSessionFiles,
    ctx: &PreviewContext,
    failing: Option<(Stage, &str)>,
) -> PipelinePreview {
    let failing = failing.map(|(stage, step_id)| StepRef {
        stage,
        step_id: step_id.to_owned(),
    });
    let resolved = Stage::ALL
        .into_iter()
        .zip(stages)
        .map(|(stage, steps)| ResolvedStage {
            stage,
            steps: (!steps.is_empty()).then_some(steps),
            issues: vec![],
            errors: vec![],
        })
        .collect();
    simulate_resolved(resolved, session, ctx, failing.as_ref(), vec![])
}

/// The names of the files of `ids`.
fn names<'a>(preview: &'a PipelinePreview, ids: &[usize]) -> Vec<&'a str> {
    ids.iter()
        .map(|&id| preview.files[id].name.as_str())
        .collect()
}

fn sample_session(n: usize) -> PreviewSessionFiles {
    let mut videos = Vec::new();
    let mut chats = Vec::new();
    let mut pairs = Vec::new();
    for i in 0..n {
        let v = PreviewFile::from_path(format!("/rec/part_{i}.flv"));
        let c = PreviewFile::from_path(format!("/rec/part_{i}.xml"));
        pairs.push((v.clone(), c.clone()));
        videos.push(v);
        chats.push(c);
    }
    PreviewSessionFiles {
        videos,
        chats,
        audios: Vec::new(),
        pairs,
    }
}

fn sample_ctx(record_danmu: bool) -> PreviewContext {
    PreviewContext {
        streamer_id: "s-1".to_owned(),
        session_id: "sess-1".to_owned(),
        streamer_name: Some("StreamerA".to_owned()),
        session_title: Some("Evening Stream".to_owned()),
        platform: Some("bilibili".to_owned()),
        session_start_ms: Some(1_764_277_440_000), // 2025-11-27T21:04:00Z
        expand_placeholders: true,
        record_danmu,
        danmu_unsupported: false,
    }
}

#[test]
fn a_netdisk_upload_keeps_files_that_an_earlier_one_sent_there() {
    let upload = |id: &str, config: serde_json::Value, depends_on: &[&str]| {
        step(id, "baidupcs", config, depends_on)
    };
    let second_upload = |second: serde_json::Value| {
        let steps = vec![
            upload("first", json!({ "destination_root": "/rec" }), &[]),
            upload("second", second, &["first"]),
        ];
        let result = simulate(
            [vec![], vec![], steps],
            &sample_session(2),
            &sample_ctx(false),
            None,
        );
        let removed: usize = result.removed_local.iter().map(|files| files.count).sum();
        (result.stages[2].steps[1].skip_count, removed)
    };

    assert_eq!(
        second_upload(json!({ "destination_root": "/rec", "remove_source_after_upload": true })),
        (4, 0)
    );
    assert_eq!(
        second_upload(json!({
            "destination_root": "/rec",
            "remove_source_after_upload": true,
            "policy": "overwrite",
        })),
        (0, 4)
    );
    assert_eq!(
        second_upload(json!({ "destination_root": "/old", "remove_source_after_upload": true })),
        (0, 4)
    );
}

#[test]
fn simulates_three_stage_remux_burn_upload_and_delete_accurately() {
    let seg_steps = vec![
        step(
            "remux",
            "remux",
            json!({ "format": "mp4", "remove_input_on_success": true }),
            &[],
        ),
        step("thumb", "thumbnail", json!({}), &["remux"]),
        step(
            "meta",
            "metadata",
            json!({ "remove_input_on_success": true }),
            &["remux"],
        ),
    ];
    let paired_steps = vec![
        step(
            "danmu",
            "danmaku_factory",
            json!({ "passthrough_inputs": true, "delete_source_xml_on_success": true }),
            &[],
        ),
        step(
            "burn",
            "ass_burnin",
            json!({ "output_extension": "mp4", "delete_source_ass_on_success": true }),
            &["danmu"],
        ),
    ];
    let session_steps = vec![
        step(
            "upload",
            "rclone",
            json!({ "operation": "copy", "destination_root": "gdrive:/rec/{streamer}/%Y-%m" }),
            &[],
        ),
        step("delete", "delete", json!({}), &["upload"]),
    ];

    // 3 video parts + 3 chat files.
    // Stage 1: remux_clean deletes .flv -> produces .mp4; meta deletes .mp4 -> produces _meta.mp4;
    // thumb produces .jpg (both meta and thumb are leaves -> Stage 1 leaf outputs per video = [_meta.mp4, .jpg]).
    // Stage 2: receives ([_meta.mp4, .jpg], [.xml]) pairs -> danmu deletes .xml -> burn produces _burnin.mp4 and deletes .ass.
    // Stage 3: receives Stage 1's live leaf outputs (3 _meta.mp4 + 3 .jpg; .xml was deleted by Stage 2) and the
    // 3 _burnin.mp4 from Stage 2, uploads all 9 and deletes the 6 that Stage 2 did not make.
    let result = simulate(
        [seg_steps, paired_steps, session_steps],
        &sample_session(3),
        &sample_ctx(true),
        None,
    );

    // Stage 1: 6 invocations (3 video + 3 chat); remux runs 3 and skips 3 chats.
    assert_eq!(result.stages[0].invocations, 6);
    assert_eq!(result.stages[0].steps[0].run_count, 3);
    assert_eq!(result.stages[0].steps[0].skip_count, 3);
    assert_eq!(
        result.stages[0].steps[0].skips,
        vec![StepSkipSummary {
            reason: SkipReason::WrongKind,
            detail: Some("chat".to_owned()),
            count: 3,
        }]
    );

    // Stage 2: 3 pairs; danmu & burn each run 3 with 0 skips.
    assert_eq!(result.stages[1].invocations, 3);
    assert_eq!(result.stages[1].steps[0].run_count, 3);
    assert_eq!(result.stages[1].steps[1].run_count, 3);
    assert_eq!(result.stages[1].steps[1].skip_count, 0);

    // Stage 3: Stage 1's surviving leaf outputs and Stage 2's burned videos.
    assert_eq!(result.stages[2].invocations, 1);
    assert_eq!(result.stages[2].steps[0].run_count, 9);
    assert_eq!(
        result.stages[2].steps[0].destination.as_deref(),
        Some("gdrive:/rec/StreamerA/2025-11")
    );
    assert_eq!(result.stages[2].steps[1].run_count, 6);
    assert_eq!(
        result.stages[2].steps[1].skips,
        vec![StepSkipSummary {
            reason: SkipReason::KeptPairedOutput,
            detail: None,
            count: 3,
        }]
    );
    assert_eq!(
        result.kept_local,
        vec![FileBucketSummary {
            kind: FileKind::Video,
            format: "mp4".to_owned(),
            role: Some(VideoRole::Burned),
            copied_to: None,
            count: 3,
        }]
    );
    assert_eq!(
        result.uploaded,
        vec![UploadPreviewSummary {
            kind: DestinationKind::Remote,
            processor: "rclone".to_owned(),
            destination: Some("gdrive:/rec/StreamerA/2025-11".to_owned()),
            count: 9,
        }]
    );
}

#[test]
fn the_session_stage_gets_what_the_paired_stage_made_and_merges_each_part_once() {
    let paired_steps = vec![
        step("danmu", "danmaku_factory", json!({}), &[]),
        step(
            "burn",
            "ass_burnin",
            json!({ "passthrough_inputs": false }),
            &["danmu"],
        ),
    ];
    let session_steps = vec![
        step(
            "merge",
            "merge",
            json!({ "remove_input_on_success": true }),
            &[],
        ),
        step(
            "upload",
            "rclone",
            json!({ "operation": "move", "destination_root": "gdrive:/rec" }),
            &["merge"],
        ),
    ];
    // The third part has no chat, so it reaches the merge as recorded.
    let mut session = sample_session(3);
    session.pairs.truncate(2);
    session.chats.truncate(2);

    let result = simulate(
        [vec![], paired_steps, session_steps],
        &session,
        &sample_ctx(true),
        None,
    );

    assert_eq!(result.stages[1].invocations, 2);
    assert_eq!(result.stages[2].steps[0].run_count, 3);
    // The merged video and its chat file.
    assert_eq!(result.uploaded[0].count, 2);
    let videos = |buckets: &[FileBucketSummary]| -> Vec<(String, usize)> {
        buckets
            .iter()
            .filter(|bucket| bucket.kind == FileKind::Video)
            .map(|bucket| (bucket.format.clone(), bucket.count))
            .collect()
    };
    // The two recordings that were burned were not joined, so they stay.
    assert_eq!(videos(&result.kept_local), [("flv".to_owned(), 2)]);
}

#[test]
fn handles_single_input_merge_copy_move_chaining_execute_after_delete_and_rclone_redaction() {
    // Stage 1: remux (keep .flv) via alias `transcode` -> Stage 3 receives ONLY the 1 .mp4 leaf,
    // NOT both .flv and .mp4, so `merge` accurately skips with `SingleInput`.
    // Then `copy_move (move)` moves it to `/archive` and hands the moved file to `rclone`
    // (with inline credentials redacted), followed by `cleanup` (`delete` alias) and `execute`
    // which still runs with 0 inputs.
    let seg_steps = vec![step("conv", "transcode", json!({ "format": "mp4" }), &[])];
    let session_steps = vec![
        step(
            "merge",
            "merge",
            json!({ "format": "mp4", "passthrough_non_video": false }),
            &[],
        ),
        step(
            "archive",
            "copy_move",
            json!({ "operation": "move", "destination": "/archive/{streamer}" }),
            &["merge"],
        ),
        step(
            "upload",
            "rclone",
            json!({
                "operation": "copy",
                "destination_root": "drive,token=secret123:/rec/{streamer}"
            }),
            &["archive"],
        ),
        step("clean", "cleanup", json!({}), &["upload"]),
        step(
            "notify",
            "execute",
            json!({ "command": "echo done" }),
            &["clean"],
        ),
    ];

    let result = simulate(
        [seg_steps, vec![], session_steps],
        &sample_session(1),
        &sample_ctx(false),
        None,
    );

    let steps = &result.stages[2].steps;
    // 1 video leaf -> merge skips with SingleInput (doesn't double-count kept .flv).
    assert_eq!(steps[0].run_count, 0);
    assert_eq!(steps[0].skip_count, 1);
    assert_eq!(steps[0].skips[0].reason, SkipReason::SingleInput);
    // `copy_move (move)` moves 1 mp4 to `/archive/StreamerA` and chains into `rclone`.
    assert_eq!(steps[1].run_count, 1);
    assert_eq!(steps[2].run_count, 1);
    assert_eq!(
        steps[2].destination.as_deref(),
        Some("drive,…:/rec/StreamerA")
    );
    // `cleanup` alias deletes the external copy; `execute` still runs even with 0 inputs.
    assert_eq!(steps[3].run_count, 1);
    assert_eq!(steps[4].run_count, 1);
    assert!(steps[4].uncertain);
    assert!(result.has_uncertain_steps);
    // Original .flv and .xml stay locally kept; the remuxed .mp4 was moved out of recording dir.
    assert_eq!(
        result.removed_local,
        vec![FileBucketSummary {
            kind: FileKind::Video,
            format: "mp4".to_owned(),
            role: Some(VideoRole::Converted),
            copied_to: Some(DestinationKind::Folder),
            count: 1,
        }]
    );
}

#[test]
fn every_step_hands_on_what_the_shared_cases_say() {
    #[derive(Deserialize)]
    struct Case {
        processor: String,
        config: serde_json::Value,
        received: Vec<FileKind>,
        hands_on: Vec<FileKind>,
        removes: bool,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/step_file_flow.json"
    ))
    .unwrap();
    for case in cases {
        let label = format!("{} {}", case.processor, case.config);
        let mut parts: std::collections::HashMap<FileKind, usize> = Default::default();
        let mut received = |kind: FileKind| {
            let part = parts.entry(kind).or_default();
            *part += 1;
            let (name, ext) = match kind {
                FileKind::Video => ("part", "mp4"),
                FileKind::Audio => ("audio", "m4a"),
                FileKind::Chat => ("part", "xml"),
                FileKind::Subtitle => ("part", "ass"),
                FileKind::Image => ("part", "jpg"),
                FileKind::Archive => ("part", "zip"),
                FileKind::Other => ("part", "txt"),
            };
            PreviewFile::from_path(format!("{name}-{part}.{ext}"))
        };
        let session = PreviewSessionFiles {
            // One run over all files, whatever their kind.
            videos: case.received.iter().map(|&kind| received(kind)).collect(),
            ..Default::default()
        };
        let steps = vec![step("step", &case.processor, case.config, &[])];
        let preview = simulate([vec![], vec![], steps], &session, &sample_ctx(true), None);
        let step = &preview.stages[2].steps[0];
        assert_eq!(step.removes_local, case.removes, "{label}");
        if step.outputs_unknown {
            assert_eq!(case.hands_on.len(), FileKind::ALL.len(), "{label}");
            continue;
        }
        let mut handed_on: Vec<FileKind> = step
            .files
            .handed_on
            .iter()
            .map(|&id| preview.files[id].kind)
            .collect();
        handed_on.sort_unstable();
        handed_on.dedup();
        let mut expected = case.hands_on;
        // An audio part written as `.mp4` counts as a video from then on.
        let is_video = |kind: FileKind| kind == FileKind::Video;
        let videos_received = case.received.iter().filter(|&&kind| is_video(kind)).count();
        let written = step.files.written.iter();
        if written
            .filter(|&&id| is_video(preview.files[id].kind))
            .count()
            > videos_received
        {
            expected.retain(|&kind| kind != FileKind::Audio);
        }
        expected.sort_unstable();
        assert_eq!(handed_on, expected, "{label}");
    }
}

#[test]
fn a_sample_recording_leaves_unknown_formats_and_destinations_open() {
    let segment = vec![
        step("tag", "metadata", json!({}), &[]),
        step("audio", "audio_extract", json!({}), &["tag"]),
    ];
    let session = vec![
        step("merge", "merge", json!({}), &[]),
        step(
            "upload",
            "rclone",
            json!({ "destination_root": "drive,token=secret:/{streamer}/%Y" }),
            &["merge"],
        ),
    ];
    let preview = simulate(
        [segment, vec![], session],
        &PreviewSessionFiles::sample(2, true),
        &PreviewContext::sample(true),
        None,
    );

    let tag = &preview.stages[0].steps[0].files;
    assert_eq!(
        names(&preview, &tag.written),
        ["part-1_meta", "part-2_meta"]
    );
    // Only the audio is handed on, so there is no video to merge.
    let merge = &preview.stages[2].steps[0];
    assert_eq!(merge.run_count, 0);
    assert_eq!(
        names(&preview, &merge.files.received)[0],
        "part-1_meta_audio"
    );
    assert_eq!(
        preview.stages[2].steps[1].destination.as_deref(),
        Some("drive,…:/{streamer}/%Y")
    );
}

#[test]
fn files_made_from_a_part_do_not_share_a_name() {
    let steps = vec![
        step("audio", "audio_extract", json!({ "format": "mp3" }), &[]),
        step("zip", "compression", json!({}), &[]),
    ];
    let preview = simulate(
        [steps, vec![], vec![]],
        &PreviewSessionFiles::sample(1, true),
        &PreviewContext::sample(true),
        None,
    );
    let written = |step: usize| names(&preview, &preview.stages[0].steps[step].files.written);
    assert_eq!(written(0), ["part-1_audio.mp3"]);
    assert_eq!(written(1), ["part-1.zip", "part-1.xml.zip"]);
}

/// What a step of a workflow fails for in reality, and the names it writes
/// when it does not.
#[test]
fn a_step_fails_where_its_job_would() {
    use FailureReason::{AlreadyThere, NoMatchingSubtitle, ReplacesInput, SameName};

    let failure = |stages: [Vec<ResolvedPreviewStep>; 3], stage: usize, step: &str| {
        let preview = simulate(stages, &sample_session(1), &sample_ctx(true), None);
        let step = preview.stages[stage]
            .steps
            .iter()
            .find(|candidate| candidate.id == step)
            .unwrap();
        let written: Vec<String> = names(&preview, &step.files.written)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let failure = step
            .failure
            .clone()
            .map(|failure| (failure.reason, failure.file.unwrap()));
        (failure, written)
    };
    let fails = |reason, file: &str| (Some((reason, file.to_owned())), vec![]);
    let writes = |files: &[&str]| (None, files.iter().map(|&file| file.to_owned()).collect());
    let mp4 = |id: &str, after: &[&str]| step(id, "remux", json!({ "format": "mp4" }), after);
    let burn = |config, after: &[&str]| step("burn", "ass_burnin", config, after);
    let subtitles = || step("subtitles", "danmaku_factory", json!({}), &[]);
    let copy = |id: &str, config: serde_json::Value, after: &[&str]| {
        let mut all = json!({ "destination": "/archive" });
        all.as_object_mut()
            .unwrap()
            .extend(config.as_object().unwrap().clone());
        step(id, "copy_move", all, after)
    };

    // A subtitle is taken from the inputs, or from beside the chat it was made
    // from when the step did not receive it.
    assert_eq!(
        failure([vec![], vec![burn(json!({}), &[])], vec![]], 1, "burn"),
        fails(NoMatchingSubtitle, "part_0.flv")
    );
    assert_eq!(
        failure(
            [
                vec![],
                vec![burn(json!({ "require_ass": false }), &[])],
                vec![]
            ],
            1,
            "burn"
        ),
        writes(&[])
    );
    assert_eq!(
        failure(
            [
                vec![],
                vec![
                    subtitles(),
                    mp4("convert", &["subtitles"]),
                    burn(json!({}), &["convert"])
                ],
                vec![]
            ],
            1,
            "burn"
        ),
        writes(&["part_0_burnin.mp4"])
    );
    // The name of a version made in the same stage leads to no recorded chat.
    let renamed = |config| {
        let tag = step("tag", "metadata", json!({ "title": "x" }), &["convert"]);
        failure(
            [
                vec![],
                vec![
                    subtitles(),
                    mp4("convert", &[]),
                    tag,
                    burn(config, &["subtitles", "tag"]),
                ],
                vec![],
            ],
            1,
            "burn",
        )
    };
    assert_eq!(
        renamed(json!({})),
        fails(NoMatchingSubtitle, "part_0_meta.mp4")
    );

    assert_eq!(
        failure(
            [
                vec![mp4("first", &[]), mp4("again", &["first"])],
                vec![],
                vec![]
            ],
            0,
            "again"
        ),
        writes(&["part_0_remux.mp4"])
    );
    let mut kept = mp4("first", &[]);
    kept.pass_to_next_stage = true;
    assert_eq!(
        failure(
            [
                vec![
                    step("hold", "execute", json!({ "command": "x" }), &[]),
                    kept
                ],
                vec![],
                vec![mp4("again", &[])]
            ],
            2,
            "again"
        ),
        fails(ReplacesInput, "part_0.mp4")
    );

    let picture = |after: &[&str]| step("picture", "thumbnail", json!({}), after);
    let both = |last| {
        [
            vec![],
            vec![],
            vec![copy("copy", json!({}), &[]), mp4("convert", &[]), last],
        ]
    };
    assert_eq!(
        failure(
            both(copy(
                "both",
                json!({ "destination": "/other" }),
                &["copy", "convert"]
            )),
            2,
            "both"
        ),
        fails(SameName, "part_0.xml")
    );
    assert_eq!(
        failure(both(picture(&["convert"])), 2, "picture"),
        writes(&["part_0.jpg"])
    );

    let twice = |config| {
        let stages = [
            vec![copy("first", json!({}), &[])],
            vec![],
            vec![copy("again", config, &[])],
        ];
        failure(stages, 2, "again").0
    };
    assert_eq!(
        twice(json!({})),
        Some((AlreadyThere, "part_0.flv".to_owned()))
    );
    assert_eq!(twice(json!({ "exclude_patterns": ["part_"] })), None);
}

#[test]
fn files_are_traced_from_the_step_that_made_them_to_the_one_that_removed_them() {
    let segment = vec![step(
        "remux",
        "remux",
        json!({ "remove_input_on_success": true }),
        &[],
    )];
    let session = vec![
        step(
            "merge",
            "merge",
            json!({ "remove_input_on_success": true }),
            &[],
        ),
        step(
            "move",
            "copy_move",
            json!({ "operation": "move", "destination": "/archive" }),
            &["merge"],
        ),
    ];
    let preview = simulate(
        [segment, vec![], session],
        &sample_session(2),
        &sample_ctx(true),
        None,
    );

    let by = |stage, step_id: &str| {
        Some(StepRef {
            stage,
            step_id: step_id.to_owned(),
        })
    };
    let file = |name: &str, elsewhere: bool| {
        preview
            .files
            .iter()
            .find(|file| file.name == name && file.elsewhere == elsewhere)
            .unwrap()
    };
    let recorded = file("part_0.flv", false);
    assert_eq!(recorded.role, Some(VideoRole::Original));
    assert_eq!(recorded.made_by, None);
    assert_eq!(recorded.removed_by, by(Stage::Segment, "remux"));
    let converted = file("part_1.mp4", false);
    assert_eq!(converted.role, Some(VideoRole::Converted));
    assert_eq!(converted.made_by, by(Stage::Segment, "remux"));
    assert_eq!(converted.removed_by, by(Stage::Session, "merge"));
    let merged = file("part_0_merged.mp4", false);
    assert_eq!(merged.role, Some(VideoRole::Merged));
    assert_eq!(merged.removed_by, by(Stage::Session, "move"));
    assert_eq!(merged.copied_to, Some(DestinationKind::Folder));
    let moved = file("part_0_merged.mp4", true);
    assert_eq!(moved.role, Some(VideoRole::Merged));
    assert_eq!(moved.removed_by, None);
    assert_eq!(moved.copy_of.map(|id| &preview.files[id]), Some(merged));
    // The merge is a step on the way, so the next stage would get the copy.
    assert_eq!(
        names(&preview, &preview.stages[2].handed_on),
        ["part_0_merged.mp4", "part_0_merged.xml"]
    );
}

#[test]
fn a_merge_joins_the_chat_of_its_parts() {
    let merged = |config: serde_json::Value| {
        let preview = simulate(
            [vec![], vec![], vec![step("merge", "merge", config, &[])]],
            &sample_session(2),
            &sample_ctx(true),
            None,
        );
        let files = &preview.stages[2].steps[0].files;
        [&files.written, &files.handed_on, &files.removed].map(|ids| names(&preview, ids).join(" "))
    };
    assert_eq!(
        merged(json!({ "delete_source_xml_on_success": true })),
        [
            "part_0_merged.flv part_0_merged.xml",
            "part_0_merged.flv part_0_merged.xml",
            "part_0.xml part_1.xml",
        ]
    );
    // The chat file is made even when only the video is handed on.
    assert_eq!(
        merged(json!({ "passthrough_non_video": false, "remove_input_on_success": true })),
        [
            "part_0_merged.flv part_0_merged.xml",
            "part_0_merged.flv",
            "part_0.flv part_1.flv",
        ]
    );
    assert_eq!(
        merged(json!({ "merge_chat": false, "delete_source_xml_on_success": true })),
        [
            "part_0_merged.flv",
            "part_0_merged.flv part_0.xml part_1.xml",
            ""
        ]
    );
}

#[test]
fn a_failed_step_stops_only_the_steps_after_it() {
    let segment = vec![
        step("remux", "remux", json!({}), &[]),
        step("clean", "delete", json!({}), &["remux"]),
        step("thumb", "thumbnail", json!({}), &[]),
    ];
    let session = vec![step("merge", "merge", json!({}), &[])];
    let preview = simulate(
        [segment, vec![], session],
        &sample_session(2),
        &sample_ctx(true),
        Some((Stage::Segment, "remux")),
    );

    let [remux, clean, thumb] = ["remux", "clean", "thumb"].map(|id| {
        preview.stages[0]
            .steps
            .iter()
            .find(|step| step.id == id)
            .unwrap()
    });
    assert_eq!(remux.failure, Some(StepFailure::assumed()));
    assert!(!remux.stopped);
    // The chat files still pass through: there was nothing to convert.
    assert_eq!(remux.skip_count, 2);
    assert!(clean.stopped);
    assert_eq!(
        names(&preview, &clean.files.removed),
        ["part_0.xml", "part_1.xml"]
    );
    assert_eq!(thumb.run_count, 2);
    // The recordings are still there, so the next stage goes back to them.
    let merge = &preview.stages[2].steps[0];
    assert_eq!(
        names(&preview, &merge.files.received),
        ["part_0.flv", "part_1.flv"]
    );
}

#[test]
fn after_a_failure_the_next_stage_uses_what_is_left_of_a_removed_recording() {
    let segment = vec![
        step(
            "remux",
            "remux",
            json!({ "remove_input_on_success": true }),
            &[],
        ),
        step("thumb", "thumbnail", json!({}), &["remux"]),
    ];
    let session = vec![step("merge", "merge", json!({}), &[])];
    let preview = simulate(
        [segment, vec![], session],
        &sample_session(2),
        &sample_ctx(false),
        Some((Stage::Segment, "thumb")),
    );
    let received = names(&preview, &preview.stages[2].steps[0].files.received);
    assert!(
        received.starts_with(&["part_0.mp4", "part_1.mp4"]),
        "{received:?}"
    );
}

/// The session stage uses the files of a part whose workflow failed, but does
/// not remove them.
#[test]
fn the_session_stage_removes_nothing_of_a_part_whose_workflow_failed() {
    let after_failure = |failing: Stage, optional: bool, session: ResolvedPreviewStep| {
        let fails = || ResolvedPreviewStep {
            continue_on_failure: optional,
            ..step("remux", "remux", json!({}), &[])
        };
        let stages = match failing {
            Stage::Segment => [vec![fails()], vec![], vec![session]],
            _ => [vec![], vec![fails()], vec![session]],
        };
        simulate(
            stages,
            &sample_session(1),
            &sample_ctx(true),
            Some((failing, "remux")),
        )
    };
    let removed = |preview: &PipelinePreview| -> usize {
        preview.removed_local.iter().map(|files| files.count).sum()
    };
    let delete = || step("clean", "delete", json!({}), &[]);

    for stage in [Stage::Segment, Stage::Paired] {
        let preview = after_failure(stage, false, delete());
        assert_eq!(removed(&preview), 0, "{stage:?}");
        let clean = &preview.stages[2].steps[0];
        assert_eq!(clean.files.received.len(), 2, "{stage:?}");
        assert!(
            clean
                .files
                .skipped
                .iter()
                .all(|file| file.reason == SkipReason::KeptFailedSegment),
            "{stage:?}"
        );
        // A step the workflow can do without does not make it fail.
        assert_eq!(removed(&after_failure(stage, true, delete())), 2);
    }

    // A move leaves the files in their folder, and an upload sends them.
    let moved = after_failure(
        Stage::Segment,
        false,
        step(
            "move",
            "copy_move",
            json!({ "operation": "move", "destination": "/archive" }),
            &[],
        ),
    );
    assert_eq!((removed(&moved), moved.uploaded.len()), (0, 0));
    assert_eq!(
        names(&moved, &moved.stages[2].steps[0].files.handed_on),
        ["part_0.flv", "part_0.xml"]
    );
    let uploaded = after_failure(
        Stage::Segment,
        false,
        step(
            "upload",
            "rclone",
            json!({ "operation": "move", "destination_root": "gdrive:/rec" }),
            &[],
        ),
    );
    assert_eq!((removed(&uploaded), uploaded.uploaded[0].count), (0, 2));
}

#[test]
fn an_optional_step_that_fails_hands_on_its_inputs_only_in_place_of_a_new_version() {
    let removed_after_failure = |failing: ResolvedPreviewStep| {
        let id = failing.id.clone();
        let steps = vec![
            ResolvedPreviewStep {
                continue_on_failure: true,
                ..failing
            },
            step("clean", "delete", json!({}), &[&id]),
        ];
        let preview = simulate(
            [vec![], vec![], steps],
            &sample_session(1),
            &sample_ctx(true),
            Some((Stage::Session, &id)),
        );
        assert!(!preview.stages[2].steps[1].stopped);
        preview.stages[2].steps[1].files.removed.len()
    };
    assert_eq!(
        removed_after_failure(step("remux", "remux", json!({}), &[])),
        2
    );
    assert_eq!(
        removed_after_failure(step(
            "upload",
            "rclone",
            json!({ "destination_root": "gdrive:/rec" }),
            &[]
        )),
        0
    );
}

#[test]
fn a_folder_counts_what_is_left_in_it() {
    let copied_then = |next: ResolvedPreviewStep| {
        let steps = vec![
            step("copy", "copy_move", json!({ "destination": "/usb" }), &[]),
            next,
        ];
        simulate(
            [vec![], vec![], steps],
            &PreviewSessionFiles::sample(2, false),
            &PreviewContext::sample(false),
            None,
        )
        .uploaded
        .into_iter()
        .map(|place| (place.kind, place.processor, place.count))
        .collect::<Vec<_>>()
    };

    assert_eq!(
        copied_then(step("clean", "delete", json!({}), &["copy"])),
        []
    );
    // It converts the copies, next to them.
    assert_eq!(
        copied_then(step("remux", "remux", json!({}), &["copy"])),
        [(DestinationKind::Folder, "copy_move".to_owned(), 4)]
    );
    assert_eq!(
        copied_then(step(
            "links",
            "strm",
            json!({ "destination": "/library" }),
            &[]
        )),
        [
            (DestinationKind::Folder, "copy_move".to_owned(), 2),
            (DestinationKind::Links, "strm".to_owned(), 2),
        ]
    );
}

#[test]
fn the_session_stage_starts_when_the_first_stage_left_a_video() {
    let session_receives = |segment, paired| {
        let preview = simulate(
            [
                segment,
                paired,
                vec![step(
                    "store",
                    "rclone",
                    json!({ "destination_root": "/rec" }),
                    &[],
                )],
            ],
            &sample_session(1),
            &sample_ctx(true),
            None,
        );
        names(&preview, &preview.stages[2].steps[0].files.received)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };

    // Burning the chat in replaces the video, which is still one to go on with.
    let burn = || {
        vec![
            step("ass", "danmaku_factory", json!({}), &[]),
            step(
                "burn",
                "ass_burnin",
                json!({ "delete_source_videos_on_success": true }),
                &["ass"],
            ),
        ]
    };
    assert_eq!(
        session_receives(vec![], burn()),
        ["part_0_burnin.flv", "part_0.xml", "part_0.ass"]
    );
    // Moved away while recording, the video is not there for any later stage.
    let move_videos = step(
        "move",
        "rclone",
        json!({ "destination_root": "/rec", "operation": "move" }),
        &[],
    );
    assert!(session_receives(vec![move_videos], burn()).is_empty());
}

#[test]
fn the_next_stage_receives_marked_steps_files_but_no_copy_of_a_file_it_gets_anyway() {
    let mut remux = step("remux", "remux", json!({ "format": "mp4" }), &[]);
    remux.pass_to_next_stage = true;
    let preview = simulate(
        [
            vec![remux, step("thumbnail", "thumbnail", json!({}), &["remux"])],
            vec![step(
                "copy",
                "copy_move",
                json!({ "operation": "copy", "destination": "/there" }),
                &[],
            )],
            vec![step("log", "execute", json!({ "command": "true" }), &[])],
        ],
        &sample_session(1),
        &sample_ctx(true),
        None,
    );
    assert_eq!(
        names(&preview, &preview.stages[2].steps[0].files.received),
        ["part_0.mp4", "part_0.jpg", "part_0.xml"]
    );
}
