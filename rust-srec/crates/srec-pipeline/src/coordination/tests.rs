use super::*;
use srec_core::domain::processor::SegmentWorkflow;

#[test]
fn live_and_recovered_artifacts_share_reservation_and_failed_fallback_behavior() {
    for recovered in [false, true] {
        for source in [SourceType::Video, SourceType::Danmu] {
            let mut session =
                SessionPipelineState::new("session".to_owned(), "streamer".to_owned());
            session.segment_pipeline = Some(DagPipelineDefinition::new(
                "segment",
                vec![srec_sqlite::models::DagStep::new(
                    "root",
                    srec_sqlite::models::PipelineStep::inline("remux", serde_json::json!({})),
                )],
            ));
            let deliver = |session: &mut SessionPipelineState, path: &str| {
                if recovered {
                    session.recover_source_artifact(source, 3, PathBuf::from(path))
                } else {
                    session.on_source_artifact(source, 3, PathBuf::from(path))
                }
            };
            let commands = deliver(&mut session, "first.flv");
            assert!(
                matches!(&commands[..], [PipelineCommand::CreateSegmentDag { segment_index: 3, input_path, .. }] if input_path == &PathBuf::from("first.flv"))
            );
            assert!(session.pending_segment_starts.contains(&(source, 3)));
            assert!(deliver(&mut session, "first.flv").is_empty());
            session.on_segment_dag_started(source, 3);
            session.on_segment_dag_failed(source, 3, Vec::new());
            assert!(deliver(&mut session, "second.flv").is_empty());
            let lane = session.segment_mut(3).artifact_mut(source);
            assert!(lane.dag_failed && lane.final_outputs_are_fallback);
            assert_eq!(
                lane.source_inputs,
                vec![PathBuf::from("first.flv"), PathBuf::from("second.flv")]
            );
            assert_eq!(lane.final_outputs, lane.source_inputs);
        }
    }
}
use srec_sqlite::models::job::{DagStep, PipelineStep};

fn empty_session_pipeline() -> DagPipelineDefinition {
    DagPipelineDefinition::new("session-complete", vec![])
}

fn non_empty_pipeline(name: &str) -> DagPipelineDefinition {
    DagPipelineDefinition::new(name, vec![DagStep::new("A", PipelineStep::preset("remux"))])
}

fn configure_event(
    session_id: &str,
    streamer_id: &str,
    danmu_enabled: bool,
    segment_pipeline: Option<DagPipelineDefinition>,
    paired_segment_pipeline: Option<DagPipelineDefinition>,
    session_complete_pipeline: Option<DagPipelineDefinition>,
) -> PipelineCoordinationEvent {
    PipelineCoordinationEvent::ConfigureSession {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        danmu_enabled,
        segment_pipeline,
        paired_segment_pipeline,
        session_complete_pipeline,
    }
}

fn end_event(session_id: &str, streamer_id: &str) -> PipelineCoordinationEvent {
    PipelineCoordinationEvent::SessionEnded {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        should_run_session_complete: true,
    }
}

fn persisted_event(session_id: &str) -> PipelineCoordinationEvent {
    PipelineCoordinationEvent::SessionEndPersisted {
        session_id: session_id.to_string(),
    }
}

/// Session-complete fires once, on whichever of the video artifact, the danmu stop and the
/// end persistence comes last, in either order of danmu stop and video artifact.
#[test]
fn pipeline_coordinator_waits_for_video_and_danmu_stop_in_either_order() {
    let session_id = "session1";
    let streamer_id = "streamer1";
    let danmu_started = || PipelineCoordinationEvent::DanmuCollectionStarted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
    };
    let danmu_segment = || PipelineCoordinationEvent::DanmuSegmentCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        path: PathBuf::from("/seg0.xml"),
    };
    let danmu_stopped = || PipelineCoordinationEvent::DanmuCollectionStopped {
        session_id: session_id.to_string(),
    };
    let video_segment = || PipelineCoordinationEvent::VideoSegmentCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        path: PathBuf::from("/seg0.flv"),
    };

    let orderings = [
        (
            "danmu stops before the video artifact",
            vec![
                danmu_started(),
                danmu_segment(),
                danmu_stopped(),
                end_event(session_id, streamer_id),
                persisted_event(session_id),
                video_segment(),
            ],
            1,
        ),
        (
            "danmu stops after the video artifact",
            vec![
                danmu_started(),
                video_segment(),
                end_event(session_id, streamer_id),
                persisted_event(session_id),
                danmu_stopped(),
            ],
            0,
        ),
    ];
    for (case, events, danmu_outputs) in orderings {
        let coord = PipelineCoordinator::new();
        assert!(
            coord
                .apply_event(configure_event(
                    session_id,
                    streamer_id,
                    true,
                    None,
                    None,
                    Some(empty_session_pipeline()),
                ))
                .is_empty(),
            "{case}"
        );
        let (last, earlier) = events.split_last().unwrap();
        for event in earlier {
            assert!(coord.apply_event(event.clone()).is_empty(), "{case}");
        }
        match coord.apply_event(last.clone()).as_slice() {
            [PipelineCommand::CreateSessionCompleteDag { outputs, .. }] => {
                assert_eq!(outputs.video_outputs.len(), 1, "{case}");
                assert_eq!(outputs.danmu_outputs.len(), danmu_outputs, "{case}");
            }
            other => panic!("{case}: unexpected commands: {other:?}"),
        }
    }
}

#[test]
fn a_receipt_before_the_last_video_releases_paths_only_after_finalization() {
    let coord = PipelineCoordinator::new();
    let (id, streamer) = ("session", "streamer");
    coord.apply_event(configure_event(id, streamer, false, None, None, None));
    coord.apply_event(end_event(id, streamer));
    coord.apply_event(persisted_event(id));
    assert!(coord.prepare_session_settlement(id));
    coord.on_dispatch_recorded(id);

    let video = PipelineCoordinationEvent::VideoSegmentCompleted {
        session_id: id.into(),
        streamer_id: streamer.into(),
        segment_index: 0,
        path: "/seg0.flv".into(),
    };
    for event in [video.clone(), video] {
        assert!(coord.apply_event(event).is_empty());
        let state = coord.inner.lock();
        let session = &state.sessions[id];
        assert!(session.session_complete_settled);
        assert_eq!(session.segments[&0].video.final_outputs.capacity(), 0);
    }
    assert!(!coord.prepare_session_settlement(id));
}

#[test]
fn pipeline_coordinator_session_complete_is_exactly_once() {
    let coord = PipelineCoordinator::new();
    let session_id = "session1";
    let streamer_id = "streamer1";

    coord.apply_event(configure_event(
        session_id,
        streamer_id,
        false,
        None,
        None,
        Some(empty_session_pipeline()),
    ));
    coord.apply_event(PipelineCoordinationEvent::VideoSegmentCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        path: PathBuf::from("/seg0.flv"),
    });
    coord.apply_event(end_event(session_id, streamer_id));
    let commands = coord.apply_event(persisted_event(session_id));
    assert_eq!(commands.len(), 1);

    assert!(coord.apply_event(persisted_event(session_id)).is_empty());
    assert!(
        coord
            .apply_event(PipelineCoordinationEvent::VideoSegmentCompleted {
                session_id: session_id.to_string(),
                streamer_id: streamer_id.to_string(),
                segment_index: 0,
                path: PathBuf::from("/seg0.flv"),
            })
            .is_empty()
    );
}

#[test]
fn session_complete_acknowledges_only_after_dag_creation() {
    let coord = PipelineCoordinator::new();
    let session_id = "session1";
    let streamer_id = "streamer1";

    coord.apply_event(configure_event(
        session_id,
        streamer_id,
        false,
        None,
        None,
        Some(non_empty_pipeline("session-complete")),
    ));
    coord.apply_event(PipelineCoordinationEvent::VideoSegmentCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        path: PathBuf::from("/seg0.flv"),
    });
    coord.apply_event(end_event(session_id, streamer_id));
    assert!(matches!(
        coord.apply_event(persisted_event(session_id)).as_slice(),
        [PipelineCommand::CreateSessionCompleteDag { .. }]
    ));

    coord.apply_event(
        PipelineCoordinationEvent::SessionCompleteDagCreationFailed {
            session_id: session_id.to_string(),
        },
    );
    assert!(!coord.prepare_session_settlement(session_id));
    assert!(matches!(
        coord.apply_event(persisted_event(session_id)).as_slice(),
        [PipelineCommand::CreateSessionCompleteDag { outputs, .. }]
            if outputs.video_outputs[0].path == Path::new("/seg0.flv")
    ));

    coord.apply_event(PipelineCoordinationEvent::SessionCompleteDagStarted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
    });
    assert!(coord.apply_event(persisted_event(session_id)).is_empty());
    // A failed receipt write must leave the inputs and the write retryable.
    assert!(coord.prepare_session_settlement(session_id));
    assert!(coord.prepare_session_settlement(session_id));
    assert_eq!(
        coord.inner.lock().sessions[session_id].segments[&0]
            .video
            .final_outputs,
        [PathBuf::from("/seg0.flv")]
    );
    coord.on_dispatch_recorded(session_id);
    assert!(!coord.prepare_session_settlement(session_id));
}

#[test]
fn recovered_failed_segment_uses_artifact_without_recreating_dag() {
    let coord = PipelineCoordinator::new();
    let session_id = "session1";
    let streamer_id = "streamer1";
    coord.apply_event(configure_event(
        session_id,
        streamer_id,
        false,
        Some(non_empty_pipeline("segment")),
        None,
        Some(non_empty_pipeline("session-complete")),
    ));
    coord.apply_event(PipelineCoordinationEvent::RecoverSegmentDagFailed {
        session_id: session_id.to_string(),
        segment_index: 0,
        source: SourceType::Video,
        outputs: Vec::new(),
    });

    assert!(
        coord
            .apply_event(PipelineCoordinationEvent::RecoverSourceArtifact {
                session_id: session_id.to_string(),
                streamer_id: streamer_id.to_string(),
                segment_index: 0,
                source: SourceType::Video,
                path: PathBuf::from("/seg0.flv"),
            })
            .is_empty()
    );
    coord.apply_event(end_event(session_id, streamer_id));
    assert!(matches!(
        coord
            .apply_event(persisted_event(session_id))
            .as_slice(),
        [PipelineCommand::CreateSessionCompleteDag { outputs, .. }]
            if outputs.video_outputs.len() == 1
                && outputs.video_outputs[0].path.as_path() == Path::new("/seg0.flv")
    ));
}

/// The session-complete DAG may remove the files of a segment, so nothing that
/// can still fail may be left, whatever the chat setting is by then.
#[test]
fn session_complete_waits_for_every_kind_of_outstanding_dag() {
    type Change = fn(&mut SessionPipelineState);
    let outstanding: [(&str, Change, Change); 5] = [
        (
            "video running",
            |session| session.pending_video_dags = 1,
            |session| session.pending_video_dags = 0,
        ),
        (
            "danmu running",
            |session| session.pending_danmu_dags = 1,
            |session| session.pending_danmu_dags = 0,
        ),
        (
            "segment commanded",
            |session| {
                session
                    .pending_segment_starts
                    .insert((SourceType::Danmu, 0));
            },
            |session| session.pending_segment_starts.clear(),
        ),
        (
            "paired commanded",
            |session| {
                session.pending_paired_starts.insert(0);
            },
            |session| session.pending_paired_starts.clear(),
        ),
        (
            "paired running",
            |session| {
                session.running_paired_dags.insert(0);
            },
            |session| session.running_paired_dags.clear(),
        ),
    ];
    for danmu_expected in [false, true] {
        for (kind, start, finish) in outstanding {
            let mut session =
                SessionPipelineState::new("session".to_owned(), "streamer".to_owned());
            session.session_complete_pipeline = Some(empty_session_pipeline());
            session.on_source_artifact(SourceType::Video, 0, PathBuf::from("/seg0.flv"));
            session.danmu_expected = danmu_expected;
            session.danmu_observed = true;
            session.danmu_complete = true;
            session.video_complete = true;
            session.session_end_observed = true;
            session.session_end_persisted = true;

            start(&mut session);
            assert!(session.try_finalize().is_empty(), "{kind}");
            finish(&mut session);
            assert_eq!(session.try_finalize().len(), 1, "{kind}");
        }
    }
}

#[test]
fn pipeline_coordinator_failed_segment_dag_drains() {
    let coord = PipelineCoordinator::new();
    let session_id = "session1";
    let streamer_id = "streamer1";

    coord.apply_event(configure_event(
        session_id,
        streamer_id,
        false,
        Some(non_empty_pipeline("segment")),
        None,
        Some(empty_session_pipeline()),
    ));
    let commands = coord.apply_event(PipelineCoordinationEvent::VideoSegmentCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        path: PathBuf::from("/seg0.flv"),
    });
    assert!(matches!(
        commands.as_slice(),
        [PipelineCommand::CreateSegmentDag { .. }]
    ));
    coord.apply_event(PipelineCoordinationEvent::SegmentDagStarted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        source: SourceType::Video,
    });
    coord.apply_event(PipelineCoordinationEvent::SessionEnded {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        should_run_session_complete: true,
    });
    coord.apply_event(persisted_event(session_id));

    let commands = coord.apply_event(PipelineCoordinationEvent::SegmentDagFailed {
        session_id: session_id.to_string(),
        segment_index: 0,
        source: SourceType::Video,
        outputs: Vec::new(),
    });

    let [PipelineCommand::CreateSessionCompleteDag { outputs, .. }] = commands.as_slice() else {
        panic!("expected only the session-complete command: {commands:?}")
    };
    assert_eq!(
        outputs.failed_segments,
        [FailedSegment {
            segment_index: 0,
            workflows: vec![SegmentWorkflow::Video],
        }]
    );
}

#[test]
fn pipeline_coordinator_failed_segment_dag_can_be_retried_before_finalization() {
    let coord = PipelineCoordinator::new();
    let session_id = "session1";
    let streamer_id = "streamer1";

    coord.apply_event(configure_event(
        session_id,
        streamer_id,
        false,
        Some(non_empty_pipeline("segment")),
        None,
        Some(empty_session_pipeline()),
    ));
    let commands = coord.apply_event(PipelineCoordinationEvent::VideoSegmentCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        path: PathBuf::from("/seg0.flv"),
    });
    assert!(matches!(
        commands.as_slice(),
        [PipelineCommand::CreateSegmentDag { .. }]
    ));
    coord.apply_event(PipelineCoordinationEvent::SegmentDagStarted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        source: SourceType::Video,
    });

    assert!(
        coord
            .apply_event(PipelineCoordinationEvent::SegmentDagFailed {
                session_id: session_id.to_string(),
                segment_index: 0,
                source: SourceType::Video,
                outputs: Vec::new(),
            })
            .is_empty()
    );

    coord.apply_event(PipelineCoordinationEvent::SegmentDagStarted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        source: SourceType::Video,
    });
    coord.apply_event(PipelineCoordinationEvent::SessionEnded {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        should_run_session_complete: true,
    });
    assert!(
        coord.apply_event(persisted_event(session_id)).is_empty(),
        "retried segment DAG is in flight, so fallback output must not finalize the session"
    );

    let commands = coord.apply_event(PipelineCoordinationEvent::SegmentDagCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        source: SourceType::Video,
        outputs: vec![PathBuf::from("/seg0.mp4")],
    });

    match commands.as_slice() {
        [PipelineCommand::CreateSessionCompleteDag { outputs, .. }] => {
            assert_eq!(
                outputs.get_sorted_video_outputs(),
                [PathBuf::from("/seg0.mp4")]
            );
            assert_eq!(outputs.failed_segments, []);
        }
        other => panic!("unexpected commands: {other:?}"),
    }
}

#[test]
fn pipeline_coordinator_paired_pipeline_waits_for_same_index() {
    let (id, streamer) = ("session1", "streamer1");
    let danmu = |segment_index| PipelineCoordinationEvent::DanmuSegmentCompleted {
        session_id: id.into(),
        streamer_id: streamer.into(),
        segment_index,
        path: PathBuf::from(format!("/seg{segment_index}.xml")),
    };

    for late in [false, true] {
        let coord = PipelineCoordinator::new();
        coord.apply_event(configure_event(
            id,
            streamer,
            true,
            None,
            Some(non_empty_pipeline("paired")),
            None,
        ));
        let video = PipelineCoordinationEvent::VideoSegmentCompleted {
            session_id: id.into(),
            streamer_id: streamer.into(),
            segment_index: 0,
            path: "/seg0.flv".into(),
        };
        assert!(coord.apply_event(video).is_empty());
        assert!(coord.apply_event(danmu(1)).is_empty());

        if late {
            coord.apply_event(PipelineCoordinationEvent::DanmuCollectionStopped {
                session_id: id.into(),
            });
            coord.apply_event(end_event(id, streamer));
            coord.apply_event(persisted_event(id));
            coord.on_dispatch_recorded(id);
        }

        assert!(matches!(
            coord.apply_event(danmu(0)).as_slice(),
            [PipelineCommand::CreatePairedSegmentDag { outputs, .. }]
                if outputs.video_outputs == [PathBuf::from("/seg0.flv")]
                    && outputs.danmu_outputs == [PathBuf::from("/seg0.xml")]
        ));
    }
}

/// When the last segment's video DAG completes after the session has
/// already ended and persisted, `try_trigger_paired` emits a paired
/// command and `try_finalize` runs in the same reducer call. The
/// session-complete DAG must not fire alongside the paired DAG.
/// `pending_paired_starts` is the gate: it holds the segment index
/// from the moment `try_trigger_paired` emits until
/// `on_paired_dag_started` removes it.
#[test]
fn pipeline_coordinator_session_complete_waits_for_just_triggered_paired() {
    let coord = PipelineCoordinator::new();
    let session_id = "session1";
    let streamer_id = "streamer1";

    coord.apply_event(configure_event(
        session_id,
        streamer_id,
        true,
        Some(non_empty_pipeline("segment")),
        Some(non_empty_pipeline("paired")),
        Some(empty_session_pipeline()),
    ));
    coord.apply_event(PipelineCoordinationEvent::DanmuCollectionStarted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
    });

    // Source artifacts kick off per-segment DAGs.
    let commands = coord.apply_event(PipelineCoordinationEvent::VideoSegmentCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        path: PathBuf::from("/seg0.flv"),
    });
    assert!(matches!(
        commands.as_slice(),
        [PipelineCommand::CreateSegmentDag { .. }]
    ));
    let commands = coord.apply_event(PipelineCoordinationEvent::DanmuSegmentCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        path: PathBuf::from("/seg0.xml"),
    });
    assert!(matches!(
        commands.as_slice(),
        [PipelineCommand::CreateSegmentDag { .. }]
    ));

    // Both per-segment DAGs are in flight.
    coord.apply_event(PipelineCoordinationEvent::SegmentDagStarted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        source: SourceType::Video,
    });
    coord.apply_event(PipelineCoordinationEvent::SegmentDagStarted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        source: SourceType::Danmu,
    });

    // Session wraps up while the per-segment DAGs are still running.
    assert!(
        coord
            .apply_event(PipelineCoordinationEvent::DanmuCollectionStopped {
                session_id: session_id.to_string(),
            })
            .is_empty()
    );
    assert!(
        coord
            .apply_event(end_event(session_id, streamer_id))
            .is_empty()
    );
    assert!(coord.apply_event(persisted_event(session_id)).is_empty());

    // Danmu DAG drains first. Video is still in flight, so neither
    // a paired command nor session-complete can fire.
    let commands = coord.apply_event(PipelineCoordinationEvent::SegmentDagCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        source: SourceType::Danmu,
        outputs: vec![PathBuf::from("/seg0.xml")],
    });
    assert!(
        commands.is_empty(),
        "danmu drain alone must not trigger paired or session-complete: {commands:?}"
    );

    // Video DAG drains. `try_trigger_paired` emits the paired
    // command; `try_finalize` runs in the same call but must NOT
    // emit session-complete because `pending_paired_starts` now
    // holds segment 0.
    let commands = coord.apply_event(PipelineCoordinationEvent::SegmentDagCompleted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
        source: SourceType::Video,
        outputs: vec![PathBuf::from("/seg0.mp4")],
    });
    match commands.as_slice() {
        [PipelineCommand::CreatePairedSegmentDag { outputs, .. }] => {
            assert_eq!(outputs.segment_index, 0);
        }
        other => {
            panic!("expected only the paired command; session-complete must wait: {other:?}")
        }
    }

    // `PairedDagStarted` clears `pending_paired_starts`, but
    // the DAG now counts as running, so session-complete still
    // waits.
    coord.apply_event(PipelineCoordinationEvent::PairedDagStarted {
        session_id: session_id.to_string(),
        streamer_id: streamer_id.to_string(),
        segment_index: 0,
    });

    // Paired DAG finishes -> all gates clear -> session-complete fires.
    let commands = coord.apply_event(PipelineCoordinationEvent::PairedDagCompleted {
        session_id: session_id.to_string(),
        segment_index: 0,
        outputs: vec![PathBuf::from("/seg0_burnin.mp4")],
    });
    let [PipelineCommand::CreateSessionCompleteDag { outputs, .. }] = commands.as_slice() else {
        panic!("expected only the session-complete command: {commands:?}")
    };
    let segments = outputs.manifest_segments();
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].video, ["/seg0.mp4"]);
    assert_eq!(segments[0].danmu, ["/seg0.xml"]);
    assert_eq!(segments[0].paired, ["/seg0_burnin.mp4"]);

    coord.apply_event(PipelineCoordinationEvent::SessionCompleteDagStarted {
        session_id: session_id.into(),
        streamer_id: streamer_id.into(),
    });
    coord.on_dispatch_recorded(session_id);
    let mut state = coord.inner.lock();
    let session = state.sessions.get_mut(session_id).unwrap();
    let sources = [
        (SourceType::Video, "/seg0.flv"),
        (SourceType::Danmu, "/seg0.xml"),
    ];
    for (source, path) in sources {
        assert!(
            session
                .on_source_artifact(source, 0, path.into())
                .is_empty()
        );
        let lane = session.segment_mut(0).artifact_mut(source);
        assert_eq!(lane.source_inputs.capacity(), 0);
        assert_eq!(lane.final_outputs.capacity(), 0);
    }
    let paired = &session.segments[&0].paired_outputs;
    assert!(paired.as_ref().is_none_or(|paths| paths.capacity() == 0));

    // Replayed DAG outcomes must not publish the same pair again.
    for (source, path) in sources {
        assert!(
            session
                .on_segment_dag_completed(source, 0, vec![path.into()])
                .is_empty()
        );
    }
    assert!(matches!(
        session
            .on_source_artifact(SourceType::Video, 1, "/seg1.flv".into())
            .as_slice(),
        [PipelineCommand::CreateSegmentDag {
            segment_index: 1,
            ..
        }]
    ));
}

/// Retrying a paired DAG makes one segment finish twice, and the retry is not
/// announced as a start.
#[test]
fn a_paired_dag_that_finishes_twice_does_not_end_the_wait_for_another() {
    let coord = PipelineCoordinator::new();
    let (session_id, streamer_id) = ("session1", "streamer1");
    coord.apply_event(configure_event(
        session_id,
        streamer_id,
        false,
        None,
        Some(non_empty_pipeline("paired")),
        Some(empty_session_pipeline()),
    ));
    for segment_index in [0, 1, 2] {
        coord.apply_event(PipelineCoordinationEvent::VideoSegmentCompleted {
            session_id: session_id.to_string(),
            streamer_id: streamer_id.to_string(),
            segment_index,
            path: PathBuf::from(format!("/seg{segment_index}.mp4")),
        });
        coord.apply_event(PipelineCoordinationEvent::PairedDagStarted {
            session_id: session_id.to_string(),
            streamer_id: streamer_id.to_string(),
            segment_index,
        });
    }
    coord.apply_event(end_event(session_id, streamer_id));
    coord.apply_event(persisted_event(session_id));

    let failed = |segment_index| PipelineCoordinationEvent::PairedDagFailed {
        session_id: session_id.to_string(),
        segment_index,
        outputs: Vec::new(),
    };
    let completed = |segment_index| PipelineCoordinationEvent::PairedDagCompleted {
        session_id: session_id.to_string(),
        segment_index,
        outputs: vec![PathBuf::from(format!("/seg{segment_index}_burnin.mp4"))],
    };
    assert!(coord.apply_event(failed(0)).is_empty());
    assert!(coord.apply_event(completed(0)).is_empty());
    assert!(coord.apply_event(failed(2)).is_empty());
    let commands = coord.apply_event(completed(1));
    let [PipelineCommand::CreateSessionCompleteDag { outputs, .. }] = commands.as_slice() else {
        panic!("expected only the session-complete command: {commands:?}")
    };
    assert_eq!(outputs.paired_outputs.len(), 2);
    // Only the last result of a segment counts.
    assert_eq!(
        outputs.failed_segments,
        [FailedSegment {
            segment_index: 2,
            workflows: vec![SegmentWorkflow::Paired],
        }]
    );
}

#[test]
fn what_a_failed_paired_dag_left_reaches_the_session_pipeline() {
    let coord = PipelineCoordinator::new();
    let (session_id, streamer_id) = ("session1", "streamer1");
    coord.apply_event(configure_event(
        session_id,
        streamer_id,
        false,
        None,
        Some(non_empty_pipeline("paired")),
        Some(empty_session_pipeline()),
    ));
    for segment_index in [0, 1] {
        coord.apply_event(PipelineCoordinationEvent::VideoSegmentCompleted {
            session_id: session_id.to_string(),
            streamer_id: streamer_id.to_string(),
            segment_index,
            path: PathBuf::from(format!("/seg{segment_index}.flv")),
        });
        coord.apply_event(PipelineCoordinationEvent::PairedDagStarted {
            session_id: session_id.to_string(),
            streamer_id: streamer_id.to_string(),
            segment_index,
        });
    }
    coord.apply_event(end_event(session_id, streamer_id));
    coord.apply_event(persisted_event(session_id));

    let burned = PathBuf::from("/seg0_burnin.mp4");
    let failed = |segment_index, outputs| {
        coord.apply_event(PipelineCoordinationEvent::PairedDagFailed {
            session_id: session_id.to_string(),
            segment_index,
            outputs,
        })
    };
    assert!(failed(0, vec![burned.clone()]).is_empty());
    let commands = failed(1, Vec::new());
    let [PipelineCommand::CreateSessionCompleteDag { outputs, .. }] = commands.as_slice() else {
        panic!("expected only the session-complete command: {commands:?}")
    };
    assert_eq!(
        outputs.paired_outputs.iter().collect::<Vec<_>>(),
        [(&0, &vec![burned])],
        "a segment whose files are all still there needs no stand-in"
    );
    assert_eq!(
        outputs.failed_segments,
        [0, 1].map(|segment_index| FailedSegment {
            segment_index,
            workflows: vec![SegmentWorkflow::Paired],
        }),
        "files that a failed DAG left do not make it a success"
    );
}

/// Recovery replays completed DAGs before failed ones, whichever ran last.
#[test]
fn recovery_marks_a_segment_failed_when_any_of_its_paired_dags_failed() {
    let left = Some(vec![PathBuf::from("/seg0_burnin.mp4")]);
    for (first, second, expected) in [
        ((true, left.clone()), None, true),
        ((true, None), None, true),
        ((false, left.clone()), None, false),
        ((false, left.clone()), Some((true, None)), true),
    ] {
        let mut session = SessionPipelineState::new("session".to_owned(), "streamer".to_owned());
        for (failed, outputs) in [Some(first.clone()), second.clone()].into_iter().flatten() {
            session.recover_paired_dag_triggered(0, failed, outputs);
        }
        assert_eq!(
            session.segment_mut(0).paired_failed,
            expected,
            "{first:?}, then {second:?}"
        );
    }
}

#[test]
fn the_paired_skip_note_says_whether_danmu_was_off_missing_or_only_partly_collected() {
    use srec_core::domain::session::PairedSkipReason;

    // (danmu recording on, segments that got danmu, expected reason)
    let cases = [
        (false, &[][..], PairedSkipReason::DanmuDisabled),
        (true, &[][..], PairedSkipReason::NoDanmuCollected),
        (true, &[0][..], PairedSkipReason::SegmentsWithoutDanmu),
    ];
    for (danmu_enabled, with_danmu, reason) in cases {
        let mut session = SessionPipelineState::new("session".to_owned(), "streamer".to_owned());
        session.configure(
            "streamer".to_owned(),
            danmu_enabled,
            None,
            Some(non_empty_pipeline("paired")),
            None,
        );
        for index in 0..3 {
            let segment = session.segment_mut(index);
            segment.video.final_outputs = vec![PathBuf::from(format!("{index}.flv"))];
            if with_danmu.contains(&index) {
                segment.danmu.final_outputs = vec![PathBuf::from(format!("{index}.xml"))];
                session.triggered_paired_segments.insert(index);
            }
        }
        let skipped = session
            .report_skipped_paired_segments()
            .unwrap_or_else(|| panic!("{reason:?}: nothing reported"));
        assert_eq!(skipped.reason, reason);
        let expected: Vec<u32> = (0..3).filter(|i| !with_danmu.contains(i)).collect();
        assert_eq!(skipped.segments, expected, "{reason:?}");
        assert_eq!(skipped.total as usize, expected.len(), "{reason:?}");
        // Reported once per session.
        assert_eq!(session.report_skipped_paired_segments(), None);
    }
}
