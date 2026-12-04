use std::time::Duration;

use crate::danmu::DanmuControlEvent;
use crate::downloader::{DownloadStopCause, EngineEndSignal};
use crate::recorder::fsm::state::{
    DanmuSessionState, FsmEffect, FsmInput, MonitorPhase, SessionSlot,
};
use crate::recorder::ports::{
    DanmuStopResult, DbCommitOp, DbCommitOutcome, PipelineNotification, ProbeStatus,
};
use crate::session::{OfflineSignal, TerminalCause};
use srec_core::domain::StreamerState;

use super::{
    TestClock, base_config, completed_event, find_db_commit, find_probe, live_payload,
    open_running_session, session_ended_outcome,
};

#[test]
fn discarded_segment_danmu_is_deleted_and_holds_the_stop_until_it_lands() {
    let clock = TestClock::new();
    let mut cfg = base_config();
    cfg.record_danmu = true;
    cfg.min_segment_size_bytes = 1_000_000;
    let (mut fsm, attempt_id) = open_running_session(&clock, cfg, "sess-seg", None);
    fsm.step(
        clock.ctx(),
        FsmInput::DanmuCollectionStarted {
            session_id: "sess-seg".into(),
        },
    );

    let effects = fsm.step(
        clock.ctx(),
        FsmInput::SegmentCompleted {
            attempt_id,
            session_id: "sess-seg".into(),
            download_id: "dl-1".into(),
            segment_index: 0,
            segment_path: "/rec/seg0.flv".into(),
            started_at: Some(clock.wall),
            completed_at: clock.wall,
            duration_secs: 2.0,
            size_bytes: 50_000,
            effective_size_bytes: 50_000,
            split_reason_code: None,
            split_reason_details_json: None,
            split_by_format_change: false,
        },
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::CloseDanmuSegment(spec) if spec.segment_index == 0 && spec.discard
    )));
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::DeleteDiscardedFiles {
            video_path: Some(v),
            danmu_path: Some(d),
        } if v == "/rec/seg0.flv" && d == "/rec/seg0.xml"
    )));

    let (end_op, _) = find_db_commit(&fsm.step(
        clock.ctx(),
        FsmInput::DownloadEnded {
            attempt_id,
            event: completed_event("sess-seg", EngineEndSignal::HlsEndlist),
        },
    ))
    .unwrap();
    fsm.step(
        clock.ctx(),
        FsmInput::DbCommitted {
            op_id: end_op,
            result: Ok(session_ended_outcome(Some("sess-seg"), clock.wall, true)),
        },
    );
    assert!(!fsm.is_physically_quiescent());

    let effects = fsm.step(
        clock.ctx(),
        FsmInput::DanmuSegmentCompleted {
            session_id: "sess-seg".into(),
            segment_index: 0,
            output_path: "/rec/seg0.xml".into(),
            message_count: 10,
            size_bytes: 500,
        },
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, FsmEffect::PersistDanmuSegment(_)))
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::DeleteDiscardedFiles {
            video_path: None,
            danmu_path: Some(d),
        } if d == "/rec/seg0.xml"
    )));

    let effects = fsm.step(
        clock.ctx(),
        FsmInput::DanmuCollectionStopped {
            session_id: "sess-seg".into(),
            total_count: 10,
            result: DanmuStopResult::Terminated,
        },
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::NotifyPipeline(PipelineNotification::DanmuCollectionStopped {
            session_id,
            total_count: 10,
        }) if session_id == "sess-seg"
    )));
    assert!(fsm.is_physically_quiescent());
}

#[test]
fn early_danmu_waits_for_its_video_decision_and_stale_attempt_segments_persist() {
    let clock = TestClock::new();
    let mut cfg = base_config();
    cfg.record_danmu = true;
    cfg.min_segment_size_bytes = 500_000;
    let (mut fsm, attempt_id) = open_running_session(&clock, cfg, "sess-rev", None);
    fsm.step(
        clock.ctx(),
        FsmInput::DanmuCollectionStarted {
            session_id: "sess-rev".into(),
        },
    );
    let start = |segment_index: u32| FsmInput::SegmentStarted {
        attempt_id,
        session_id: "sess-rev".into(),
        download_id: "dl-1".into(),
        segment_index,
        segment_path: format!("/rec/seg{segment_index}.flv"),
        started_at: clock.wall,
    };
    let danmu_done = |segment_index: u32| FsmInput::DanmuSegmentCompleted {
        session_id: "sess-rev".into(),
        segment_index,
        output_path: format!("/rec/seg{segment_index}.xml"),
        message_count: 25,
        size_bytes: 1200,
    };
    let video_done =
        |attempt_id: u64, segment_index: u32, size_bytes: u64| FsmInput::SegmentCompleted {
            attempt_id,
            session_id: "sess-rev".into(),
            download_id: "dl-1".into(),
            segment_index,
            segment_path: format!("/rec/seg{segment_index}.flv"),
            started_at: Some(clock.wall),
            completed_at: clock.wall,
            duration_secs: 1.0,
            size_bytes,
            effective_size_bytes: size_bytes,
            split_reason_code: None,
            split_reason_details_json: None,
            split_by_format_change: false,
        };
    // (persisted, notified) for danmu segment `index`.
    let danmu_release = |effects: &[FsmEffect], index: u32| {
        let persisted = effects.iter().any(|e| {
            matches!(
                e,
                FsmEffect::PersistDanmuSegment(rec) if rec.segment_index == index
            )
        });
        let notified = effects.iter().any(|e| {
            matches!(
                e,
                FsmEffect::NotifyPipeline(PipelineNotification::DanmuSegmentCompleted {
                    segment_index,
                    ..
                }) if *segment_index == index
            )
        });
        (persisted, notified)
    };

    // Danmu finishing before its video is held, then deleted with the
    // discarded video without ever reaching the database or the pipeline.
    fsm.step(clock.ctx(), start(0));
    assert_eq!(
        danmu_release(&fsm.step(clock.ctx(), danmu_done(0)), 0),
        (false, false)
    );
    let effects = fsm.step(clock.ctx(), video_done(attempt_id, 0, 10_000));
    assert_eq!(danmu_release(&effects, 0), (false, false));
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::DeleteDiscardedFiles {
            video_path: Some(v),
            danmu_path: Some(d),
        } if v == "/rec/seg0.flv" && d == "/rec/seg0.xml"
    )));

    // A held danmu segment is released after its kept video.
    fsm.step(clock.ctx(), start(1));
    fsm.step(clock.ctx(), danmu_done(1));
    let effects = fsm.step(clock.ctx(), video_done(attempt_id, 1, 5_000_000));
    assert_eq!(danmu_release(&effects, 1), (true, true));
    // The held danmu reaches the pipeline after its video.
    let notification_index = |pred: fn(&FsmEffect) -> bool| effects.iter().position(pred);
    let video_notified = notification_index(|e| {
        matches!(
            e,
            FsmEffect::NotifyPipeline(PipelineNotification::VideoSegmentCompleted { .. })
        )
    })
    .expect("video notified");
    let danmu_notified = notification_index(|e| {
        matches!(
            e,
            FsmEffect::NotifyPipeline(PipelineNotification::DanmuSegmentCompleted { .. })
        )
    })
    .expect("danmu notified");
    assert!(video_notified < danmu_notified);

    // A segment whose video never completes is released when the download ends.
    fsm.step(clock.ctx(), start(2));
    fsm.step(clock.ctx(), danmu_done(2));

    fsm.step(clock.ctx(), FsmInput::Disable);
    assert!(matches!(fsm.monitor, MonitorPhase::Stopping(_)));
    let effects = fsm.step(clock.ctx(), video_done(attempt_id + 999, 3, 5_000_000));
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::PersistVideoSegment(rec) if rec.segment_index == 3 && rec.size_bytes == 5_000_000
    )));
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::NotifyPipeline(PipelineNotification::VideoSegmentCompleted {
            segment_index: 3,
            ..
        })
    )));

    let effects = fsm.step(
        clock.ctx(),
        FsmInput::DownloadEnded {
            attempt_id,
            event: completed_event("sess-rev", EngineEndSignal::HlsEndlist),
        },
    );
    assert_eq!(danmu_release(&effects, 2), (true, true));
}

#[test]
fn danmu_control_title_stream_closed_and_reconnecting_timestamp_preservation() {
    let mut clock = TestClock::new();
    let mut cfg = base_config();
    cfg.record_danmu = true;
    let (mut fsm, attempt_id) = open_running_session(&clock, cfg, "sess-dm", None);
    fsm.step(
        clock.ctx(),
        FsmInput::DanmuCollectionStarted {
            session_id: "sess-dm".into(),
        },
    );

    let effects = fsm.step(
        clock.ctx(),
        FsmInput::DanmuControl {
            session_id: "sess-dm".into(),
            control: DanmuControlEvent::RoomInfoChanged {
                title: Some("New Room Title".into()),
                category: None,
                parent_category: None,
            },
        },
    );
    let (title_op, op) = find_db_commit(&effects).unwrap();
    assert!(matches!(
        op,
        DbCommitOp::AddSessionTitle { session_id, title, .. }
            if session_id == "sess-dm" && title == "New Room Title"
    ));
    fsm.step(
        clock.ctx(),
        FsmInput::DbCommitted {
            op_id: title_op,
            result: Ok(DbCommitOutcome::SessionTitleAdded { changed: true }),
        },
    );

    // Repeated DanmuReconnecting preserves the initial outage timestamp via `get_or_insert`.
    clock.advance(Duration::from_secs(5));
    let first_down = clock.now;
    fsm.step(
        clock.ctx(),
        FsmInput::DanmuReconnecting {
            session_id: "sess-dm".into(),
            attempt: 1,
        },
    );
    assert_eq!(fsm.runtime_view().danmu_link_down_since, Some(first_down));
    clock.advance(Duration::from_secs(10));
    fsm.step(
        clock.ctx(),
        FsmInput::DanmuReconnecting {
            session_id: "sess-dm".into(),
            attempt: 2,
        },
    );
    assert_eq!(fsm.runtime_view().danmu_link_down_since, Some(first_down));

    fsm.step(
        clock.ctx(),
        FsmInput::DanmuReconnected {
            session_id: "sess-dm".into(),
            attempts: 2,
            downtime_secs: 10,
        },
    );
    assert_eq!(fsm.runtime_view().danmu_link_down_since, None);
    assert!(matches!(
        &fsm.session,
        SessionSlot::Open(open) if matches!(open.danmu, DanmuSessionState::Running { link_down_since: None })
    ));

    // Stale session_id StreamClosed is ignored.
    assert!(
        fsm.step(
            clock.ctx(),
            FsmInput::DanmuControl {
                session_id: "old-session".into(),
                control: DanmuControlEvent::StreamClosed {
                    message: None,
                    action: None,
                },
            },
        )
        .is_empty()
    );

    // Active session_id StreamClosed stops attempt and commits DefinitiveOffline(DanmuStreamClosed).
    let effects = fsm.step(
        clock.ctx(),
        FsmInput::DanmuControl {
            session_id: "sess-dm".into(),
            control: DanmuControlEvent::StreamClosed {
                message: Some("ended".into()),
                action: None,
            },
        },
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::StopAttempt {
            attempt_id: id,
            cause: DownloadStopCause::DanmuStreamClosed,
            ..
        } if *id == attempt_id
    )));
    let (_, end_op) = find_db_commit(&effects).unwrap();
    assert!(matches!(
        end_op,
        DbCommitOp::EndSession {
            cause: TerminalCause::DefinitiveOffline {
                signal: OfflineSignal::DanmuStreamClosed,
            },
            update_streamer_state: Some(StreamerState::NotLive),
            ..
        }
    ));
}

/// Danmu collection connects after the download, so the first video segment's
/// `StartDanmuSegment` can run before there is a collector to receive it.
/// Collection start must replay the open segment so it still gets an XML file.
#[test]
fn danmu_collection_start_replays_the_open_video_segment() {
    let clock = TestClock::new();
    let mut cfg = base_config();
    cfg.record_danmu = true;
    let (mut fsm, attempt_id) = open_running_session(&clock, cfg, "sess-late", None);
    fsm.step(
        clock.ctx(),
        FsmInput::SegmentStarted {
            attempt_id,
            session_id: "sess-late".into(),
            download_id: "dl-1".into(),
            segment_index: 0,
            segment_path: "/rec/seg0.flv".into(),
            started_at: clock.wall,
        },
    );

    let effects = fsm.step(
        clock.ctx(),
        FsmInput::DanmuCollectionStarted {
            session_id: "sess-late".into(),
        },
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::StartDanmuSegment {
            segment_index: 0,
            video_segment_path,
            started_at,
            ..
        } if video_segment_path == "/rec/seg0.flv" && *started_at == clock.wall
    )));

    // A completed segment is not replayed into a later collector.
    fsm.step(
        clock.ctx(),
        FsmInput::SegmentCompleted {
            attempt_id,
            session_id: "sess-late".into(),
            download_id: "dl-1".into(),
            segment_index: 0,
            segment_path: "/rec/seg0.flv".into(),
            started_at: Some(clock.wall),
            completed_at: clock.wall,
            duration_secs: 2.0,
            size_bytes: 50_000,
            effective_size_bytes: 50_000,
            split_reason_code: None,
            split_reason_details_json: None,
            split_by_format_change: false,
        },
    );
    let effects = fsm.step(
        clock.ctx(),
        FsmInput::DanmuCollectionStarted {
            session_id: "sess-late".into(),
        },
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, FsmEffect::StartDanmuSegment { .. }))
    );
}

#[test]
fn title_change_emits_split_only_when_enabled_and_a_video_segment_is_open() {
    let clock = TestClock::new();

    // Enabled, but before any video segment opens: records the title without splitting.
    let mut enabled_cfg = base_config();
    enabled_cfg.record_danmu = true;
    enabled_cfg.split_on_title_change = true;
    let (mut fsm, attempt_id) = open_running_session(&clock, enabled_cfg, "sess-title", None);
    let effects = fsm.step(
        clock.ctx(),
        FsmInput::DanmuControl {
            session_id: "sess-title".into(),
            control: DanmuControlEvent::RoomInfoChanged {
                title: Some("Pre-segment Title".into()),
                category: None,
                parent_category: None,
            },
        },
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, FsmEffect::SplitOnTitleChange { .. }))
    );
    let (op_id, _) = find_db_commit(&effects).expect("AddSessionTitle commit");
    fsm.step(
        clock.ctx(),
        FsmInput::DbCommitted {
            op_id,
            result: Ok(DbCommitOutcome::SessionTitleAdded { changed: true }),
        },
    );

    // Once a video segment is open, changing the title emits SplitOnTitleChange.
    fsm.step(
        clock.ctx(),
        FsmInput::SegmentStarted {
            attempt_id,
            session_id: "sess-title".into(),
            download_id: "dl-1".into(),
            segment_index: 0,
            segment_path: "/rec/seg0.flv".into(),
            started_at: clock.wall,
        },
    );
    let effects = fsm.step(
        clock.ctx(),
        FsmInput::DanmuControl {
            session_id: "sess-title".into(),
            control: DanmuControlEvent::RoomInfoChanged {
                title: Some("Part Two".into()),
                category: None,
                parent_category: None,
            },
        },
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::SplitOnTitleChange {
            download_id,
            from,
            to,
        } if download_id == "dl-1" && from == "Pre-segment Title" && to == "Part Two"
    )));
    let (op_id, _) = find_db_commit(&effects).expect("AddSessionTitle commit");
    fsm.step(
        clock.ctx(),
        FsmInput::DbCommitted {
            op_id,
            result: Ok(DbCommitOutcome::SessionTitleAdded { changed: true }),
        },
    );

    // Unchanged, surrounding-whitespace-equivalent, and whitespace-only titles
    // are ignored without splitting or committing.
    for ignored in ["Part Two", "  Part Two  ", "   \t  "] {
        let effects = fsm.step(
            clock.ctx(),
            FsmInput::DanmuControl {
                session_id: "sess-title".into(),
                control: DanmuControlEvent::RoomInfoChanged {
                    title: Some(ignored.into()),
                    category: None,
                    parent_category: None,
                },
            },
        );
        assert!(
            !effects
                .iter()
                .any(|e| matches!(e, FsmEffect::SplitOnTitleChange { .. }))
        );
        assert!(find_db_commit(&effects).is_none());
    }

    // A non-stalled bound poll returning the current title with trailing spaces
    // must not ping-pong against trimmed danmu titles, whereas a real title
    // change trims and routes through the same split path.
    fsm.step(clock.ctx(), FsmInput::CheckNow);
    let effects = fsm.step(clock.ctx(), FsmInput::TimerFired);
    let probe_id = find_probe(&effects).expect("bound poll probe").probe_id;
    let effects = fsm.step(
        clock.ctx(),
        FsmInput::ProbeCompleted {
            probe_id,
            result: Ok(ProbeStatus::Live(live_payload("Part Two   "))),
        },
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, FsmEffect::SplitOnTitleChange { .. }))
    );

    fsm.step(clock.ctx(), FsmInput::CheckNow);
    let effects = fsm.step(clock.ctx(), FsmInput::TimerFired);
    let probe_id = find_probe(&effects).expect("bound poll probe").probe_id;
    let effects = fsm.step(
        clock.ctx(),
        FsmInput::ProbeCompleted {
            probe_id,
            result: Ok(ProbeStatus::Live(live_payload("  Part Three  "))),
        },
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        FsmEffect::SplitOnTitleChange {
            download_id,
            from,
            to,
        } if download_id == "dl-1" && from == "Part Two" && to == "Part Three"
    )));
}
