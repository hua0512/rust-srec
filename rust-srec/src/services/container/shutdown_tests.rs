use std::sync::Arc;
use std::time::Duration;

use axum::{extract::State, response::IntoResponse};
use tokio::sync::{Notify, oneshot};

use super::ServiceContainer;
use crate::api::server::{ApiServices, AppState};
use crate::config::ConfigUpdateEvent;
use crate::config::backup::{ConfigExport, CredentialProfileExport, ImportMode};
use crate::database::committed_writer::{CommitPhase, CommitTestGate};
use crate::database::models::StreamerDbModel;
use crate::streamer::manager::StreamerUpdateParams;
use crate::utils::task_supervisor::TaskSupervisor;

async fn fixture() -> (
    tempfile::TempDir,
    Arc<ServiceContainer>,
    AppState,
    StreamerDbModel,
) {
    let directory = tempfile::tempdir().unwrap();
    let pool = crate::database::init_pool_with_size("sqlite::memory:", 1)
        .await
        .unwrap();
    crate::database::run_migrations(&pool).await.unwrap();
    let container = Arc::new(
        ServiceContainer::with_config(
            pool.clone(),
            pool,
            super::DEFAULT_CACHE_TTL,
            super::DEFAULT_EVENT_CAPACITY,
        )
        .await
        .unwrap(),
    );
    let (logging, _layer) =
        crate::logging::LoggingConfig::for_route_tests(directory.path().to_owned());
    let state = AppState::new(ApiServices {
        config_service: container.config_service.clone(),
        streamer_manager: container.streamer_manager.clone(),
        pipeline_manager: container.pipeline_manager.clone(),
        download_manager: container.download_manager.clone(),
        direct_downloads: container.direct_downloads.clone(),
        queries: crate::api::queries::ApiQueries::new(container.pool.clone()),
        session_repository: container.session_repository.clone(),
        session_event_repository: container.session_event_repository.clone(),
        streamer_check_history_repository: container.streamer_check_history_repository.clone(),
        check_history_broadcaster: container.check_history_broadcaster.clone(),
        upload_status_broadcaster: container.upload_status_broadcaster.clone(),
        upload_record_repository: container.upload_record_repository.clone(),
        filter_repository: container.filter_repository.clone(),
        health_checker: container.health_checker.clone(),
        streamer_repository: container.streamer_repository.clone(),
        pipeline_preset_repository: container.pipeline_preset_repository.clone(),
        pipeline_recipe_repository: container.pipeline_recipe_repository.clone(),
        notification_repository: container.notification_repository.clone(),
        notification_service: container.notification_service.clone(),
        logging_config: Arc::new(logging),
        logging_download_tokens: Arc::new(dashmap::DashMap::new()),
        logging_archives: Arc::new(crate::api::routes::logging::LogArchiveService::new()),
        credential_service: container.credential_service.clone(),
        platform_admission: container.platform_admission.clone(),
        credential_profiles: container.credential_profiles.clone(),
        credential_execution: container.credential_execution.clone(),
        proxies: container.proxies.clone(),
        credential_blocks: container.credential_blocks().clone(),
        unrecordable_rooms: container.unrecordable_rooms().clone(),
        bigo_notifications: container.bigo_notifications.clone(),
        stream_proxy_cookies: Default::default(),
        playback_contexts: Arc::new(
            crate::api::playback_context::PlaybackContextService::default(),
        ),
        extractor_runner: container.extractor_runner.clone(),
        danmu_taps: container.danmu_service.taps(),
        danmu_outages: container.danmu_service.outages(),
        credential_login_sessions: container.credential_login_sessions.clone(),
        config_backup: crate::backend::build_config_backup(&container, false),
        actor_registry: container.actor_registry.clone(),
    });
    let mut row = StreamerDbModel::new(
        "Before shutdown",
        "https://example.test/retained-commit",
        "platform-huya",
    );
    row.streamer_specific_config = Some(r#"{"record_danmu":true}"#.into());
    state
        .streamer_repository
        .create_streamer(&row)
        .await
        .unwrap();
    (directory, container, state, row)
}

async fn exported(state: &AppState) -> ConfigExport {
    let response = crate::api::routes::export_import::export_config(State(state.clone()))
        .await
        .unwrap()
        .into_response();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let mut config: ConfigExport = serde_json::from_slice(&bytes).unwrap();
    config.users.clear();
    config.streamers[0].name = "After shutdown".into();
    let profile_id = uuid::Uuid::new_v4().to_string();
    config.credential_profiles.push(CredentialProfileExport {
        id: profile_id.clone(),
        platform: config.streamers[0].platform.clone(),
        label: "Imported account".into(),
        enabled: true,
        cookies: "session=managed-import".into(),
        refresh_token: None,
        access_token: None,
        reauth_config: None,
        proxy_route: None,
        sites: None,
    });
    config.streamers[0]
        .streamer_specific_config
        .as_mut()
        .unwrap()["credential_selection"] =
        serde_json::json!({"mode":"fixed", "credential_id":profile_id});
    config.update_schema_version();
    config
}

async fn close_fixture_after_hard_cap(container: &ServiceContainer) {
    // A force-deadline shutdown is terminal and may have already sent a one-shot
    // coordination marker; re-entering it cannot replay that drain. These
    // fixtures start no recordings or sessions, so drain their remaining task
    // owners after the retained-write assertions and close the pools explicitly.
    tokio::time::timeout(Duration::from_secs(3), async {
        assert!(
            container
                .committed_write_supervisor
                .drain_retained(Duration::from_secs(1))
                .await
        );
        assert!(
            container
                .task_supervisor
                .shutdown(Duration::from_secs(1))
                .await
        );
        tokio::join!(container.write_pool.close(), container.pool.close());
    })
    .await
    .expect("hard-cap fixture task drains and pool closure must settle");
    assert!(container.pool.is_closed());
    assert!(container.write_pool.is_closed());
}

#[derive(Clone, Copy, Debug)]
enum Mutation {
    Manager,
    Import,
}

#[tokio::test]
async fn hard_cap_retains_manager_and_import_commit_publication() {
    for phase in [CommitPhase::BeforeCommit, CommitPhase::AfterCommit] {
        for mutation in [Mutation::Manager, Mutation::Import] {
            let (_directory, container, state, row) = fixture().await;
            let previous = state
                .config_service
                .get_config_for_streamer(&row.id)
                .await
                .unwrap();
            let config = exported(&state).await;
            let owner = container.streamer_manager.committed_state().unwrap();
            let gate = Arc::new(CommitTestGate::default());
            owner.writer.set_commit_gate(phase, Some(gate.clone()));
            let mut events = container.event_broadcaster.subscribe();
            let caller_state = state.clone();
            let id = row.id.clone();
            let (reply, received) = oneshot::channel();
            // The real force path aborts this request owner. The transaction
            // and its required publication belong to the retained supervisor.
            assert!(
                container
                    .task_supervisor
                    .spawn("mutation request", async move {
                        let result: crate::Result<()> = match mutation {
                            Mutation::Manager => caller_state
                                .streamer_manager
                                .partial_update_streamer(StreamerUpdateParams {
                                    id,
                                    name: Some("After shutdown".into()),
                                    url: None,
                                    platform_config_id: None,
                                    template_config_id: None,
                                    priority: None,
                                    state: None,
                                    streamer_specific_config: None,
                                })
                                .await
                                .map(|_| ())
                                .map_err(crate::Error::from),
                            Mutation::Import => caller_state
                                .config_backup
                                .import_config(
                                    config,
                                    ImportMode::Merge,
                                    crate::config::backup::ImportOptions::default(),
                                    None,
                                )
                                .await
                                .map(|_| ())
                                .map_err(|error| crate::Error::other(error.to_string())),
                        };
                        let _ = reply.send(result);
                    })
            );
            tokio::time::timeout(Duration::from_secs(2), gate.started.notified())
                .await
                .unwrap();

            // Without the cap this call waits for the gated request owner
            // forever, so a bound seconds above the cap proves the cap acted.
            let hard_cap = Duration::from_millis(100);
            let error = tokio::time::timeout(
                hard_cap + Duration::from_secs(5),
                container.shutdown_with_hard_cap(Duration::from_millis(10), hard_cap),
            )
            .await
            .expect("the hard cap must stop waiting for the gated request owner")
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("unfinished committed writes remain supervised")
            );
            assert!(
                received.await.is_err(),
                "the ordinary request owner must be aborted"
            );
            assert!(!container.pool.is_closed());
            assert!(!container.write_pool.is_closed());
            assert!(
                !container
                    .committed_write_supervisor
                    .spawn("late write", async {})
            );
            assert!(
                events.try_recv().is_err(),
                "publication must still wait for COMMIT completion"
            );

            owner.writer.set_commit_gate(phase, None);
            gate.release.notify_one();
            assert!(
                tokio::time::timeout(
                    Duration::from_secs(2),
                    container
                        .committed_write_supervisor
                        .drain_retained(Duration::from_secs(1)),
                )
                .await
                .unwrap()
            );
            let persisted = state
                .streamer_repository
                .get_streamer(&row.id)
                .await
                .unwrap();
            let snapshot = state
                .streamer_manager
                .get_streamer_snapshot(&row.id)
                .unwrap();
            let current = state
                .config_service
                .get_config_for_streamer(&row.id)
                .await
                .unwrap();
            assert!(!Arc::ptr_eq(&previous, &current));
            match mutation {
                Mutation::Manager | Mutation::Import => {
                    assert_eq!(persisted.name, "After shutdown");
                    assert_eq!(snapshot.name, persisted.name);
                    assert!(matches!(events.try_recv().unwrap(),
                        ConfigUpdateEvent::StreamerMetadataUpdated { streamer_id } if streamer_id == row.id));
                    if matches!(mutation, Mutation::Import) {
                        let policy = current.credential_policy.as_ref().unwrap();
                        let profile_id = policy.selection.profile_ids()[0];
                        let stored: String = sqlx::query_scalar(
                            "SELECT cookies FROM credential_profiles WHERE id = ?",
                        )
                        .bind(profile_id)
                        .fetch_one(&container.pool)
                        .await
                        .unwrap();
                        assert_eq!(stored, "session=managed-import");
                        assert!(matches!(
                            events.try_recv().unwrap(),
                            ConfigUpdateEvent::GlobalUpdated
                        ));
                    }
                }
            }
            close_fixture_after_hard_cap(&container).await;
        }
    }
}

#[tokio::test]
async fn hard_cap_still_cancels_a_prepared_write_before_commit() {
    let (_directory, container, state, row) = fixture().await;
    let writer = container
        .streamer_manager
        .committed_state()
        .unwrap()
        .writer
        .clone();
    let prepared = Arc::new(Notify::new());
    let prepared_task = prepared.clone();
    let id = row.id.clone();
    let mut events = container.event_broadcaster.subscribe();
    assert!(
        container
            .task_supervisor
            .spawn("prepared mutation request", async move {
                let result = writer
                    .transaction(
                        "prepared mutation",
                        move |connection| {
                            Box::pin(async move {
                                sqlx::query(
                                    "UPDATE streamers SET name = 'must roll back' WHERE id = ?",
                                )
                                .bind(id)
                                .execute(connection)
                                .await?;
                                prepared_task.notify_one();
                                std::future::pending::<()>().await;
                                Ok(())
                            })
                        },
                        |_| panic!("a cancelled prepared mutation must not publish"),
                    )
                    .await;
                assert!(result.is_err());
            })
    );
    tokio::time::timeout(Duration::from_secs(2), prepared.notified())
        .await
        .unwrap();
    let error = tokio::time::timeout(
        Duration::from_secs(2),
        container.shutdown_with_hard_cap(Duration::from_millis(10), Duration::from_millis(200)),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert!(error.to_string().contains("committed writes drained"));
    assert!(!container.pool.is_closed());
    assert_eq!(
        state
            .streamer_repository
            .get_streamer(&row.id)
            .await
            .unwrap()
            .name,
        row.name
    );
    assert_eq!(
        state
            .streamer_manager
            .get_streamer_snapshot(&row.id)
            .unwrap()
            .name,
        row.name
    );
    assert!(events.try_recv().is_err());
    close_fixture_after_hard_cap(&container).await;
}

#[tokio::test]
async fn retained_drain_allows_only_its_own_nested_completion_after_a_hard_timeout() {
    let (_directory, container, state, row) = fixture().await;
    let owner = container.committed_write_supervisor.clone();
    let writer = container
        .streamer_manager
        .committed_state()
        .unwrap()
        .writer
        .clone();
    let other = Arc::new(TaskSupervisor::for_committed_work());
    assert!(other.drain_retained(Duration::ZERO).await);
    let completing = Arc::new(Notify::new());
    let completing_task = completing.clone();
    let release = Arc::new(Notify::new());
    let release_task = release.clone();
    let nested_writer = writer.clone();
    let id = row.id.clone();
    let caller = tokio::spawn(async move {
        writer
            .transaction_with_completion(
                "first committed mutation",
                move |connection| {
                    Box::pin(async move {
                        sqlx::query("UPDATE streamers SET name = 'first commit' WHERE id = ?")
                            .bind(&id)
                            .execute(connection)
                            .await?;
                        Ok::<_, crate::Error>(id)
                    })
                },
                |_| {},
                move |id| {
                    Box::pin(async move {
                        completing_task.notify_one();
                        release_task.notified().await;
                        assert!(!other.spawn("wrong owner", async {}));
                        nested_writer
                            .transaction(
                                "nested committed mutation",
                                move |connection| {
                                    Box::pin(async move {
                                        sqlx::query(
                                            "UPDATE streamers SET name = 'nested commit' WHERE id = ?",
                                        )
                                        .bind(id)
                                        .execute(connection)
                                        .await?;
                                        Ok(())
                                    })
                                },
                                |_| {},
                            )
                            .await
                            .map_err(crate::Error::from)
                    })
                },
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), completing.notified())
        .await
        .unwrap();
    let error = tokio::time::timeout(
        Duration::from_secs(2),
        container.shutdown_with_hard_cap(Duration::from_millis(10), Duration::from_millis(100)),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unfinished committed writes remain supervised")
    );
    assert_eq!(
        state
            .streamer_repository
            .get_streamer(&row.id)
            .await
            .unwrap()
            .name,
        "first commit"
    );
    assert!(!owner.spawn("late external caller", async {}));
    release.notify_one();
    assert!(
        tokio::time::timeout(
            Duration::from_secs(2),
            owner.drain_retained(Duration::from_secs(1)),
        )
        .await
        .unwrap()
    );
    caller.await.unwrap().unwrap();
    assert_eq!(
        state
            .streamer_repository
            .get_streamer(&row.id)
            .await
            .unwrap()
            .name,
        "nested commit"
    );
    close_fixture_after_hard_cap(&container).await;
}

#[tokio::test]
async fn actor_runtime_hard_cap_retains_recorder_store_commit_across_force_shutdown() {
    use crate::domain::StreamerState;
    use crate::recorder::DbCommitOp;

    for phase in [CommitPhase::BeforeCommit, CommitPhase::AfterCommit] {
        let (_directory, container, state, row) = fixture().await;
        let store = container.actor_registry.store().clone();
        let owner = container.streamer_manager.committed_state().unwrap();
        let gate = Arc::new(CommitTestGate::default());
        owner.writer.set_commit_gate(phase, Some(gate.clone()));

        let commit_store = store.clone();
        let streamer_id = row.id.clone();
        let streamer_name = row.name.clone();
        let (reply, received) = oneshot::channel();
        assert!(
            container
                .task_supervisor
                .spawn("actor recorder store commit", async move {
                    let result = commit_store
                        .commit(DbCommitOp::StartOrResumeSession {
                            streamer_id,
                            streamer_name,
                            title: "Hard-cap retained session".into(),
                            category: None,
                            stream_start_time: None,
                            current_avatar: None,
                            new_avatar: None,
                            cover_url: None,
                            credential_binding: None,
                            now: jiff::Timestamp::now(),
                        })
                        .await;
                    let _ = reply.send(result);
                })
        );

        tokio::time::timeout(Duration::from_secs(2), gate.started.notified())
            .await
            .unwrap();

        let hard_cap = Duration::from_millis(100);
        let error = tokio::time::timeout(
            hard_cap + Duration::from_secs(5),
            container.shutdown_with_hard_cap(Duration::from_millis(10), hard_cap),
        )
        .await
        .expect("hard cap must stop waiting for gated actor-mode commit")
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("unfinished committed writes remain supervised"),
            "unexpected shutdown error: {error}"
        );
        assert!(
            received.await.is_err(),
            "the ordinary request owner must be aborted at the force deadline"
        );
        assert!(!container.pool.is_closed());
        assert!(!container.write_pool.is_closed());

        owner.writer.set_commit_gate(phase, None);
        gate.release.notify_one();
        assert!(
            tokio::time::timeout(
                Duration::from_secs(2),
                container
                    .committed_write_supervisor
                    .drain_retained(Duration::from_secs(1)),
            )
            .await
            .unwrap()
        );

        let open_sessions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM live_sessions WHERE streamer_id = ? AND end_time IS NULL",
        )
        .bind(&row.id)
        .fetch_one(&container.pool)
        .await
        .unwrap();
        assert_eq!(open_sessions, 1, "sealed RecorderStore commit must finish");
        assert_eq!(
            state
                .streamer_manager
                .get_streamer_snapshot(&row.id)
                .unwrap()
                .state,
            StreamerState::Live
        );
        let outbox_rows: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM monitor_event_outbox WHERE streamer_id = ? AND delivered_at IS NULL",
        )
        .bind(&row.id)
        .fetch_one(&container.pool)
        .await
        .unwrap();
        assert_eq!(
            outbox_rows, 1,
            "StreamOnline outbox row must commit atomically with the session"
        );

        close_fixture_after_hard_cap(&container).await;
    }
}
