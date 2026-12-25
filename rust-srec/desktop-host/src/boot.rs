//! Starting the backend.

use std::any::Any;
use std::fs::OpenOptions;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use rust_srec::backend;
use tokio::sync::watch;

use crate::activity;
use crate::boot_error::{BootFailure, BootFailureKind, BootStage, classify_boot_failure};
use crate::desktop_settings::{reconcile_local_desktop_sessions, record_version};
use crate::host::{self, BootPhase, HostState};
use crate::protocol::{BootProgress, Event};
use crate::storage;

const LEASE_RETRY_INTERVAL: Duration = Duration::from_millis(250);

impl HostState {
    fn reached(&self, stage: BootStage) {
        self.emit(&Event::Boot {
            stage,
            progress: None,
        });
    }
}

/// Which backend the app uses.
pub(crate) enum Target {
    /// Another rust-srec server. Neither a database nor an API is opened here.
    Remote,
    /// The built-in backend, serving its API on this listener.
    Local(io::Result<TcpListener>),
}

/// Why a boot did not reach its end.
enum BootStop {
    /// An exit was requested; the exit path takes over.
    Cancelled,
    Failed(BootFailure),
}

impl BootStop {
    fn failed(stage: BootStage, details: impl Into<String>) -> Self {
        Self::Failed(BootFailure::new(stage, details))
    }
}

/// Bind the API port, any free one when `port` is taken. A page that is still
/// open from before a restart reconnects by itself only on the same port.
pub(crate) fn bind_api(port: u16) -> io::Result<TcpListener> {
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        Err(_) if port != 0 => TcpListener::bind((Ipv4Addr::LOCALHOST, 0)),
        bound => bound,
    }?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Start the backend and report how that went. `folders` is the outcome of
/// creating the data and log folders.
pub(crate) async fn run(
    state: Arc<HostState>,
    folders: io::Result<()>,
    target: Target,
    boot_phase: watch::Sender<BootPhase>,
) {
    let started = match (folders, target) {
        (Err(error), _) => Err(BootStop::failed(
            BootStage::Database,
            format!("Failed to create the application folders: {error}"),
        )),
        (Ok(()), Target::Remote) => start_remote(&state).await,
        (Ok(()), Target::Local(listener)) => {
            guarded(
                BootStage::Backend,
                start_local(&state, listener, &boot_phase),
            )
            .await
        }
    };
    boot_phase.send_replace(BootPhase::Settled);

    match started {
        Ok(()) => {
            state.emit(&Event::Ready);
        }
        Err(BootStop::Cancelled) => {}
        // An exit that has begun ends the process; its recovery page would
        // only flash.
        Err(BootStop::Failed(_)) if state.exiting() => {}
        Err(BootStop::Failed(failure)) => {
            tracing::error!(
                stage = ?failure.stage,
                kind = ?failure.kind,
                details = %failure.details,
                "Desktop boot failed"
            );
            state.emit(&Event::BootFailed(failure));
        }
    }
}

/// Run a part of the boot and turn a panic in it into a failure.
///
/// Nothing after a panic uses what it left half done: the app shows why it did
/// not start, and can only start again or end.
async fn guarded(
    stage: BootStage,
    part: impl Future<Output = Result<(), BootStop>>,
) -> Result<(), BootStop> {
    AssertUnwindSafe(part)
        .catch_unwind()
        .await
        .unwrap_or_else(|panic| {
            Err(BootStop::failed(
                stage,
                format!("The backend crashed: {}", panic_message(&*panic)),
            ))
        })
}

fn panic_message(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("unknown reason")
}

fn checkpoint(state: &HostState) -> Result<(), BootStop> {
    if state.exiting() {
        return Err(BootStop::Cancelled);
    }
    Ok(())
}

async fn start_logging(state: &HostState) -> Result<Arc<backend::LoggingConfig>, BootStop> {
    let log_dir = state.log_dir.to_string_lossy().into_owned();
    let (config, guard) = tokio::task::spawn_blocking({
        let log_dir = log_dir.clone();
        move || backend::init_logging(&log_dir)
    })
    .await
    .map_err(|error| {
        BootStop::failed(
            BootStage::Logging,
            format!("Logging initialization task failed: {error}"),
        )
    })?
    .map_err(|error| {
        BootStop::failed(
            BootStage::Logging,
            format!("Failed to initialize logging: {error}"),
        )
    })?;
    backend::install_panic_hook(&log_dir);
    state.set_log_guard(guard);
    Ok(config)
}

async fn start_remote(state: &Arc<HostState>) -> Result<(), BootStop> {
    let logging_config = start_logging(state).await?;
    logging_config.start_retention_cleanup(state.init_cancel.clone());
    checkpoint(state)?;
    tracing::info!(
        backend = state.active_remote_url.as_deref().unwrap_or_default(),
        "Desktop host started for a remote backend"
    );
    Ok(())
}

async fn start_local(
    state: &Arc<HostState>,
    listener: io::Result<TcpListener>,
    boot_phase: &watch::Sender<BootPhase>,
) -> Result<(), BootStop> {
    let boot_start = Instant::now();
    state.reached(BootStage::Database);

    let listener = listener.map_err(|error| {
        BootStop::failed(
            BootStage::ApiServer,
            format!("Failed to open a local port: {error}"),
        )
    })?;
    let database_url = desktop_database_url(&state.data_dir);

    state.set_lease(acquire_lease(state, &state.data_dir, &database_url).await?);

    // The local backend always runs with authentication. `JWT_SECRET` in the
    // environment is a development override.
    let jwt_secret = match std::env::var("JWT_SECRET") {
        Ok(secret) if !secret.trim().is_empty() => secret,
        _ => load_or_create_jwt_secret(&state.data_dir).map_err(|error| {
            BootStop::failed(
                BootStage::Backend,
                format!("Failed to initialize desktop JWT secret: {error}"),
            )
        })?,
    };

    let (logging, migration_pool) =
        tokio::join!(start_logging(state), open_migration_pool(&database_url));
    let logging_config = logging?;
    let migration_pool = migration_pool.map_err(|error| {
        BootStop::failed(
            BootStage::Database,
            format!("Failed to open database: {error}"),
        )
    })?;
    let opened = boot_start.elapsed();
    checkpoint(state)?;

    state.reached(BootStage::Migrations);
    let migrated = backend::run_migrations_reporting(&migration_pool, |step| {
        state.emit(&Event::Boot {
            stage: BootStage::Migrations,
            progress: Some(BootProgress {
                step: step.step,
                steps: step.steps,
            }),
        });
    })
    .await;
    migration_pool.close().await;
    migrated.map_err(|error| {
        BootStop::failed(
            BootStage::Migrations,
            format!("Database migration failed: {error}"),
        )
    })?;
    let migrations_done = boot_start.elapsed();
    checkpoint(state)?;

    let (pool, write_pool) =
        backend::init_database_pools(&database_url)
            .await
            .map_err(|error| {
                BootStop::failed(
                    BootStage::Database,
                    format!("Failed to open database: {error}"),
                )
            })?;
    checkpoint(state)?;

    state.reached(BootStage::Backend);
    let container = backend::ServiceContainer::with_full_config(
        pool,
        write_pool,
        backend::ServiceContainerConfig {
            cache_ttl: Duration::from_secs(3600),
            event_capacity: 256,
            download_config: backend::DownloadManagerConfig::default(),
            api_config: backend::ApiServerConfig {
                bind_address: Ipv4Addr::LOCALHOST.to_string(),
                port: 0,
                enable_cors: true,
                body_limit: 10 * 1024 * 1024,
            },
            // This is the local-mode backend: an account still on its seeded
            // password is reachable only through auto-login sessions, so the
            // seeded password never signs in over the loopback API.
            local_desktop_mode: true,
            state_dir: Some(state.data_dir.clone()),
        },
    )
    .await
    .map(Arc::new)
    .map_err(|error| {
        BootStop::failed(
            BootStage::Backend,
            format!("Backend initialization failed: {error}"),
        )
    })?;
    replace_docker_output_folder(&container, state).await;
    container.apply_persisted_log_filter(&logging_config).await;
    container.set_logging_config(logging_config);

    // Publish the phase before the cancellation check. The exit path cancels
    // first and reads the phase second, so it either sees `Services` and waits
    // for this task to return, or this check returns before services start.
    boot_phase.send_replace(BootPhase::Services);
    checkpoint(state)?;

    state.reached(BootStage::Services);
    let initialized = guarded(BootStage::Services, async {
        container.initialize().await.map_err(|error| {
            BootStop::failed(
                BootStage::Services,
                format!("Service initialization failed: {error}"),
            )
        })
    })
    .await;
    // Hand the container to the exit path before inspecting the result: a
    // failed initialize may already have started actors and downloads.
    state.set_container(container.clone());
    initialized?;
    let services_done = boot_start.elapsed();
    checkpoint(state)?;

    container
        .start_api_server_on(listener, jwt_secret)
        .await
        .map_err(|error| {
            BootStop::failed(
                BootStage::ApiServer,
                format!("Failed to start API server: {error}"),
            )
        })?;
    // Before `ready`, so the session a page kept from an earlier run is already
    // tracked again (or revoked) when it makes a request.
    reconcile_local_desktop_sessions(state, &container).await;
    record_version(state).await;

    activity::spawn(state, &container);
    tracing::info!(
        opened_ms = opened.as_millis(),
        migrations_done_ms = migrations_done.as_millis(),
        services_done_ms = services_done.as_millis(),
        total_ms = boot_start.elapsed().as_millis(),
        "Desktop backend started"
    );
    Ok(())
}

/// Take the lease that keeps a second backend off the same database: another
/// copy of the app that got past the shell's single-instance lock, an older
/// version of it, or a standalone `rust-srec` server pointed at the same file.
async fn acquire_lease(
    state: &HostState,
    data_dir: &Path,
    database_url: &str,
) -> Result<backend::RuntimeLease, BootStop> {
    loop {
        let failure = match backend::RuntimeLease::acquire_for_database(database_url) {
            Ok(lease) => {
                host::clear_stopping(data_dir);
                return Ok(lease);
            }
            Err(error) => BootFailure::new(
                BootStage::Database,
                format!("Failed to acquire database lock: {error}"),
            ),
        };
        if failure.kind != BootFailureKind::DatabaseBusy
            || !host::another_host_is_stopping(data_dir)
        {
            return Err(BootStop::Failed(failure));
        }
        tokio::time::sleep(LEASE_RETRY_INTERVAL).await;
        checkpoint(state)?;
    }
}

/// Open the pool migrations run on. A database that is briefly locked, for
/// example by a backup tool, gets two more tries.
async fn open_migration_pool(
    database_url: &str,
) -> Result<backend::DbPool, impl std::fmt::Display + use<>> {
    let mut retry_count = 0_u32;
    loop {
        let result = backend::init_migration_pool(database_url).await;
        let should_retry = result.as_ref().is_err_and(|error| {
            classify_boot_failure(BootStage::Database, &error.to_string())
                == BootFailureKind::DatabaseBusy
                && retry_count < 2
        });
        if !should_retry {
            return result;
        }
        retry_count += 1;
        tokio::time::sleep(Duration::from_millis(250 * u64::from(retry_count))).await;
    }
}

/// The seeded output folder is the path inside the Docker image. Point it at a
/// folder of this computer unless the user has chosen one.
async fn replace_docker_output_folder(container: &backend::ServiceContainer, state: &HostState) {
    let mut global_config = match container.config_service().get_global_config().await {
        Ok(config) => config,
        Err(error) => {
            tracing::warn!(%error, "Failed to load global config");
            return;
        }
    };
    if !storage::is_docker_default(&global_config.output_folder) {
        return;
    }

    let output_dir = storage::default_recordings_folder(state);
    // The videos folder is only written to once the user has seen the first-run
    // page, which creates this one.
    if output_dir.starts_with(&state.data_dir)
        && let Err(error) = std::fs::create_dir_all(&output_dir)
    {
        tracing::warn!(%error, "Failed to create desktop output directory");
    }
    global_config.output_folder = output_dir.to_string_lossy().into_owned();
    if let Err(error) = container
        .config_service()
        .update_global_config(&global_config)
        .await
    {
        tracing::warn!(%error, "Failed to persist desktop output directory");
    }
}

/// Connection URL for the desktop's SQLite database.
///
/// `RuntimeLease::acquire_for_database` and SQLx both parse this URL with
/// `SqliteConnectOptions::from_str`, which strips the scheme, treats the first
/// `?` as the start of the parameters, and percent-decodes the rest as the file
/// name. Escaping `%` and `?` is therefore all it takes for the path to come
/// back unchanged, Windows verbatim (`\\?\`) and UNC prefixes included. The
/// scheme is always `sqlite://` because a bare `sqlite:` in front of a path
/// that starts with `//` would read as that longer scheme and lose the root.
fn desktop_database_url(data_dir: &Path) -> String {
    let db_path = storage::database_path(data_dir);
    let escaped = db_path
        .to_string_lossy()
        .replace('%', "%25")
        .replace('?', "%3F");
    format!("sqlite://{escaped}?mode=rwc")
}

fn load_or_create_jwt_secret(data_dir: &Path) -> io::Result<String> {
    let secret_path = data_dir.join("jwt_secret");

    if secret_path.exists() {
        let secret = std::fs::read_to_string(&secret_path)?.trim().to_string();
        if secret.len() < 32 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "JWT secret at '{}' is too short (need >= 32 chars)",
                    secret_path.display()
                ),
            ));
        }
        return Ok(secret);
    }

    let mut bytes = [0u8; 32];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut bytes);
    let secret = hex::encode(bytes);

    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(&secret_path)?;
    use std::io::Write;
    file.write_all(secret.as_bytes())?;
    file.sync_all()?;

    Ok(secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn database_url_reaches_a_data_dir_whose_name_needs_escaping() {
        // `?` cannot appear in a Windows file name.
        let dir_name = if cfg!(windows) {
            "acct 100%25 data"
        } else {
            "acct?1 100%25 data"
        };
        let base_dir = tempfile::tempdir().expect("create temp dir");
        let data_dir = base_dir.path().join(dir_name);
        std::fs::create_dir_all(&data_dir).expect("create data dir");

        let url = desktop_database_url(&data_dir);
        let lease =
            backend::RuntimeLease::acquire_for_database(&url).expect("acquire runtime lease");
        let contention = backend::RuntimeLease::acquire_for_database(&url)
            .err()
            .expect("second runtime lease should contend");
        assert_eq!(
            classify_boot_failure(BootStage::Database, &contention.to_string()),
            BootFailureKind::DatabaseBusy
        );

        let pool = backend::init_migration_pool(&url)
            .await
            .expect("open SQLite pool");
        pool.close().await;
        assert!(data_dir.join("srec.db").exists());
        drop(lease);
    }
}
