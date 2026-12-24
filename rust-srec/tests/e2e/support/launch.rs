//! Serving a backend on a migrated database: the last step of every start,
//! a restart on an app's own data directory, an app whose download manager
//! uses settings other than the defaults, and an app without authentication.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rust_srec::api::bootstrap::ApiServerHost;
use rust_srec::backend::{
    self, ApiServerConfig, DownloadManagerConfig, ServiceContainer, ServiceContainerConfig,
};

use tempfile::TempDir;
use tokio::sync::OnceCell;

use super::seed::Seed;
use super::{
    ConnectRecorder, DataDir, JWT_SECRET, SHUTDOWN_GRACE_PERIOD, SHUTDOWN_TIMEOUT, TestApp,
    database_url, http_client, logging,
};

/// The data directory of a [`BackendProcess`], in that process only.
pub(super) const PROCESS_DATA_DIR_ENV: &str = "RUST_SREC_E2E_PROCESS_DATA_DIR";
/// The rows a [`BackendProcess`] adds to its database before it starts.
const PROCESS_ROWS_ENV: &str = "RUST_SREC_E2E_PROCESS_ROWS";

/// How the API server authenticates its callers.
#[derive(Clone, Copy)]
pub(super) enum Authentication {
    /// JWT sessions and API keys, signed with [`JWT_SECRET`].
    Jwt,
    /// None, as `AUTH_DISABLED=true` on a loopback address serves it.
    Disabled,
}

/// Build, initialize and serve a backend on the migrated database at
/// `database_url`, storing runtime state under `state_dir` and recording into
/// `output_dir`.
pub(super) async fn serve(
    database_url: &str,
    state_dir: &Path,
    output_dir: &Path,
    downloads: DownloadManagerConfig,
    authentication: Authentication,
) -> (Arc<ServiceContainer>, SocketAddr) {
    // Cadences the scenarios wait on, shortened from their production
    // seconds so a retry or a revoked socket settles well within `WAIT`.
    rust_srec::pipeline::override_retry_sweep_interval(Duration::from_millis(250));
    rust_srec::override_socket_revalidation_interval(Duration::from_millis(250));
    // The production platform rate (about one request a second, shared by
    // every streamer on the platform) would pace checks the seeds schedule
    // every 200 ms.
    rust_srec::credentials::override_platform_rate_limit(1_000.0);
    let (pool, write_pool) = backend::init_database_pools(database_url)
        .await
        .expect("open the runtime pools");

    let api_config = ApiServerConfig {
        bind_address: "127.0.0.1".to_string(),
        port: 0,
        enable_cors: true,
        body_limit: 10 * 1024 * 1024,
    };
    let container = ServiceContainer::with_full_config(
        pool,
        write_pool,
        ServiceContainerConfig {
            cache_ttl: Duration::from_secs(3600),
            event_capacity: 256,
            download_config: downloads,
            api_config: api_config.clone(),
            local_desktop_mode: false,
            state_dir: Some(state_dir.to_path_buf()),
        },
    )
    .await
    .expect("build the service container");
    let container = Arc::new(container);

    let config = container.config_service();
    let mut global = config
        .get_global_config()
        .await
        .expect("read the global config");
    global.output_folder = output_dir.to_string_lossy().into_owned();
    config
        .update_global_config(&global)
        .await
        .expect("point recordings at the test output directory");

    let logging = logging();
    container.apply_persisted_log_filter(&logging).await;
    container.set_logging_config(logging);
    container.initialize().await.expect("initialize services");
    let address = match authentication {
        Authentication::Jwt => container
            .start_api_server_bound_with_jwt_secret(JWT_SECRET.to_string())
            .await
            .expect("start the API server"),
        // The server the backend starts when `AUTH_DISABLED` is set, served
        // from the same runtime without reading the environment.
        Authentication::Disabled => ApiServerHost::new(api_config, false)
            .expect("read the API host settings")
            .bind_and_spawn_api_server_for_tests(
                container.api_runtime().expect("build the API runtime"),
                None,
                "API shutdown bridge",
                "API server",
            )
            .await
            .expect("start the API server without authentication"),
    };
    (container, address)
}

impl TestApp {
    /// Like [`Self::start_with`], with `downloads` as the download manager's
    /// settings, for its circuit breaker, which reads them once at startup.
    pub async fn start_with_downloads(seed: Seed, downloads: DownloadManagerConfig) -> Self {
        let dead_end = ConnectRecorder::start().await;
        let sql = seed.sql(&dead_end);
        Self::boot(&sql, Some(dead_end), true, downloads, Authentication::Jwt).await
    }

    /// Like [`Self::start`], serving the API without authentication: every
    /// route answers callers without a credential, and the browser-origin
    /// guard and the allowlist from `API_CORS_ORIGINS` (its default, since
    /// the suite never sets it) apply instead. [`Self::admin`] does not work
    /// in this app.
    pub async fn start_without_auth() -> Self {
        Self::boot(
            "",
            None,
            true,
            DownloadManagerConfig::default(),
            Authentication::Disabled,
        )
        .await
    }

    /// Shut the backend down and start a new one on the same data directory,
    /// as restarting the process does: the database, the recordings and
    /// every setting stay, everything held in memory is rebuilt from them.
    /// The new backend runs the migrations on the existing database, listens
    /// on a new port and uses the default download manager settings; the
    /// admin session and the dead-end proxy carry over.
    pub async fn restart(self) -> Self {
        self.restart_with(|| async {}).await
    }

    /// Like [`Self::restart`], running `between` after the old backend has
    /// shut down and before the new one starts.
    pub async fn restart_with<F, Fut>(self, between: F) -> Self
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let Self {
            base_url: _,
            database_url,
            client,
            container,
            admin,
            output_dir,
            dead_end,
            data_dir,
        } = self;
        container
            .shutdown_with_hard_cap(SHUTDOWN_GRACE_PERIOD, SHUTDOWN_TIMEOUT)
            .await
            .expect("backend shutdown failed");
        drop(container);

        between().await;

        let (container, base_url) =
            serve_existing(&database_url, data_dir.path(), &output_dir).await;
        Self {
            base_url,
            database_url,
            client,
            container,
            admin,
            output_dir,
            dead_end,
            data_dir,
        }
    }
}

/// Migrate and serve the database an earlier backend left at `database_url`,
/// and return the new backend with its base URL.
async fn serve_existing(
    database_url: &str,
    state_dir: &Path,
    output_dir: &Path,
) -> (Arc<ServiceContainer>, String) {
    let migration_pool = backend::init_migration_pool(database_url)
        .await
        .expect("open the migration pool");
    rust_srec::services::legacy_upgrade::run_migrations_with_environment_proxy(
        &migration_pool,
        false,
    )
    .await
    .expect("run migrations");
    migration_pool.close().await;
    let (container, address) = serve(
        database_url,
        state_dir,
        output_dir,
        DownloadManagerConfig::default(),
        Authentication::Jwt,
    )
    .await;
    (container, format!("http://{address}"))
}

/// A [`Seed::live`] backend in a process of its own, so that a test can kill
/// it: nothing in it gets to run, as after a crash or a power cut.
///
/// The process is this test binary running the same test again, which hands
/// over to [`Self::serve_if_requested`] first.
pub struct BackendProcess {
    child: KilledOnDrop,
    data_dir: TempDir,
}

struct KilledOnDrop(std::process::Child);

impl Drop for KilledOnDrop {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

impl BackendProcess {
    /// Start the backend with `rows` added to its database. `test` is the
    /// full name of the calling test.
    pub fn start(test: &str, rows: &str) -> Self {
        let data_dir = tempfile::tempdir().expect("create the test data directory");
        let child = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", test, "--nocapture"])
            .env(PROCESS_DATA_DIR_ENV, data_dir.path())
            .env(PROCESS_ROWS_ENV, rows)
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("start the backend process");
        Self {
            child: KilledOnDrop(child),
            data_dir,
        }
    }

    /// In the process [`Self::start`] launched, serve the backend until the
    /// process is killed; in the test itself, return at once.
    pub async fn serve_if_requested() {
        let Ok(rows) = std::env::var(PROCESS_ROWS_ENV) else {
            return;
        };
        super::fake_platform::register();
        let _app = TestApp::start_with(Seed::live().rows(&rows)).await;
        std::future::pending::<()>().await;
    }

    pub fn output_dir(&self) -> std::path::PathBuf {
        self.data_dir.path().join("output")
    }

    /// Kill the process, then start a backend on what it left behind.
    pub async fn kill_and_restart(self) -> TestApp {
        let Self { child, data_dir } = self;
        drop(child);
        let data_dir = DataDir::from(data_dir);
        backend::install_rustls_provider();
        let database_url = database_url(data_dir.path());
        let output_dir = data_dir.path().join("output");
        let (container, base_url) =
            serve_existing(&database_url, data_dir.path(), &output_dir).await;
        TestApp {
            base_url,
            database_url,
            client: http_client(),
            container,
            admin: OnceCell::new(),
            output_dir,
            dead_end: None,
            data_dir,
        }
    }
}
