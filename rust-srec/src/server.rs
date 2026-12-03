//! Standalone server process composition.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{error, info, warn};

use crate::backend::{
    NotificationEvent, ServiceContainer, ServiceContainerConfig, init_database_pools, init_logging,
    init_migration_pool, install_panic_hook, install_rustls_provider, run_migrations,
};
use crate::runtime::{
    RuntimeTermination, WorkerShutdownReason, database_url_from_env, is_worker_process,
    state_dir_from_database_url, supervise_current_executable, wait_for_worker_start,
    worker_shutdown_schedule,
};
use crate::services::container::ServiceShutdownSchedule;

const WORKER_FAIL_STOP_EXIT_CODE: i32 = 70;

/// Run the standalone rust-srec server under its strict process supervisor.
pub async fn run() -> anyhow::Result<()> {
    load_dotenv();
    if is_worker_process() {
        run_worker().await
    } else {
        run_supervisor().await
    }
}

fn load_dotenv() {
    // Logging is not initialized in the supervisor, so malformed or unreadable
    // dotenv files must remain visible on stderr.
    if let Err(error) = dotenvy::dotenv()
        && !error.not_found()
    {
        eprintln!("Failed to load .env: {error}");
    }
}

async fn run_supervisor() -> anyhow::Result<()> {
    // Register handlers before launching the worker. On Unix this closes the
    // startup window where a SIGTERM could otherwise take the default action
    // and leave the newly isolated process group without its supervisor.
    let shutdown_signal = supervisor_shutdown_signal()?;
    let supervised = supervise_current_executable(shutdown_signal).await?;
    supervised.finish(|outcome| match outcome {
        Ok(report) => match report.termination {
            RuntimeTermination::Clean => {}
            RuntimeTermination::CleanRecoveryPending => {
                eprintln!(
                    "Runtime generation {} exited cleanly, but {} earlier generation(s) still require recovery",
                    report.generation, report.unresolved_generations
                );
            }
            RuntimeTermination::ForcedRecoveryPending => {
                eprintln!(
                    "Runtime generation {} exceeded the cooperative cutoff and was forcefully contained after {:?}; recovery is required for {} generation(s)",
                    report.generation, report.elapsed, report.unresolved_generations
                );
            }
            RuntimeTermination::CrashedRecoveryPending => {
                let marker_detail = report
                    .marker_error
                    .as_deref()
                    .map_or(String::new(), |error| format!("; marker error: {error}"));
                eprintln!(
                    "Runtime generation {} exited without a clean containment proof (exit code: {:?}){}; recovery is required for {} generation(s)",
                    report.generation, report.exit_code, marker_detail, report.unresolved_generations
                );
            }
        },
        Err(error) => eprintln!("Runtime supervisor failed: {error}"),
    })
}

async fn run_worker() -> anyhow::Result<()> {
    // Registered before `wait_for_worker_start` so the streams capture terminal
    // signals from the first instant: until a handler exists a SIGTERM takes its
    // default action and kills this process mid-startup. A signal that arrives
    // during startup is observed at the select below and drains the runtime as
    // soon as `ServiceContainer` is ready.
    let direct_signal = worker_shutdown_signal()?;

    // The supervisor starts the worker with transparent hugepages off. ffmpeg,
    // rclone and the other tools the worker launches keep the system's policy.
    process_utils::confine_thp_opt_out();

    // The worker is already enrolled in its OS containment domain. It cannot
    // open SQLite, output files, or sockets until the supervisor has durably
    // installed the generation marker and sent START.
    let mut worker_control = wait_for_worker_start().await?;

    install_rustls_provider();

    let log_dir = std::env::var("LOG_DIR").unwrap_or_else(|_| "logs".to_string());
    let (logging_config, _guard) = init_logging(&log_dir)
        .map_err(|error| anyhow::anyhow!("Failed to initialize logging: {error}"))?;
    install_panic_hook(&log_dir);

    info!(
        generation = %worker_control.generation,
        "Starting contained rust-srec runtime v{}",
        env!("CARGO_PKG_VERSION")
    );
    if let Some(previous_generation) = worker_control.previous_dirty_generation {
        warn!(
            %previous_generation,
            unresolved_generations = %worker_control.unresolved_generations,
            "Previous contained runtime did not exit cleanly; startup recovery is required"
        );
    }

    let database_url = database_url_from_env();
    let state_dir = state_dir_from_database_url(&database_url)?;
    info!("Connecting to database: {}", database_url);
    let output_dir = std::env::var("OUTPUT_DIR").ok();
    let (pool, write_pool) = initialize_database(&database_url, output_dir.as_deref()).await?;

    info!("Initializing services...");
    let mut container_config = ServiceContainerConfig::from_env()?;
    container_config.state_dir = state_dir;
    let container =
        Arc::new(ServiceContainer::with_full_config(pool, write_pool, container_config).await?);
    container.apply_persisted_log_filter(&logging_config).await;
    container.set_logging_config(logging_config.clone());
    container.initialize().await?;
    match worker_control
        .acknowledge_recovery(container.startup_recovery_complete())
        .await
    {
        Ok(true) => {
            info!("Startup recovery obligations confirmed for the active runtime generation")
        }
        Ok(false) => {
            warn!("Startup recovery was incomplete; retaining earlier runtime recovery debt")
        }
        Err(error) => {
            warn!(%error, "Could not confirm durable startup recovery acknowledgement")
        }
    }
    container.start_api_server().await?;

    let startup_event = NotificationEvent::SystemStartup {
        version: env!("CARGO_PKG_VERSION").to_string(),
        timestamp: jiff::Timestamp::now(),
    };
    if let Err(error) = container.notification_service().notify(startup_event).await {
        warn!(%error, "Failed to send startup notification");
    }
    info!("Contained rust-srec runtime started successfully");

    let (shutdown_reason, shutdown_started_at) = tokio::select! {
        control = worker_control.wait_for_shutdown() => {
            match control {
                Ok(WorkerShutdownReason::Signal) => {
                    let reason = WorkerShutdownReason::Signal;
                    info!(?reason, "Runtime supervisor requested shutdown");
                    (reason, Instant::now())
                }
                Ok(WorkerShutdownReason::SupervisorDisconnected) => fail_stop_worker(
                    "runtime supervisor disconnected before requesting shutdown",
                ),
                Err(error) => {
                    fail_stop_worker(&format!("runtime control pipe failed: {error}"))
                }
            }
        }
        reason = direct_signal => {
            // `run_supervisor` may observe the same signal and write a SHUTDOWN
            // frame that `WorkerControl::wait_for_shutdown` no longer reads.
            // Both routes yield `WorkerShutdownReason::Signal` and the same
            // drain below, and the parent's absolute deadline bounds this
            // shutdown either way.
            info!(?reason, "Signal delivered directly to the contained runtime");
            (reason, Instant::now())
        }
        failure = container.wait_for_runtime_failure() => {
            fail_stop_worker(&format!("critical runtime failure: {failure}"))
        }
    };

    let schedule = worker_shutdown_schedule(shutdown_started_at);
    let watchdog = schedule.arm_watchdog()?;

    let shutdown_event = NotificationEvent::SystemShutdown {
        reason: shutdown_reason.description().to_string(),
        timestamp: jiff::Timestamp::now(),
    };
    let notification_deadline = tokio::time::Instant::from_std(schedule.cooperative_at())
        .min(tokio::time::Instant::now() + Duration::from_secs(1));
    match tokio::time::timeout_at(
        notification_deadline,
        container.notification_service().notify(shutdown_event),
    )
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(error)) => warn!(%error, "Failed to send shutdown notification"),
        Err(_) => warn!("Shutdown notification exceeded its deadline; continuing service drain"),
    }

    info!("Shutting down contained services...");
    let service_schedule = ServiceShutdownSchedule::new(
        tokio::time::Instant::from_std(schedule.cooperative_at()),
        tokio::time::Instant::from_std(schedule.force_at()),
        tokio::time::Instant::from_std(schedule.deadline()),
    )?;
    let shutdown_result = container.shutdown_with_schedule(service_schedule).await;
    watchdog.disarm()?;
    shutdown_result?;
    info!("Contained rust-srec runtime shutdown complete");

    Ok(())
}

async fn initialize_database(
    database_url: &str,
    output_dir: Option<&str>,
) -> crate::Result<(crate::database::DbPool, crate::database::WritePool)> {
    let migration_pool = init_migration_pool(database_url).await?;
    let initialization: crate::Result<()> = async {
        prepare_initial_output(&migration_pool, &migration_pool, output_dir).await?;
        run_migrations(&migration_pool).await?;
        finish_initial_output(&migration_pool).await
    }
    .await;
    migration_pool.close().await;
    initialization?;

    Ok(init_database_pools(database_url).await?)
}

async fn prepare_initial_output(
    pool: &crate::database::DbPool,
    write_pool: &crate::database::WritePool,
    output_dir: Option<&str>,
) -> crate::Result<()> {
    // This must precede the bootstrap table: auto_vacuum is selected while the
    // database is still empty, including when migration startup is interrupted.
    crate::database::prepare_fresh_database(pool).await?;
    let mut transaction = crate::database::begin_immediate(write_pool).await?;
    let has_tables: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema \
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%')",
    )
    .fetch_one(&mut *transaction)
    .await?;

    // Only a genuinely empty database gains pending state. Existing settings,
    // including a deliberately saved /app/output, never imply initialization.
    if !has_tables {
        let path = Path::new(
            output_dir
                .filter(|dir| !dir.trim().is_empty())
                .unwrap_or("./output"),
        );
        let path = std::path::absolute(path).map_err(|error| {
            crate::Error::io_path("resolving initial output directory", path, error)
        })?;
        let output_folder = path
            .to_str()
            .ok_or_else(|| crate::Error::config("Initial output directory must be valid UTF-8"))?;
        sqlx::query(
            "CREATE TABLE standalone_initialization_pending (\
             id INTEGER PRIMARY KEY CHECK (id = 1), output_folder TEXT NOT NULL)",
        )
        .execute(&mut *transaction)
        .await?;
        // Persist the absolute first-attempt intent so retries are independent
        // of changes to OUTPUT_DIR or the startup working directory.
        sqlx::query("INSERT INTO standalone_initialization_pending VALUES (1, ?)")
            .bind(output_folder)
            .execute(&mut *transaction)
            .await?;
    }
    transaction.commit().await?;
    Ok(())
}

async fn finish_initial_output(write_pool: &crate::database::WritePool) -> crate::Result<()> {
    let mut transaction = crate::database::begin_immediate(write_pool).await?;
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema \
         WHERE type = 'table' AND name = 'standalone_initialization_pending')",
    )
    .fetch_one(&mut *transaction)
    .await?;
    if pending {
        let output_folder: String = sqlx::query_scalar(
            "SELECT output_folder FROM standalone_initialization_pending WHERE id = 1",
        )
        .fetch_one(&mut *transaction)
        .await?;
        sqlx::query(
            "UPDATE global_config SET output_folder = ? WHERE output_folder = '/app/output'",
        )
        .bind(&output_folder)
        .execute(&mut *transaction)
        .await?;
        sqlx::query("DROP TABLE standalone_initialization_pending")
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        info!(output_folder, "Initialized recording output directory");
    } else {
        transaction.commit().await?;
    }
    Ok(())
}

fn fail_stop_worker(reason: &str) -> ! {
    // The supervisor only sees the exit status, so `reason` is the sole record
    // of which condition ended this worker. Log before exiting: the parent
    // reports `CrashedRecoveryPending` and nothing else names the cause.
    error!(%reason, "Contained runtime failing stop");
    // The parent owns the only bounded shutdown path. Exiting immediately lets
    // it contain descendants and retain the dirty generation for recovery.
    std::process::exit(WORKER_FAIL_STOP_EXIT_CODE);
}

/// Terminal signals addressed to the worker process itself.
///
/// `ContainedChild::spawn` puts the worker in its own process group, so the
/// streams `supervisor_shutdown_signal` registers in the parent do not see a
/// SIGTERM sent to the worker's PID or broadcast to every member of a service
/// cgroup. Observing those signals here routes them through the same
/// `WorkerShutdownReason::Signal` path as a SHUTDOWN frame on the control pipe,
/// so `container.shutdown()` still drains events and finalizes segments.
#[cfg(unix)]
fn worker_shutdown_signal()
-> anyhow::Result<impl std::future::Future<Output = WorkerShutdownReason> + Send + 'static> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => WorkerShutdownReason::Signal,
            _ = terminate.recv() => WorkerShutdownReason::Signal,
        }
    })
}

/// `ContainedChild::spawn` launches the worker with `CREATE_NO_WINDOW` inside a
/// Job Object, so it shares no console and receives no control events. Shutdown
/// reaches it only as a SHUTDOWN frame written by `run_supervisor`, which
/// `WorkerControl::wait_for_shutdown` already observes.
#[cfg(windows)]
fn worker_shutdown_signal()
-> anyhow::Result<impl std::future::Future<Output = WorkerShutdownReason> + Send + 'static> {
    Ok(std::future::pending::<WorkerShutdownReason>())
}

#[cfg(unix)]
fn supervisor_shutdown_signal()
-> anyhow::Result<impl std::future::Future<Output = WorkerShutdownReason> + Send + 'static> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => WorkerShutdownReason::Signal,
            _ = terminate.recv() => WorkerShutdownReason::Signal,
        }
    })
}

#[cfg(windows)]
fn supervisor_shutdown_signal()
-> anyhow::Result<impl std::future::Future<Output = WorkerShutdownReason> + Send + 'static> {
    use tokio::signal::windows;

    let mut ctrl_c = windows::ctrl_c()?;
    let mut ctrl_break = windows::ctrl_break()?;
    Ok(async move {
        tokio::select! {
            _ = ctrl_c.recv() => WorkerShutdownReason::Signal,
            _ = ctrl_break.recv() => WorkerShutdownReason::Signal,
        }
    })
}

#[cfg(test)]
mod tests {
    use sqlx::migrate::Migrator;

    use super::*;

    async fn has_pending_output(pool: &crate::database::DbPool) -> bool {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema \
             WHERE type = 'table' AND name = 'standalone_initialization_pending')",
        )
        .fetch_one(pool)
        .await
        .unwrap()
    }

    async fn stored_output(pool: &crate::database::DbPool) -> String {
        sqlx::query_scalar("SELECT output_folder FROM global_config")
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn upgraded_database_pools_read_new_columns_without_replacing_config() {
        use crate::database::models::GlobalConfigDbModel;
        use crate::database::repositories::{ConfigRepository, SqlxConfigRepository};

        let dir = tempfile::tempdir().unwrap();
        let database_url = format!("sqlite:{}", dir.path().join("srec.db").display());

        // Building and upgrading the database is fsync-bound and can take
        // minutes on a slow CI disk, so bound it loosely; the hang this test
        // guards against is in the post-upgrade reads below.
        let (pool, write_pool) = tokio::time::timeout(Duration::from_secs(300), async {
            let old_pool = init_migration_pool(&database_url).await.unwrap();
            let migrator = sqlx::migrate!("./migrations");
            Migrator::with_migrations(
                migrator
                    .iter()
                    .take_while(|migration| migration.version < 20260805000000)
                    .cloned()
                    .collect::<Vec<_>>(),
            )
            .run(&old_pool)
            .await
            .unwrap();
            sqlx::query("UPDATE global_config SET output_folder = './saved recordings', max_concurrent_downloads = 3")
                .execute(&old_pool)
                .await
                .unwrap();
            old_pool.close().await;

            initialize_database(&database_url, Some("./replacement"))
                .await
                .unwrap()
        })
        .await
        .expect("database upgrade must finish");

        // Stale column metadata on a runtime connection panics the SQLx worker,
        // leaving the read unresolved instead of failing it, so these reads
        // need their own bound.
        tokio::time::timeout(Duration::from_secs(20), async {
            let repo = SqlxConfigRepository::new(pool.clone(), write_pool.clone());
            let config = repo.get_global_config().await.unwrap();
            assert_eq!(config.id, "global-configuration");
            assert_eq!(config.output_folder, "./saved recordings");
            assert_eq!(config.max_concurrent_downloads, 3);

            // Exercise every reader and the writer: all must see the post-upgrade
            // schema, including the fields added since the old 31-column table.
            for runtime_pool in [&pool, &write_pool] {
                let mut connections = Vec::new();
                for _ in 0..runtime_pool.options().get_max_connections() {
                    let mut connection = runtime_pool.acquire().await.unwrap();
                    let configs =
                        sqlx::query_as::<_, GlobalConfigDbModel>("SELECT * FROM global_config")
                            .fetch_all(&mut *connection)
                            .await
                            .unwrap();
                    assert_eq!(configs.len(), 1);
                    assert_eq!(configs[0].id, config.id);
                    assert_eq!(configs[0].output_retention_days, 0);
                    assert!(!configs[0].output_retention_delete_files);
                    assert!(configs[0].danmu_statistics.is_none());
                    connections.push(connection);
                }
            }
        })
        .await
        .expect("upgraded runtime pools must read the new schema");
        write_pool.close().await;
        pool.close().await;
    }

    #[tokio::test]
    async fn fresh_database_uses_output_dir_or_local_default() {
        // A missing or blank OUTPUT_DIR falls back to the local default. Only
        // the pending intent matters here, so no migrations run.
        for output_dir in [None, Some("  ")] {
            let pool = crate::database::init_pool_with_size("sqlite::memory:", 1)
                .await
                .unwrap();
            prepare_initial_output(&pool, &pool, output_dir)
                .await
                .unwrap();
            let pending: String = sqlx::query_scalar(
                "SELECT output_folder FROM standalone_initialization_pending WHERE id = 1",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
            let expected = std::path::absolute("./output").unwrap();
            assert_eq!(pending, expected.to_str().unwrap(), "{output_dir:?}");
            pool.close().await;
        }

        let dir = tempfile::tempdir().unwrap();
        let database_url = format!("sqlite:{}", dir.path().join("srec.db").display());
        let (pool, write_pool) = initialize_database(&database_url, Some("./custom recordings"))
            .await
            .unwrap();
        let expected = std::path::absolute("./custom recordings").unwrap();
        assert_eq!(stored_output(&pool).await, expected.to_str().unwrap());
        assert!(!has_pending_output(&pool).await);
        let auto_vacuum: i64 = sqlx::query_scalar("PRAGMA auto_vacuum")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(auto_vacuum, 2);
        write_pool.close().await;
        pool.close().await;
    }

    /// `finish_initial_output` rewrites exactly `/app/output`, so only the
    /// check that the database already has tables keeps an install that
    /// deliberately saved the Docker default from being rewritten.
    #[tokio::test]
    async fn existing_database_keeps_saved_docker_default_output() {
        let dir = tempfile::tempdir().unwrap();
        let database_path = dir.path().join("srec.db");
        srec_sqlite::test_support::write_migrated_database(&database_path).await;
        let database_url = format!("sqlite:{}", database_path.display());
        let (pool, write_pool) = init_database_pools(&database_url).await.unwrap();
        sqlx::query("UPDATE global_config SET output_folder = '/app/output'")
            .execute(&write_pool)
            .await
            .unwrap();
        write_pool.close().await;
        pool.close().await;

        let (pool, write_pool) = initialize_database(&database_url, Some("./replacement"))
            .await
            .unwrap();
        assert_eq!(stored_output(&pool).await, "/app/output");
        assert!(!has_pending_output(&pool).await);
        write_pool.close().await;
        pool.close().await;
    }

    #[tokio::test]
    async fn initial_output_resumes_after_partial_migration_with_original_path() {
        let dir = tempfile::tempdir().unwrap();
        let database_url = format!("sqlite:{}", dir.path().join("srec.db").display());
        let (pool, write_pool) = init_database_pools(&database_url).await.unwrap();
        prepare_initial_output(&pool, &write_pool, Some("./original recordings"))
            .await
            .unwrap();
        assert!(has_pending_output(&pool).await);
        let migrator = sqlx::migrate!("./migrations");
        Migrator::with_migrations(migrator.iter().take(1).cloned().collect::<Vec<_>>())
            .run(&pool)
            .await
            .unwrap();
        write_pool.close().await;
        pool.close().await;

        let (pool, write_pool) = initialize_database(&database_url, Some("./changed recordings"))
            .await
            .unwrap();
        let expected = std::path::absolute("./original recordings").unwrap();
        assert_eq!(stored_output(&pool).await, expected.to_str().unwrap());
        assert!(!has_pending_output(&pool).await);
        let auto_vacuum: i64 = sqlx::query_scalar("PRAGMA auto_vacuum")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(auto_vacuum, 2);
        write_pool.close().await;
        pool.close().await;

        let (pool, write_pool) = initialize_database(&database_url, None).await.unwrap();
        assert_eq!(stored_output(&pool).await, expected.to_str().unwrap());
        assert!(!has_pending_output(&pool).await);
        write_pool.close().await;
        pool.close().await;
    }

    #[tokio::test]
    async fn initial_output_retries_failed_write_without_losing_pending_state() {
        let dir = tempfile::tempdir().unwrap();
        let database_url = format!("sqlite:{}", dir.path().join("srec.db").display());
        let (pool, write_pool) = init_database_pools(&database_url).await.unwrap();
        prepare_initial_output(&pool, &write_pool, Some("./original recordings"))
            .await
            .unwrap();
        run_migrations(&pool).await.unwrap();
        sqlx::query(
            "CREATE TRIGGER reject_initial_output BEFORE UPDATE OF output_folder ON global_config \
             BEGIN SELECT RAISE(ABORT, 'injected output write failure'); END",
        )
        .execute(&write_pool)
        .await
        .unwrap();
        assert!(finish_initial_output(&write_pool).await.is_err());
        assert_eq!(stored_output(&pool).await, "/app/output");
        assert!(has_pending_output(&pool).await);
        sqlx::query("DROP TRIGGER reject_initial_output")
            .execute(&write_pool)
            .await
            .unwrap();
        write_pool.close().await;
        pool.close().await;

        let (pool, write_pool) = initialize_database(&database_url, Some("./changed recordings"))
            .await
            .unwrap();
        let expected = std::path::absolute("./original recordings").unwrap();
        assert_eq!(stored_output(&pool).await, expected.to_str().unwrap());
        assert!(!has_pending_output(&pool).await);
        write_pool.close().await;
        pool.close().await;
    }
}
