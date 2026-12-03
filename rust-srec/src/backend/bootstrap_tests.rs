use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::api::auth_service::{AuthConfig, AuthService};
use crate::api::auth_store::{
    SqlxApiKeyRepository, SqlxRefreshTokenRepository, SqlxUserRepository,
};
use crate::api::bootstrap::{ApiServerHost, build_api_state};
use crate::api::jwt::JwtService;
use crate::api::rate_limit::LoginRateLimiter;
use crate::api::server::ApiServerConfig;
use crate::backend::{ServiceContainer, ServiceContainerConfig};

/// The served API keys failed logins by the connection's peer address.
/// The router must be served with its connect info for `ClientIp` to see
/// that address; without it the per-address budget silently never
/// applies and one client can spread Argon2 work over any number of
/// usernames. An address budget of one makes the second failure, under
/// another username, the throttled one. The end-to-end suite cannot
/// reach this: the default budget is 100 failures, each a slow Argon2
/// verification.
#[tokio::test]
async fn the_served_api_budgets_failed_logins_per_peer_address() {
    let directory = tempfile::tempdir().unwrap();
    let (container, pool) = served_test_container(directory.path(), false, None).await;
    assert_eq!(container.state_dir(), None);
    let runtime = container.api_runtime().unwrap();
    assert_eq!(runtime.state_dir(), None);
    assert_eq!(build_api_state(runtime, None).state_dir(), None);
    let auth = AuthService::new(
        Arc::new(SqlxUserRepository::new(pool.clone(), pool.clone())),
        Arc::new(SqlxRefreshTokenRepository::new(pool.clone(), pool.clone())),
        Arc::new(SqlxApiKeyRepository::new(pool.clone(), pool)),
        Arc::new(
            JwtService::new(
                "client-ip-test-secret-with-enough-entropy",
                "rust-srec",
                "rust-srec-api",
                None,
            )
            .unwrap(),
        ),
        AuthConfig::default(),
    )
    .with_login_rate_limiter(LoginRateLimiter::new(5, 1, Duration::from_secs(60), 8));
    let host = ApiServerHost::new(test_api_config(), false).unwrap();
    let address = host
        .bind_and_spawn_api_server_for_tests(
            container.api_runtime().unwrap(),
            Some(Arc::new(auth)),
            "test bridge",
            "test server",
        )
        .await
        .unwrap();

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let mut statuses = Vec::new();
    for username in ["alice", "bob"] {
        let response = client
            .post(format!("http://{address}/api/auth/login"))
            .json(&serde_json::json!({ "username": username, "password": "wrong-password-1" }))
            .send()
            .await
            .unwrap();
        statuses.push(response.status());
    }
    assert_eq!(
        statuses,
        [
            reqwest::StatusCode::UNAUTHORIZED,
            reqwest::StatusCode::TOO_MANY_REQUESTS
        ]
    );
    container.cancellation_token.cancel();
}

/// The desktop shell builds its container with local desktop mode on.
/// The served login must then answer the seeded `admin` / `admin123!`
/// exactly like a wrong password, and desktop-to-desktop backup restore must
/// still allow importing a password-free desktop export carrying `admin` with
/// `must_change_password = true`, which only holds if `ServiceContainer`
/// wires `local_desktop_mode` to both `AuthService` and `ConfigBackupPort`.
#[tokio::test]
async fn local_desktop_mode_reaches_the_served_login() {
    let directory = tempfile::tempdir().unwrap();
    let state_dir = directory.path().join("state");
    let (container, _pool) =
        served_test_container(directory.path(), true, Some(state_dir.clone())).await;
    assert_eq!(container.state_dir(), Some(state_dir.as_path()));
    let runtime = container.api_runtime().unwrap();
    assert_eq!(runtime.state_dir(), Some(state_dir.as_path()));
    assert_eq!(
        build_api_state(runtime, None).state_dir(),
        Some(state_dir.as_path())
    );

    let address = container
        .start_api_server_bound_with_jwt_secret(
            "local-desktop-mode-test-secret-with-entropy".to_owned(),
        )
        .await
        .unwrap();

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let mut answers = Vec::new();
    for password in ["admin123!", "wrong-password-1"] {
        let response = client
            .post(format!("http://{address}/api/auth/login"))
            .json(&serde_json::json!({ "username": "admin", "password": password }))
            .send()
            .await
            .unwrap();
        answers.push((response.status(), response.text().await.unwrap()));
    }
    assert_eq!(answers[0].0, reqwest::StatusCode::UNAUTHORIZED);
    assert_eq!(answers[0], answers[1]);

    // Exporting and restoring back onto the same local desktop backend with
    // `include_users: true` remains allowed even while `admin` still has
    // `must_change_password = true`.
    let (_username, desktop_session) = container.issue_local_desktop_session().await.unwrap();
    let exported = client
        .get(format!("http://{address}/api/config/backup/export"))
        .bearer_auth(&desktop_session.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(exported.status(), reqwest::StatusCode::OK);
    let desktop_bundle: serde_json::Value = exported.json().await.unwrap();
    assert_eq!(desktop_bundle["users"][0]["username"], "admin");
    assert_eq!(desktop_bundle["users"][0]["must_change_password"], true);

    let desktop_restore = client
        .post(format!("http://{address}/api/config/backup/import"))
        .bearer_auth(&desktop_session.access_token)
        .json(&serde_json::json!({
            "config": desktop_bundle,
            "mode": "merge",
            "include_users": true,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(desktop_restore.status(), reqwest::StatusCode::OK);
    container.cancellation_token.cancel();
}

fn test_api_config() -> ApiServerConfig {
    ApiServerConfig {
        bind_address: "127.0.0.1".to_owned(),
        port: 0,
        enable_cors: false,
        body_limit: 1024 * 1024,
    }
}

/// A backend container on a fresh in-memory database, ready to start the API
/// on an ephemeral loopback port.
async fn served_test_container(
    log_dir: &Path,
    local_desktop_mode: bool,
    state_dir: Option<PathBuf>,
) -> (ServiceContainer, sqlx::SqlitePool) {
    let pool = crate::database::init_pool_with_size("sqlite::memory:", 1)
        .await
        .unwrap();
    crate::database::run_migrations(&pool).await.unwrap();
    let container = ServiceContainer::with_full_config(
        pool.clone(),
        pool.clone(),
        ServiceContainerConfig {
            cache_ttl: Duration::from_secs(60),
            event_capacity: 8,
            download_config: crate::downloader::DownloadManagerConfig::default(),
            pipeline_config: crate::pipeline::PipelineManagerConfig::default(),
            api_config: test_api_config(),
            local_desktop_mode,
            state_dir,
        },
    )
    .await
    .unwrap();
    let (logging, _layer) = crate::logging::LoggingConfig::for_route_tests(log_dir.to_path_buf());
    assert!(container.logging_config.set(Arc::new(logging)).is_ok());
    (container, pool)
}
