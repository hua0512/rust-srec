use std::sync::atomic::Ordering;
use std::time::Duration;

use async_trait::async_trait;
use pipeline_common::SplitReason;
use srec_core::CoreError;

use crate::downloader::SegmentInfo;
use crate::downloader::engine::{EngineStartError, IoErrorKindSer, SegmentEvent};

use super::coordination::DownloadCoordinationReceipt;
use super::*;

mod credential_admission;

#[derive(Clone)]
struct ScriptedSegmentEngine {
    prelude: Vec<SegmentEvent>,
    /// Optional barrier: when set, the engine emits `prelude`, then awaits
    /// this notify before emitting `tail` + `DownloadCompleted`. Lets a
    /// test interleave `stop_download` between the prelude and the tail
    /// to reproduce the trailing-flush race.
    release_tail: Option<Arc<tokio::sync::Notify>>,
    release_tail_on_cancel: bool,
    tail: Vec<SegmentEvent>,
}

impl ScriptedSegmentEngine {
    fn new(events: Vec<SegmentEvent>) -> Self {
        Self {
            prelude: events,
            release_tail: None,
            release_tail_on_cancel: false,
            tail: Vec::new(),
        }
    }

    fn with_gated_tail(
        prelude: Vec<SegmentEvent>,
        release: Arc<tokio::sync::Notify>,
        tail: Vec<SegmentEvent>,
    ) -> Self {
        Self {
            prelude,
            release_tail: Some(release),
            release_tail_on_cancel: false,
            tail,
        }
    }

    fn with_shutdown_tail(prelude: Vec<SegmentEvent>, tail: Vec<SegmentEvent>) -> Self {
        Self {
            prelude,
            release_tail: None,
            release_tail_on_cancel: true,
            tail,
        }
    }
}

#[async_trait]
impl DownloadEngine for ScriptedSegmentEngine {
    fn engine_type(&self) -> EngineType {
        EngineType::Ffmpeg
    }

    async fn run(&self, handle: Arc<DownloadHandle>) -> std::result::Result<(), EngineStartError> {
        for event in self.prelude.clone() {
            handle
                .event_tx
                .send(event)
                .await
                .map_err(|e| EngineStartError {
                    kind: DownloadFailureKind::Other,
                    message: format!("failed to emit scripted segment event: {}", e),
                })?;
        }
        if let Some(release) = self.release_tail.as_ref() {
            release.notified().await;
        } else if self.release_tail_on_cancel {
            handle.cancellation_token.cancelled().await;
        }
        for event in self.tail.clone() {
            handle
                .event_tx
                .send(event)
                .await
                .map_err(|e| EngineStartError {
                    kind: DownloadFailureKind::Other,
                    message: format!("failed to emit scripted tail event: {}", e),
                })?;
        }
        handle
            .event_tx
            .send(SegmentEvent::DownloadCompleted {
                total_bytes: 0,
                total_duration_secs: 0.0,
                total_segments: 0,
                engine_signal: EngineEndSignal::Unknown,
            })
            .await
            .map_err(|e| EngineStartError {
                kind: DownloadFailureKind::Other,
                message: format!("failed to emit scripted completion event: {}", e),
            })?;
        Ok(())
    }

    fn is_available(&self) -> bool {
        true
    }

    fn version(&self) -> Option<String> {
        Some("scripted".to_string())
    }
}

fn completed_segment(path: std::path::PathBuf, index: u32) -> SegmentEvent {
    SegmentEvent::SegmentCompleted(SegmentInfo {
        path,
        duration_secs: 1.0,
        size_bytes: 128,
        index,
        started_at: None,
        completed_at: jiff::Timestamp::now(),
        split_reason: None,
    })
}

fn test_download_config(output_dir: std::path::PathBuf, session_id: &str) -> DownloadConfig {
    DownloadConfig::new(
        "https://example.com/test.flv",
        output_dir,
        "test-streamer-id",
        "TestStreamer",
        session_id,
    )
}

#[tokio::test]
async fn manual_cut_completes_after_both_segment_events_in_either_order() {
    for external_order in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let manager = DownloadManager::new();
        let mut events = manager.subscribe();
        let release = Arc::new(tokio::sync::Notify::new());
        let started = |sequence| SegmentEvent::SegmentStarted {
            path: directory.path().join(format!("{sequence}.flv")),
            sequence,
            started_at: jiff::Timestamp::now(),
        };
        let mut closed = completed_segment(directory.path().join("0.flv"), 0);
        if let SegmentEvent::SegmentCompleted(info) = &mut closed {
            info.split_reason = Some(SplitReason::Manual { request_id: 1 });
        }
        let tail = if external_order {
            vec![started(1), closed]
        } else {
            vec![closed, started(1)]
        };
        let id = start_scripted_download_with_engine(
            &manager,
            test_download_config(directory.path().to_path_buf(), "manual"),
            ScriptedSegmentEngine::with_gated_tail(vec![started(0)], release.clone(), tail),
        )
        .await
        .unwrap();
        let handle = manager.active_downloads.get(&id).unwrap().handle.clone();
        assert!(matches!(
            manager.request_manual_split(&id),
            Err(crate::Error::ManualSplit(
                pipeline_common::ManualSplitError::Unavailable
            ))
        ));
        handle.manual_split.enable();
        let first = manager.request_manual_split(&id).unwrap();
        assert_eq!(first, manager.request_manual_split(&id).unwrap());
        assert!(matches!(
            manager.request_manual_split("stale-attempt"),
            Err(crate::Error::Core(CoreError::NotFound { .. }))
        ));
        assert_eq!(
            handle.manual_split.claim_split(),
            Some(pipeline_common::SplitReason::Manual { request_id: 1 })
        );
        release.notify_one();
        let mut revisions = Vec::new();
        let mut terminal = false;
        while !terminal || !events.is_empty() {
            let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
                .await
                .expect("timed out waiting for download events")
                .expect("download event channel closed");
            match event {
                DownloadManagerEvent::Terminal(_) => terminal = true,
                DownloadManagerEvent::Progress(DownloadProgressEvent::ManualSplitChanged {
                    state,
                    ..
                }) => revisions.push((state.revision, state.status)),
                _ => {}
            }
        }
        assert_eq!(
            handle.manual_split.snapshot().status,
            pipeline_common::ManualSplitStatus::Completed
        );
        // Each revision is published once, in order.
        assert!(
            revisions.windows(2).all(|pair| pair[0].0 < pair[1].0),
            "{revisions:?}"
        );
        assert!(
            revisions.contains(&(4, pipeline_common::ManualSplitStatus::Completed)),
            "{revisions:?}"
        );
    }
}

#[tokio::test]
async fn manual_cut_is_rejected_after_stop_and_does_not_survive_the_attempt() {
    let directory = tempfile::tempdir().unwrap();
    let manager = DownloadManager::new();
    let mut events = manager.subscribe();
    let release = Arc::new(tokio::sync::Notify::new());
    let id = start_scripted_download_with_engine(
        &manager,
        test_download_config(directory.path().to_path_buf(), "manual-stop"),
        ScriptedSegmentEngine::with_gated_tail(Vec::new(), release.clone(), Vec::new()),
    )
    .await
    .unwrap();
    let handle = manager.active_downloads.get(&id).unwrap().handle.clone();
    handle.manual_split.enable();
    manager.request_manual_split(&id).unwrap();
    manager
        .request_stop_download(&id, DownloadStopCause::User)
        .unwrap();
    assert!(matches!(
        manager.request_manual_split(&id),
        Err(crate::Error::ManualSplit(
            pipeline_common::ManualSplitError::Closed
        ))
    ));
    assert_eq!(handle.manual_split.claim_split(), None);
    release.notify_one();
    wait_for_download_terminal(&mut events).await;
    assert_eq!(
        handle.manual_split.snapshot().status,
        pipeline_common::ManualSplitStatus::Cancelled
    );
}

async fn start_scripted_download(
    manager: &DownloadManager,
    config: DownloadConfig,
    events: Vec<SegmentEvent>,
) -> Result<String> {
    start_scripted_download_with_engine(manager, config, ScriptedSegmentEngine::new(events)).await
}

async fn start_scripted_download_with_engine(
    manager: &DownloadManager,
    config: DownloadConfig,
    scripted: ScriptedSegmentEngine,
) -> Result<String> {
    let engine = EngineHandle {
        engine: Arc::new(scripted),
        engine_type: EngineType::Ffmpeg,
        engine_key: EngineKey::global(EngineType::Ffmpeg),
    };
    let slot = manager
        .acquire_slot(
            AcquireRequest {
                session_id: config.session_id.clone(),
                streamer_id: config.streamer_id.clone(),
                streamer_name: config.streamer_name.clone(),
                engine_type: EngineType::Ffmpeg,
                priority: Priority::Normal,
            },
            CancellationToken::new(),
        )
        .await?;

    manager.start_with_slot(slot, config, engine).await
}

async fn collect_segment_completed(
    events: &mut broadcast::Receiver<DownloadManagerEvent>,
) -> DownloadProgressEvent {
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
            .await
            .expect("timed out waiting for download event")
            .expect("download event channel closed");
        if let DownloadManagerEvent::Progress(
            progress @ DownloadProgressEvent::SegmentCompleted { .. },
        ) = event
        {
            return progress;
        }
    }
}

async fn wait_for_download_terminal(
    events: &mut broadcast::Receiver<DownloadManagerEvent>,
) -> DownloadTerminalEvent {
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
            .await
            .expect("timed out waiting for terminal download event")
            .expect("download event channel closed");
        if let DownloadManagerEvent::Terminal(terminal) = event {
            return terminal;
        }
    }
}

async fn collect_segment_progress_events(
    events: &mut broadcast::Receiver<DownloadManagerEvent>,
    count: usize,
) -> Vec<DownloadProgressEvent> {
    let mut collected = Vec::new();
    while collected.len() < count {
        let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
            .await
            .expect("timed out waiting for download event")
            .expect("download event channel closed");
        if let DownloadManagerEvent::Progress(
            progress @ (DownloadProgressEvent::SegmentStarted { .. }
            | DownloadProgressEvent::SegmentCompleted { .. }),
        ) = event
        {
            collected.push(progress);
        }
    }
    collected
}

/// A source at half of real time is left only when another CDN offers the
/// stream, and the file it was writing is still delivered first.
#[tokio::test]
async fn a_slow_source_ends_the_attempt_when_another_cdn_offers_the_stream() {
    let directory = tempfile::tempdir().unwrap();
    let progress = (0..=40)
        .map(|step| {
            let elapsed = f64::from(step) * 5.0;
            SegmentEvent::Progress(DownloadProgress {
                bytes_downloaded: 1,
                duration_secs: elapsed,
                media_duration_secs: elapsed / 2.0,
                ..DownloadProgress::default()
            })
        })
        .collect::<Vec<_>>();
    let start = async |manager: &DownloadManager, has_alternate_cdn| {
        start_scripted_download_with_engine(
            manager,
            test_download_config(directory.path().to_path_buf(), "slow")
                .with_alternate_cdn(has_alternate_cdn),
            ScriptedSegmentEngine::with_shutdown_tail(
                progress.clone(),
                vec![completed_segment(directory.path().join("0.flv"), 0)],
            ),
        )
        .await
        .unwrap()
    };

    let manager = DownloadManager::new();
    let mut events = manager.subscribe();
    start(&manager, true).await;
    collect_segment_completed(&mut events).await;
    let terminal = wait_for_download_terminal(&mut events).await;
    assert!(
        matches!(
            &terminal,
            DownloadTerminalEvent::Failed {
                kind: DownloadFailureKind::SlowSource,
                failed_cdn: Some(cdn),
                delivered_media: true,
                ..
            } if cdn == "example.com"
        ),
        "{terminal:?}"
    );

    let manager = DownloadManager::new();
    let mut events = manager.subscribe();
    let id = start(&manager, false).await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("progress keeps arriving")
            .unwrap();
        if let DownloadManagerEvent::Progress(DownloadProgressEvent::Progress { progress, .. }) =
            event
            && progress.duration_secs >= 200.0
        {
            break;
        }
    }
    manager
        .request_stop_download(&id, DownloadStopCause::User)
        .unwrap();
    let terminal = wait_for_download_terminal(&mut events).await;
    assert!(
        matches!(
            &terminal,
            DownloadTerminalEvent::Completed {
                stop_cause: Some(DownloadStopCause::User),
                ..
            }
        ),
        "{terminal:?}"
    );
}

#[tokio::test]
async fn maintenance_admission_fences_preacquired_recording_starts() {
    let manager = DownloadManager::new();
    let temp = tempfile::tempdir().unwrap();
    let config = test_download_config(temp.path().to_path_buf(), "maintenance-fence");
    let slot = manager
        .acquire_slot(
            AcquireRequest {
                session_id: config.session_id.clone(),
                streamer_id: config.streamer_id.clone(),
                streamer_name: config.streamer_name.clone(),
                engine_type: EngineType::Ffmpeg,
                priority: Priority::Normal,
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let admission = manager
        .try_admit_maintenance(0)
        .expect("idle maintenance admitted");
    let engine = EngineHandle {
        engine: Arc::new(ScriptedSegmentEngine::with_shutdown_tail(vec![], vec![])),
        engine_type: EngineType::Ffmpeg,
        engine_key: EngineKey::global(EngineType::Ffmpeg),
    };
    let mut start = Box::pin(manager.start_with_slot(slot, config, engine));
    assert!(
        futures::poll!(start.as_mut()).is_pending(),
        "even a preacquired slot cannot bypass maintenance"
    );
    assert_eq!(manager.active_count(), 0);
    assert!(manager.try_admit_maintenance(0).is_none());
    drop(admission);
    let id = tokio::time::timeout(Duration::from_secs(2), start)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(manager.active_count(), 1);
    assert!(manager.try_admit_maintenance(0).is_none());
    let admission = manager
        .try_admit_maintenance(1)
        .expect("configured active threshold is honored");
    // Completion does not acquire the admission lock: it must remain able
    // to settle an already running recording while maintenance is admitted.
    tokio::time::timeout(Duration::from_secs(2), manager.stop_download(&id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(manager.active_count(), 0);
    drop(admission);
    assert!(manager.try_admit_maintenance(0).is_some());
    let operation = manager.begin_operation().await.unwrap();
    assert!(
        manager.try_admit_maintenance(0).is_none(),
        "in-flight admission work conservatively defers maintenance"
    );
    drop(operation);
}

#[tokio::test]
async fn maintenance_admission_respects_shutdown_and_cancelled_starts() {
    let manager = DownloadManager::new();
    let admission = manager.try_admit_maintenance(0).unwrap();
    let mut operation = Box::pin(manager.begin_operation());
    assert!(futures::poll!(operation.as_mut()).is_pending());
    drop(operation);
    drop(admission);
    assert!(
        manager.try_admit_maintenance(0).is_some(),
        "cancelled waiter does not retain the fence"
    );
    let report = tokio::time::timeout(
        Duration::from_secs(2),
        manager.shutdown_until(tokio::time::Instant::now() + Duration::from_secs(1)),
    )
    .await
    .unwrap();
    assert!(report.failures.is_empty());
    assert!(
        manager.try_admit_maintenance(0).is_none(),
        "maintenance cannot race shutdown admission"
    );
}

#[tokio::test]
async fn cancelled_queued_start_clears_event_and_capacity_while_maintenance_is_admitted() {
    enum CancelMode {
        DropFuture,
        BeforeStart,
        DuringWait,
    }
    for mode in [
        CancelMode::DropFuture,
        CancelMode::BeforeStart,
        CancelMode::DuringWait,
    ] {
        let manager = DownloadManager::with_config(DownloadManagerConfig {
            max_concurrent_downloads: 1,
            high_priority_extra_slots: 0,
            ..Default::default()
        });
        let mut events = manager.subscribe();
        let request = |session: &str| AcquireRequest {
            session_id: session.to_owned(),
            streamer_id: "streamer".to_owned(),
            streamer_name: "Streamer".to_owned(),
            engine_type: EngineType::Ffmpeg,
            priority: Priority::Normal,
        };
        let holder = manager
            .acquire_slot(request("holder"), CancellationToken::new())
            .await
            .unwrap();
        let mut queued =
            Box::pin(manager.acquire_slot(request("queued"), CancellationToken::new()));
        assert!(futures::poll!(queued.as_mut()).is_pending());
        drop(holder);
        let slot = tokio::time::timeout(Duration::from_secs(2), queued)
            .await
            .unwrap()
            .unwrap();
        assert!(slot.queued_event_emitted());
        let admission = manager.try_admit_maintenance(0).unwrap();
        let config = DownloadConfig::new(
            "https://invalid.test/live",
            "recordings",
            "streamer",
            "Streamer",
            "queued",
        );
        let engine = EngineHandle {
            engine: Arc::new(ScriptedSegmentEngine::with_shutdown_tail(vec![], vec![])),
            engine_type: EngineType::Ffmpeg,
            engine_key: EngineKey::global(EngineType::Ffmpeg),
        };
        let cancel = CancellationToken::new();
        if matches!(mode, CancelMode::BeforeStart) {
            cancel.cancel();
        }
        let mut start =
            Box::pin(manager.start_with_slot_cancellable(slot, config, engine, &cancel));
        if !matches!(mode, CancelMode::BeforeStart) {
            assert!(futures::poll!(start.as_mut()).is_pending());
        }
        match mode {
            CancelMode::DropFuture => drop(start),
            CancelMode::BeforeStart | CancelMode::DuringWait => {
                cancel.cancel();
                assert!(
                    tokio::time::timeout(Duration::from_secs(2), start)
                        .await
                        .unwrap()
                        .unwrap()
                        .is_none()
                );
            }
        }
        let mut queued_events = 0;
        let mut dequeued_events = 0;
        while let Ok(event) = events.try_recv() {
            match event {
                DownloadManagerEvent::Progress(DownloadProgressEvent::DownloadQueued {
                    session_id,
                    ..
                }) if session_id == "queued" => queued_events += 1,
                DownloadManagerEvent::Progress(DownloadProgressEvent::DownloadDequeued {
                    session_id,
                    ..
                }) if session_id == "queued" => dequeued_events += 1,
                DownloadManagerEvent::Progress(DownloadProgressEvent::DownloadStarted {
                    ..
                }) => panic!("cancelled start must not launch an engine"),
                _ => {}
            }
        }
        assert_eq!(queued_events, 1);
        assert_eq!(dequeued_events, 1);
        drop(admission);
        let replacement = tokio::time::timeout(
            Duration::from_secs(2),
            manager.acquire_slot(request("queued"), CancellationToken::new()),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            !replacement.queued_event_emitted(),
            "cancelled start releases capacity and its session reservation"
        );
        assert_eq!(
            manager.active_count(),
            0,
            "cancelled start stays stopped after maintenance releases admission"
        );
    }
}

/// Relative paths join the working directory; absolute ones, including `..`,
/// are kept as the engine reported them on every event.
#[tokio::test]
async fn segment_completion_preserves_engine_reported_path() {
    let relative = std::path::Path::new("recordings").join("segment.flv");
    let expected = std::env::current_dir()
        .expect("current directory")
        .join(&relative);
    assert_eq!(resolve_segment_path(&relative), expected.to_string_lossy());

    let temp = tempfile::tempdir().expect("tempdir");
    let nested = temp.path().join("nested");
    tokio::fs::create_dir_all(&nested)
        .await
        .expect("create nested directory");
    tokio::fs::write(temp.path().join("segment.flv"), b"segment")
        .await
        .expect("create segment");

    let manager = DownloadManager::new();
    let mut events = manager.subscribe();
    let segment_path = nested.join("..").join("segment.flv");
    let expected_path = segment_path.to_string_lossy().to_string();

    start_scripted_download(
        &manager,
        test_download_config(temp.path().to_path_buf(), "session-path-identity"),
        vec![
            SegmentEvent::SegmentStarted {
                path: segment_path.clone(),
                sequence: 0,
                started_at: jiff::Timestamp::now(),
            },
            completed_segment(segment_path, 0),
        ],
    )
    .await
    .expect("download should start");

    let segment_events = collect_segment_progress_events(&mut events, 2).await;
    let DownloadProgressEvent::SegmentStarted {
        segment_path: started_path,
        ..
    } = &segment_events[0]
    else {
        panic!("expected segment started event first");
    };
    let DownloadProgressEvent::SegmentCompleted {
        segment_path: completed_path,
        ..
    } = &segment_events[1]
    else {
        panic!("expected segment completed event second");
    };

    assert_eq!(started_path, &expected_path);
    assert_eq!(completed_path, &expected_path);

    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
            .await
            .expect("timed out waiting for terminal event")
            .expect("download event channel closed");
        if let DownloadManagerEvent::Terminal(DownloadTerminalEvent::Completed {
            file_path, ..
        }) = event
        {
            assert_eq!(file_path.as_deref(), Some(expected_path.as_str()));
            break;
        }
    }
}

/// Trailing `SegmentCompleted` flushed after `stop_download_with_reason`
/// must reuse the session_segment_index that the matching
/// `SegmentStarted` allocated. The mapping is the spawn loop's local
/// `engine_to_session` `HashMap`, which is alive as long as the loop is
/// draining the engine's channel and is unaffected by
/// `active_downloads.remove(download_id)`.
#[tokio::test]
async fn segment_completed_after_stop_keeps_session_index() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = DownloadManager::new();
    let mut events = manager.subscribe();
    let segment_path = temp.path().join("segment.flv");
    let release_tail = Arc::new(tokio::sync::Notify::new());

    let scripted = ScriptedSegmentEngine::with_gated_tail(
        vec![SegmentEvent::SegmentStarted {
            path: segment_path.clone(),
            sequence: 0,
            started_at: jiff::Timestamp::now(),
        }],
        release_tail.clone(),
        vec![SegmentEvent::SegmentCompleted(SegmentInfo {
            path: segment_path,
            duration_secs: 1.0,
            size_bytes: 128,
            index: 0,
            started_at: None,
            completed_at: jiff::Timestamp::now(),
            split_reason: None,
        })],
    );

    let download_id = start_scripted_download_with_engine(
        &manager,
        test_download_config(temp.path().to_path_buf(), "session-trailing-flush"),
        scripted,
    )
    .await
    .expect("download should start");

    // Drain the SegmentStarted so we know its session_index.
    let started_index = loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
            .await
            .expect("timed out waiting for segment started")
            .expect("download event channel closed");
        if let DownloadManagerEvent::Progress(DownloadProgressEvent::SegmentStarted {
            segment_index,
            ..
        }) = event
        {
            break segment_index;
        }
    };

    // Stop must stay pending while the engine is still flushing its tail.
    let mut stop = Box::pin(manager.stop_download(&download_id));
    assert!(
        tokio::time::timeout(Duration::from_millis(20), stop.as_mut())
            .await
            .is_err(),
        "stop returned before the engine flushed its trailing segment"
    );

    // Release the trailing SegmentCompleted.
    release_tail.notify_one();
    stop.await
        .expect("stop should finish after the tail drains");

    // The trailing SegmentCompleted must report the same session_index
    // as the SegmentStarted.
    let completed = collect_segment_completed(&mut events).await;
    let DownloadProgressEvent::SegmentCompleted {
        segment_index: completed_index,
        ..
    } = completed
    else {
        panic!("expected segment completed event");
    };
    assert_eq!(completed_index, started_index);

    let terminal = wait_for_download_terminal(&mut events).await;
    assert!(matches!(
        terminal,
        DownloadTerminalEvent::Completed {
            stop_cause: Some(DownloadStopCause::User),
            ..
        }
    ));
}

#[tokio::test]
async fn shutdown_waits_for_trailing_segment_and_emits_one_terminal_outcome() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (coordination_tx, mut coordination_rx) = download_coordination_channel();
    let manager = DownloadManager::new().with_coordination_sender(coordination_tx);
    let mut events = manager.subscribe();
    let segment_path = temp.path().join("shutdown-tail.flv");
    let completion_received = Arc::new(tokio::sync::Notify::new());
    let release_completion = Arc::new(tokio::sync::Notify::new());
    let coordination_completion_received = completion_received.clone();
    let coordination_release_completion = release_completion.clone();
    let coordination_task = tokio::spawn(async move {
        while let Some(delivery) = coordination_rx
            .recv_event()
            .await
            .expect("coordination channel should close with a marker")
        {
            let (event, acknowledgement) = delivery.into_parts();
            if matches!(
                event,
                DownloadManagerEvent::Progress(DownloadProgressEvent::SegmentCompleted { .. })
            ) {
                coordination_completion_received.notify_one();
                coordination_release_completion.notified().await;
            }
            acknowledgement
                .send(Ok(()))
                .expect("attempt should await its acknowledgement");
        }
    });

    let scripted = ScriptedSegmentEngine::with_shutdown_tail(
        vec![SegmentEvent::SegmentStarted {
            path: segment_path.clone(),
            sequence: 0,
            started_at: jiff::Timestamp::now(),
        }],
        vec![completed_segment(segment_path, 0)],
    );

    start_scripted_download_with_engine(
        &manager,
        test_download_config(temp.path().to_path_buf(), "session-shutdown-tail"),
        scripted,
    )
    .await
    .expect("download should start");

    loop {
        let event = tokio::time::timeout(Duration::from_secs(1), events.recv())
            .await
            .expect("timed out waiting for segment start")
            .expect("download event channel closed");
        if matches!(
            event,
            DownloadManagerEvent::Progress(DownloadProgressEvent::SegmentStarted { .. })
        ) {
            break;
        }
    }

    let shutdown = manager.shutdown_until(tokio::time::Instant::now() + Duration::from_secs(1));
    tokio::pin!(shutdown);
    tokio::select! {
        () = completion_received.notified() => {}
        result = &mut shutdown => panic!(
            "shutdown returned before SegmentCompleted acknowledgement: {result:?}"
        ),
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(20), shutdown.as_mut())
            .await
            .is_err(),
        "shutdown must remain pending until SegmentCompleted is durably applied"
    );
    release_completion.notify_one();
    shutdown.await;
    coordination_task
        .await
        .expect("coordination task should finish after the drain marker");

    let mut saw_segment_completed = false;
    let terminal = loop {
        let event = tokio::time::timeout(Duration::from_secs(1), events.recv())
            .await
            .expect("timed out waiting for shutdown events")
            .expect("download event channel closed");
        match event {
            DownloadManagerEvent::Progress(DownloadProgressEvent::SegmentCompleted { .. }) => {
                saw_segment_completed = true
            }
            DownloadManagerEvent::Terminal(terminal) => break terminal,
            _ => {}
        }
    };

    assert!(
        saw_segment_completed,
        "the final segment must be published before the terminal outcome"
    );
    assert!(matches!(
        terminal,
        DownloadTerminalEvent::Cancelled {
            cause: DownloadStopCause::Shutdown,
            ..
        }
    ));
    let mut additional_terminals = 0;
    while let Ok(Ok(event)) = tokio::time::timeout(Duration::from_millis(20), events.recv()).await {
        if matches!(event, DownloadManagerEvent::Terminal(_)) {
            additional_terminals += 1;
        }
    }
    assert_eq!(additional_terminals, 0, "terminal outcome must be unique");
    assert_eq!(manager.active_count(), 0);
}

#[tokio::test]
async fn shutdown_rejects_queued_start_before_active_slot_is_released() {
    let temp = tempfile::tempdir().expect("temp directory should be created");
    let manager = Arc::new(DownloadManager::with_config(DownloadManagerConfig {
        max_concurrent_downloads: 1,
        high_priority_extra_slots: 0,
        ..Default::default()
    }));
    manager.register_engine(Arc::new(ScriptedSegmentEngine::with_shutdown_tail(
        Vec::new(),
        Vec::new(),
    )));
    let mut events = manager.subscribe();

    manager
        .start_download(
            DownloadConfig::new(
                "https://example.com/active.flv",
                temp.path().to_path_buf(),
                "active-streamer",
                "Active Streamer",
                "active-session",
            ),
            Some("ffmpeg".to_string()),
            false,
        )
        .await
        .expect("first download should occupy the only slot");

    let queued_manager = manager.clone();
    let queued_output = temp.path().to_path_buf();
    let queued = tokio::spawn(async move {
        queued_manager
            .start_download(
                DownloadConfig::new(
                    "https://example.com/queued.flv",
                    queued_output,
                    "queued-streamer",
                    "Queued Streamer",
                    "queued-session",
                ),
                Some("ffmpeg".to_string()),
                false,
            )
            .await
    });

    tokio::time::timeout(Duration::from_secs(1), async {
        while manager.queue.pending_count() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("second download should park in the queue");

    let report = manager
        .shutdown_until(tokio::time::Instant::now() + Duration::from_secs(1))
        .await;
    let queued_error = queued
        .await
        .expect("queued start task should not panic")
        .expect_err("queued start must be rejected during shutdown");

    assert!(queued_error.to_string().contains("shutting down"));
    assert_eq!(report.stopped_download_ids.len(), 1);
    assert!(report.deadline_exceeded_download_ids.is_empty());
    assert_eq!(manager.active_count(), 0);
    assert_eq!(manager.queue.pending_count(), 0);

    let started_count = std::iter::from_fn(|| events.try_recv().ok())
        .filter(|event| {
            matches!(
                event,
                DownloadManagerEvent::Progress(DownloadProgressEvent::DownloadStarted { .. })
            )
        })
        .count();
    assert_eq!(started_count, 1, "the queued engine must never start");
}

/// `clear_session_segment_index` can fire mid-drain (`SessionEnded` cleanup runs
/// as soon as `RecorderStore` commits `end_time`, independent of the
/// download's spawn loop). The trailing `SegmentCompleted` that follows
/// must still report the same session_index as its matching
/// `SegmentStarted`. The spawn loop's local `engine_to_session` map is
/// what makes this hold — it survives the session-counter eviction.
///
/// The prelude includes a complete first segment (Start+Complete for
/// engine seq=0) so the session counter advances past 0 before the
/// second `SegmentStarted` (seq=1) lands. A naive design that wipes the
/// mapping along with the counter would re-allocate the trailing
/// `SegmentCompleted(1)` as session_index=0 from the recreated counter,
/// not 1 — that's what this test rules out.
#[tokio::test]
async fn segment_completed_after_session_cleanup_keeps_index() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = DownloadManager::new();
    let mut events = manager.subscribe();
    let first_path = temp.path().join("segment-0.flv");
    let second_path = temp.path().join("segment-1.flv");
    let release_tail = Arc::new(tokio::sync::Notify::new());
    let session_id = "session-cleanup-mid-drain";

    let scripted = ScriptedSegmentEngine::with_gated_tail(
        vec![
            SegmentEvent::SegmentStarted {
                path: first_path.clone(),
                sequence: 0,
                started_at: jiff::Timestamp::now(),
            },
            completed_segment(first_path, 0),
            SegmentEvent::SegmentStarted {
                path: second_path.clone(),
                sequence: 1,
                started_at: jiff::Timestamp::now(),
            },
        ],
        release_tail.clone(),
        vec![completed_segment(second_path.clone(), 1)],
    );

    start_scripted_download_with_engine(
        &manager,
        test_download_config(temp.path().to_path_buf(), session_id),
        scripted,
    )
    .await
    .expect("download should start");

    // Drain events until we see the SegmentStarted for engine seq=1 —
    // that's the one whose matching SegmentCompleted is gated.
    let started_index = loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
            .await
            .expect("timed out waiting for segment started")
            .expect("download event channel closed");
        if let DownloadManagerEvent::Progress(DownloadProgressEvent::SegmentStarted {
            segment_index,
            segment_path,
            ..
        }) = event
            && segment_path == second_path.to_string_lossy()
        {
            break segment_index;
        }
    };
    // With the counter advanced past 0, the second SegmentStarted's
    // session_index must be > 0; otherwise the trailing assertion below
    // can't distinguish fixed from broken.
    assert!(
        started_index > 0,
        "test setup expects session counter to advance past 0 before the gated tail; got {started_index}"
    );

    // Simulate the `SessionTransition::Ended` subscriber firing while the
    // engine is still parked.
    manager.clear_session_segment_index(session_id);

    // Release the trailing SegmentCompleted.
    release_tail.notify_one();

    let completed = collect_segment_completed(&mut events).await;
    let DownloadProgressEvent::SegmentCompleted {
        segment_index: completed_index,
        ..
    } = completed
    else {
        panic!("expected segment completed event");
    };
    assert_eq!(completed_index, started_index);
}

/// `shutdown_until` contains attempts past its deadline, so an engine that
/// ignores `DownloadHandle::cancel` keeps it pending forever. A caller that
/// stops awaiting it must still be able to reclaim those attempts:
/// `abort_attempts` drops each attempt future, which is what kills the
/// engine child owned through `kill_on_drop`.
#[tokio::test]
async fn abort_attempts_reclaims_attempts_left_by_a_dropped_shutdown() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = DownloadManager::new();
    let mut events = manager.subscribe();
    let segment_path = temp.path().join("segment-0.flv");
    // Never notified, so the engine parks past the shutdown request.
    let wedged = Arc::new(tokio::sync::Notify::new());

    let scripted = ScriptedSegmentEngine::with_gated_tail(
        vec![SegmentEvent::SegmentStarted {
            path: segment_path.clone(),
            sequence: 0,
            started_at: jiff::Timestamp::now(),
        }],
        wedged,
        Vec::new(),
    );
    let download_id = start_scripted_download_with_engine(
        &manager,
        test_download_config(temp.path().to_path_buf(), "session-abort-attempts"),
        scripted,
    )
    .await
    .expect("download should start");

    loop {
        let event = tokio::time::timeout(Duration::from_secs(1), events.recv())
            .await
            .expect("timed out waiting for segment started")
            .expect("download event channel closed");
        if matches!(
            event,
            DownloadManagerEvent::Progress(DownloadProgressEvent::SegmentStarted { .. })
        ) {
            break;
        }
    }

    assert!(
        tokio::time::timeout(
            Duration::from_millis(50),
            manager.shutdown_until(tokio::time::Instant::now()),
        )
        .await
        .is_err(),
        "shutdown_until must keep containing an attempt whose engine ignores cancellation"
    );

    let aborted = manager
        .abort_attempts(tokio::time::Instant::now() + Duration::from_secs(5))
        .await;
    assert_eq!(aborted, vec![download_id]);
    assert_eq!(manager.active_count(), 0);
}

#[tokio::test]
async fn live_limit_changes_admit_waiters_without_touching_running_downloads() {
    let request = |id: &str, priority| AcquireRequest {
        session_id: id.into(),
        streamer_id: id.into(),
        streamer_name: id.into(),
        engine_type: EngineType::Ffmpeg,
        priority,
    };
    let manager = DownloadManager::with_config(DownloadManagerConfig {
        max_concurrent_downloads: 0,
        high_priority_extra_slots: 1,
        ..Default::default()
    });
    // A limit of zero would leave every recording queued.
    assert_eq!(manager.max_concurrent_downloads(), 1);
    assert_eq!(manager.set_max_concurrent_downloads(0), 1);
    assert_eq!(manager.set_max_concurrent_downloads(2), 2);

    let acquire = |id: &'static str, priority| {
        manager.acquire_slot(request(id, priority), CancellationToken::new())
    };
    let first = acquire("first", Priority::Normal).await.unwrap();
    let second = acquire("second", Priority::Normal).await.unwrap();
    // The extra slot is reserved for high priority, whatever the limit is.
    let high = acquire("high", Priority::High).await.unwrap();
    let third = acquire("third", Priority::Normal);
    tokio::pin!(third);
    assert!(futures::poll!(third.as_mut()).is_pending());

    manager.set_max_concurrent_downloads(3);
    let third = tokio::time::timeout(Duration::from_secs(1), third)
        .await
        .expect("raising the limit must admit the waiter")
        .unwrap();

    // Lowering it below the running count keeps those slots, and admits
    // nobody until enough of them finish.
    manager.set_max_concurrent_downloads(1);
    assert_eq!(manager.queue.in_flight(), 4);
    let fourth = acquire("fourth", Priority::Normal);
    tokio::pin!(fourth);
    drop(first);
    drop(second);
    assert!(futures::poll!(fourth.as_mut()).is_pending());
    drop(third);
    tokio::time::timeout(Duration::from_secs(1), fourth)
        .await
        .expect("a finished download must admit the waiter")
        .unwrap();
    drop(high);
}

// ========== Output-root write gate integration ==========

/// Build a `DownloadConfig` pointed at `output_dir`, with the other
/// fields set to minimal plausible values. The URL/streamer fields are
/// only used for logging — we never actually spawn an engine in these
/// tests.
fn test_config_with_output_dir(output_dir: std::path::PathBuf) -> DownloadConfig {
    DownloadConfig::new(
        "https://example.com/test.flv",
        output_dir,
        "test-streamer-id",
        "TestStreamer",
        "test-session-id",
    )
}

/// Wrap a `DownloadManager` with a freshly constructed gate and return
/// both the manager and a counter the recovery hook bumps each time it
/// fires.
fn manager_with_gate() -> (
    DownloadManager,
    Arc<std::sync::atomic::AtomicUsize>,
    Arc<super::super::output_root_gate::OutputRootGate>,
) {
    use super::super::output_root_gate::{OutputRootGate, RecoveryHook};
    use std::sync::atomic::AtomicUsize;

    let counter = Arc::new(AtomicUsize::new(0));
    let c2 = counter.clone();
    let hook: RecoveryHook = Arc::new(move |_root: &std::path::Path| {
        c2.fetch_add(1, Ordering::SeqCst);
    });
    let gate = OutputRootGate::new(
        None,
        hook,
        vec![],
        Duration::from_secs(1), // short cooldown for the test runner
    );
    let manager = DownloadManager::new();
    manager.set_output_root_gate(gate.clone());
    (manager, counter, gate)
}

#[tokio::test]
async fn mid_stream_output_io_degrades_the_gate_before_the_terminal() {
    for io_kind in [
        IoErrorKindSer::StorageFull,
        IoErrorKindSer::PermissionDenied,
        IoErrorKindSer::ReadOnlyFilesystem,
        IoErrorKindSer::NotFound,
        IoErrorKindSer::TimedOut,
    ] {
        let temp = tempfile::tempdir().expect("tempdir");
        let output_dir = temp.path().join("recording");
        let (manager, _, gate) = manager_with_gate();
        let mut events = manager.subscribe();
        start_scripted_download(
            &manager,
            test_download_config(output_dir.clone(), "output-io-session"),
            vec![
                SegmentEvent::OutputIoError {
                    output_dir: output_dir.clone(),
                    io_kind,
                    detail: "output fault".to_owned(),
                },
                SegmentEvent::DownloadFailed {
                    kind: DownloadFailureKind::OutputRootUnavailable { io_kind },
                    message: "writer failed".to_owned(),
                },
            ],
        )
        .await
        .unwrap();
        let terminal = wait_for_download_terminal(&mut events).await;
        assert!(
            matches!(terminal, DownloadTerminalEvent::Failed { kind: DownloadFailureKind::OutputRootUnavailable { io_kind: actual }, .. } if actual == io_kind)
        );
        let blocked = gate
            .check(&output_dir)
            .expect_err("gate must reject before the terminal is observed");
        assert_eq!(blocked.kind, io_kind);
        assert_eq!(blocked.message, "output fault");
    }
}

#[tokio::test]
async fn output_failures_without_a_gate_record_keep_the_circuit_breaker() {
    for attach_gate in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let output_dir = temp.path().join("recording");
        let (manager, gate) = if attach_gate {
            let (manager, _, gate) = manager_with_gate();
            (manager, Some(gate))
        } else {
            (DownloadManager::new(), None)
        };
        let mut events = manager.subscribe();
        let output_error = SegmentEvent::OutputIoError {
            output_dir: output_dir.clone(),
            io_kind: IoErrorKindSer::PermissionDenied,
            detail: "denied".to_owned(),
        };
        let terminal = SegmentEvent::DownloadFailed {
            kind: DownloadFailureKind::OutputRootUnavailable {
                io_kind: IoErrorKindSer::PermissionDenied,
            },
            message: "writer failed".to_owned(),
        };
        // Either the event is correctly ordered but there is no gate, or
        // the gate is attached but the engine sent its terminal too early.
        let scripted = if attach_gate {
            vec![terminal, output_error]
        } else {
            vec![output_error, terminal]
        };
        start_scripted_download(
            &manager,
            test_download_config(output_dir.clone(), "unpaired-output-failure"),
            scripted,
        )
        .await
        .unwrap();
        let terminal = wait_for_download_terminal(&mut events).await;
        assert!(matches!(
            terminal,
            DownloadTerminalEvent::Failed {
                kind: DownloadFailureKind::Io,
                ..
            }
        ));
        if let Some(gate) = gate {
            assert!(gate.check(&output_dir).is_ok());
        }
    }
}

#[tokio::test]
async fn early_cancellation_does_not_charge_breaker_but_racing_failure_does() {
    for kind in [DownloadFailureKind::Cancelled, DownloadFailureKind::Other] {
        let manager = DownloadManager::new();
        let temp = tempfile::tempdir().unwrap();
        let mut events = manager.subscribe();
        let key = EngineKey::global(EngineType::Ffmpeg);
        for attempt in 0..5 {
            let scripted = ScriptedSegmentEngine::with_shutdown_tail(
                vec![],
                vec![SegmentEvent::DownloadFailed {
                    kind,
                    message: "early engine outcome".to_owned(),
                }],
            );
            let id = start_scripted_download_with_engine(
                &manager,
                test_download_config(temp.path().to_path_buf(), &format!("early-stop-{attempt}")),
                scripted,
            )
            .await
            .unwrap();
            manager
                .request_stop(&id, DownloadStopCause::Shutdown)
                .unwrap();
            assert!(matches!(
                wait_for_download_terminal(&mut events).await,
                DownloadTerminalEvent::Cancelled { .. }
            ));
        }
        assert_eq!(
            manager.circuit_breakers.is_allowed(&key),
            kind == DownloadFailureKind::Cancelled
        );
    }
}

#[tokio::test]
async fn prepare_output_dir_degrades_an_unwritable_root_and_recovers_it_once() {
    // Force create_dir_all to fail portably. GHA's Windows runner
    // runs as admin, so `C:\nonexistent\...` is creatable there;
    // Linux CI sandboxes often mount `/` read-only → EROFS. Instead,
    // put a regular file in a tempdir and point the output path at
    // a child of it — `create_dir_all` then fails with NotADirectory
    // on Unix and ERROR_DIRECTORY on Windows, both of which the gate
    // classifies into DownloadFailureKind::OutputRootUnavailable.
    // We don't pin the exact io_kind because the classification
    // bucket (never `Other`) is what's actually under test.
    let temp = tempfile::tempdir().expect("tempdir");

    use super::super::output_root_gate::{OutputRootGate, RecoveryHook};
    use std::sync::atomic::AtomicUsize;

    let counter = Arc::new(AtomicUsize::new(0));
    let c2 = counter.clone();
    let hook: RecoveryHook = Arc::new(move |_root: &std::path::Path| {
        c2.fetch_add(1, Ordering::SeqCst);
    });
    let configured_root = temp.path().to_path_buf();
    let gate = OutputRootGate::new(
        None,
        hook,
        vec![configured_root.clone()],
        Duration::from_secs(1),
    );
    let manager = DownloadManager::new();
    manager.set_output_root_gate(gate.clone());

    let doomed = temp.path().join("doomed");
    std::fs::write(&doomed, b"i am a file, not a dir").unwrap();
    let under_doomed = doomed.join("will-fail");
    let bad_config = test_config_with_output_dir(under_doomed.clone());
    let result = manager.prepare_output_dir(&bad_config).await;

    // Must fail with OutputRootUnavailable{...}, NOT the generic Io
    // kind — this proves `EngineStartError::from` correctly walked
    // the error chain and the manager's `prepare_output_dir` routed
    // the io::Error into the gate before returning.
    let err = result.expect_err("should fail on unwritable parent");
    let io_kind = match err.kind {
        DownloadFailureKind::OutputRootUnavailable { io_kind } => io_kind,
        other => panic!("expected OutputRootUnavailable{{_}}, got {:?}", other),
    };
    assert!(
        !matches!(io_kind, IoErrorKindSer::Other),
        "expected a classified io_kind (NotFound / PermissionDenied / \
         ReadOnlyFilesystem / StorageFull / TimedOut), got Other"
    );

    // The gate must now be tracking a Degraded root with a matching
    // cached error kind.
    let snapshot = gate.snapshot();
    assert_eq!(
        snapshot.len(),
        1,
        "gate should be tracking the configured root"
    );
    assert_eq!(
        snapshot[0].state,
        crate::downloader::RootHealthState::Degraded
    );
    let last_error = snapshot[0]
        .last_error
        .as_ref()
        .expect("degraded root must have cached error");
    assert_eq!(last_error.0, io_kind);

    // `prepare_output_dir` does not consult the gate, so a second call while
    // the path is still broken runs `create_dir_all` again and fails the same way.
    let result2 = manager.prepare_output_dir(&bad_config).await;
    let err2 = result2.expect_err("second call should fail while the path is broken");
    assert!(matches!(
        err2.kind,
        DownloadFailureKind::OutputRootUnavailable { .. }
    ));
    // Recovery hook must NOT have fired — we're still Degraded.
    assert_eq!(counter.load(Ordering::SeqCst), 0);

    // Fix the filesystem: remove the blocking file and recreate the
    // directory structure. No cooldown applies, for the same reason.
    std::fs::remove_file(&doomed).unwrap();
    std::fs::create_dir_all(&under_doomed).unwrap();

    // Retry. ensure_output_dir succeeds, the gate flips to Healthy, and the
    // recovery hook runs inline.
    let second = manager.prepare_output_dir(&bad_config).await;
    assert!(
        second.is_ok(),
        "retry should succeed after the filesystem fix: {:?}",
        second
    );
    assert_eq!(
        counter.load(Ordering::SeqCst),
        1,
        "recovery hook should fire exactly once per Degraded→Healthy transition"
    );

    // Gate snapshot should now show Healthy.
    let snap = gate.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].state, crate::downloader::RootHealthState::Healthy);
}

/// A degraded root's write test waits out the gate cooldown, and a test that
/// writes recovers the root once, which resumes the streamers it held back.
#[tokio::test]
async fn probe_output_root_tests_a_degraded_root_once_its_cooldown_ends() {
    use super::super::output_root_gate::{OutputRootGate, RecoveryHook};
    use std::sync::atomic::AtomicUsize;

    let temp = tempfile::tempdir().expect("tempdir");
    let recoveries = Arc::new(AtomicUsize::new(0));
    let hook: RecoveryHook = Arc::new({
        let recoveries = recoveries.clone();
        move |_root: &std::path::Path| {
            recoveries.fetch_add(1, Ordering::SeqCst);
        }
    });
    let root = temp.path().to_path_buf();
    let gate = OutputRootGate::new(None, hook, vec![root.clone()], Duration::from_secs(1));
    let manager = DownloadManager::new();
    manager.set_output_root_gate(gate.clone());
    let template = root.join("{streamer}").to_string_lossy().into_owned();
    gate.record_failure(
        &root,
        &std::io::Error::new(std::io::ErrorKind::StorageFull, "disk full"),
    );

    assert!(manager.probe_output_root(&template).await.is_err());
    assert_eq!(recoveries.load(Ordering::SeqCst), 0);

    gate.end_cooldown_for_test();
    assert!(manager.probe_output_root(&template).await.is_ok());
    assert_eq!(recoveries.load(Ordering::SeqCst), 1);
    assert_eq!(
        gate.snapshot()[0].state,
        crate::downloader::RootHealthState::Healthy
    );
}

#[tokio::test]
async fn required_terminal_event_survives_lagged_observer() {
    let (coordination_tx, mut coordination_rx) = download_coordination_channel();
    let manager = DownloadManager::new().with_coordination_sender(coordination_tx);
    let mut observer = manager.subscribe();

    for index in 0..300 {
        manager.events.publish(DownloadManagerEvent::Progress(
            DownloadProgressEvent::DownloadDequeued {
                streamer_id: "streamer".to_string(),
                streamer_name: "Streamer".to_string(),
                session_id: format!("session-{index}"),
            },
        ));
    }

    let publish = manager.emit_rejected(
        "streamer".to_string(),
        "Streamer".to_string(),
        "required-session".to_string(),
        "test rejection".to_string(),
        Some(5),
        DownloadRejectedKind::CircuitBreaker,
    );
    tokio::pin!(publish);

    let delivery = tokio::select! {
        delivery = coordination_rx.recv_event() => delivery
            .expect("required terminal channel stays open")
            .expect("required terminal event should arrive"),
        result = &mut publish => panic!("publish returned before acknowledgement: {result:?}"),
    };
    let (event, acknowledgement) = delivery.into_parts();
    let DownloadManagerEvent::Terminal(terminal) = event else {
        panic!("expected terminal coordination event");
    };
    let _ = acknowledgement.send(Ok(()));
    publish
        .await
        .expect("rejection should complete after acknowledgement");
    assert_eq!(terminal.session_id(), "required-session");
    assert!(matches!(
        observer.recv().await,
        Err(broadcast::error::RecvError::Lagged(_))
    ));
}

#[tokio::test]
async fn coordination_shutdown_rejects_events_behind_marker() {
    let (coordination_tx, mut coordination_rx) = download_coordination_channel();
    let late_sender = coordination_tx.clone();
    let shutdown = tokio::spawn(async move { coordination_tx.shutdown().await });

    assert!(matches!(coordination_rx.recv_event().await, Ok(None)));
    shutdown
        .await
        .expect("shutdown task should not panic")
        .expect("shutdown marker should be acknowledged");

    let late_event = DownloadManagerEvent::Terminal(DownloadTerminalEvent::Rejected {
        streamer_id: "streamer".to_string(),
        streamer_name: "Streamer".to_string(),
        session_id: "session".to_string(),
        reason: "late event".to_string(),
        retry_after_secs: None,
        kind: DownloadRejectedKind::CircuitBreaker,
    });
    assert!(matches!(
        late_sender.publish(late_event),
        DownloadCoordinationReceipt::Unavailable
    ));
}

#[tokio::test(start_paused = true)]
async fn throttled_progress_burst_flushes_trailing_sample_without_waiting_for_next_event() {
    let manager = DownloadManager::new();
    let mut events = manager.subscribe();
    let temp = tempfile::tempdir().expect("tempdir");
    let release_tail = Arc::new(tokio::sync::Notify::new());

    let make_progress = |bytes: u64| {
        SegmentEvent::Progress(crate::downloader::engine::DownloadProgress {
            bytes_downloaded: bytes,
            duration_secs: 2.0,
            speed_bytes_per_sec: 1_000,
            segments_completed: 0,
            current_segment: None,
            media_duration_secs: 2.0,
            playback_ratio: 1.0,
        })
    };

    let scripted = ScriptedSegmentEngine::with_gated_tail(
        vec![make_progress(1_000), make_progress(5_000)],
        release_tail.clone(),
        Vec::new(),
    );

    start_scripted_download_with_engine(
        &manager,
        test_download_config(temp.path().to_path_buf(), "session-trailing-progress"),
        scripted,
    )
    .await
    .expect("download should start");

    let mut seen_bytes = Vec::new();
    while seen_bytes.last().copied() != Some(5_000) {
        let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .expect("trailing throttled progress should flush before any next event")
            .expect("download event channel closed");
        if let DownloadManagerEvent::Progress(DownloadProgressEvent::Progress {
            progress, ..
        }) = event
        {
            seen_bytes.push(progress.bytes_downloaded);
        }
    }
    assert_eq!(seen_bytes, vec![1_000, 5_000]);

    release_tail.notify_one();
    wait_for_download_terminal(&mut events).await;
}

#[tokio::test]
async fn failed_terminal_reports_cdn_key_and_delivered_media_accurately() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = DownloadManager::new();
    let mut events = manager.subscribe();

    // 1. Startup failure before any media bytes: delivered_media == false, explicit cdn_key preserved.
    let zero_media_engine = ScriptedSegmentEngine::new(vec![SegmentEvent::DownloadFailed {
        kind: DownloadFailureKind::HttpClientError { status: 403 },
        message: "403 forbidden".to_owned(),
    }]);
    let zero_cfg =
        test_download_config(temp.path().to_path_buf(), "sess-zero-media").with_cdn_key("WS-H5");
    start_scripted_download_with_engine(&manager, zero_cfg, zero_media_engine)
        .await
        .expect("start zero-media test");
    match wait_for_download_terminal(&mut events).await {
        DownloadTerminalEvent::Failed {
            failed_cdn,
            delivered_media,
            ..
        } => {
            assert_eq!(failed_cdn.as_deref(), Some("ws-h5"));
            assert!(!delivered_media);
        }
        other => panic!("expected Failed, got {other:?}"),
    }

    // 2. Mid-stream failure after progress bytes: delivered_media == true, falls back to URL host.
    let mid_stream_engine = ScriptedSegmentEngine::new(vec![
        SegmentEvent::Progress(crate::downloader::engine::DownloadProgress {
            bytes_downloaded: 64_000,
            duration_secs: 2.0,
            speed_bytes_per_sec: 32_000,
            segments_completed: 0,
            current_segment: None,
            media_duration_secs: 2.0,
            playback_ratio: 1.0,
        }),
        SegmentEvent::DownloadFailed {
            kind: DownloadFailureKind::Network,
            message: "connection reset".to_owned(),
        },
    ]);
    let mid_cfg = test_download_config(temp.path().to_path_buf(), "sess-mid-stream");
    start_scripted_download_with_engine(&manager, mid_cfg, mid_stream_engine)
        .await
        .expect("start mid-stream test");
    match wait_for_download_terminal(&mut events).await {
        DownloadTerminalEvent::Failed {
            failed_cdn,
            delivered_media,
            ..
        } => {
            assert_eq!(failed_cdn.as_deref(), Some("example.com"));
            assert!(delivered_media);
        }
        other => panic!("expected Failed, got {other:?}"),
    }

    // 3. In-attempt failover emits SourceSelected and attributes subsequent failures to the switched CDN.
    let failover_engine = ScriptedSegmentEngine::new(vec![
        SegmentEvent::SourceSelected {
            cdn_key: "AL-CDN".to_owned(),
        },
        SegmentEvent::DownloadFailed {
            kind: DownloadFailureKind::HttpServerError { status: 502 },
            message: "backup edge 502".to_owned(),
        },
    ]);
    let failover_cfg =
        test_download_config(temp.path().to_path_buf(), "sess-failover").with_cdn_key("ws-h5");
    start_scripted_download_with_engine(&manager, failover_cfg, failover_engine)
        .await
        .expect("start failover test");
    let mut saw_source_selected = None;
    let terminal = loop {
        match tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("timed out waiting for download event")
            .expect("event channel closed")
        {
            DownloadManagerEvent::Progress(DownloadProgressEvent::SourceSelected {
                cdn_key,
                ..
            }) => {
                saw_source_selected = Some(cdn_key);
            }
            DownloadManagerEvent::Terminal(terminal) => break terminal,
            _ => {}
        }
    };
    assert_eq!(saw_source_selected.as_deref(), Some("al-cdn"));
    match terminal {
        DownloadTerminalEvent::Failed {
            failed_cdn,
            delivered_media,
            ..
        } => {
            assert_eq!(failed_cdn.as_deref(), Some("al-cdn"));
            assert!(!delivered_media);
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

mod feedback;
