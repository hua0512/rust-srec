//! Health endpoints: caller rules and the JSON their consumers (the frontend,
//! Docker healthchecks, the Watchtower pre-update hook) read.

use reqwest::StatusCode;
use reqwest::header::AUTHORIZATION;
use serde_json::{Value, json};

use crate::support::{Response, TestApp, WAIT, eventually};

const STATUSES: [&str; 4] = ["healthy", "degraded", "unhealthy", "unknown"];

/// Wait until the background refresh has published a populated snapshot.
async fn populated_health(app: &TestApp, token: &str) -> Response {
    eventually(WAIT, "a populated health snapshot", || async {
        let response = app.get("/api/health", token).await;
        let populated = response.status == StatusCode::OK
            && response.body["status"] != "unknown"
            && response.body["components"]
                .as_array()
                .is_some_and(|components| !components.is_empty());
        populated.then_some(response)
    })
    .await
}

/// `/ready` answers from the same snapshot as `/api/health`.
async fn assert_ready_matches(app: &TestApp, token: &str, overall: &Value) {
    let ready = app.get("/api/health/ready", token).await;
    if overall == "healthy" || overall == "degraded" {
        assert_eq!(
            (ready.status, ready.text.as_str()),
            (StatusCode::OK, "ready")
        );
    } else {
        assert_eq!(
            (ready.status, ready.text.as_str()),
            (StatusCode::SERVICE_UNAVAILABLE, "not ready"),
            "overall status {overall}"
        );
    }
}

/// Anonymous callers are refused by the sweep in
/// `auth::anonymous_callers_get_401_on_every_route_except_the_public_ones`.
#[tokio::test]
async fn health_reports_every_core_component_to_admins_and_read_only_keys() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let health = populated_health(&app, &token).await;
    let body = &health.body;
    assert!(
        STATUSES.contains(&body["status"].as_str().unwrap_or_default()),
        "{}",
        health.text
    );
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert!(body["uptime_secs"].is_u64());
    assert!(body["cpu_usage"].is_number());
    assert!(body["memory_usage"].is_number());
    assert_eq!(body["capabilities"], json!([]));
    assert!(body.get("license").is_none(), "{body}");
    let components = body["components"].as_array().expect("components");
    for name in [
        "database",
        "download_manager",
        "pipeline_manager",
        "scheduler",
    ] {
        let component = components
            .iter()
            .find(|component| component["name"] == name)
            .unwrap_or_else(|| panic!("{name} missing from {}", health.text));
        assert_eq!(component["status"], "healthy", "{component}");
    }
    let database = components
        .iter()
        .find(|component| component["name"] == "database")
        .expect("database component");
    assert!(database.get("disk").is_none(), "{database}");
    assert_ready_matches(&app, &token, &body["status"]).await;

    // The output folder's disk component carries its capacity.
    let disk = eventually(WAIT, "the output disk's capacity", || async {
        let health = app.get("/api/health", &token).await.ok();
        health["components"]
            .as_array()?
            .iter()
            .find(|component| {
                component["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("disk:"))
                    && component["disk"].is_object()
            })
            .map(|component| component["disk"].clone())
    })
    .await;
    assert!(
        disk["mount_point"]
            .as_str()
            .is_some_and(|mount| !mount.is_empty()),
        "{disk}"
    );
    let total = disk["total_bytes"].as_u64().expect("total_bytes");
    let available = disk["available_bytes"].as_u64().expect("available_bytes");
    assert!(total > 0 && available <= total, "{disk}");
    assert_eq!(
        disk["used_bytes"].as_u64(),
        Some(total - available),
        "{disk}"
    );

    // Read-only keys may monitor health.
    let read_key = app.create_api_key(&token, "monitor", "read_only").await.raw;
    let health = app
        .get("/api/health", &read_key)
        .await
        .expect_status(StatusCode::OK);
    assert_ready_matches(&app, &read_key, &health.body["status"]).await;

    app.shutdown().await;
}

#[tokio::test]
async fn liveness_and_idle_are_public_and_idle_reports_processing_jobs() {
    let app = TestApp::start().await;

    let get_public = |path: &'static str, authorization: Option<&'static str>| {
        let app = &app;
        async move {
            let mut request = app.client().get(app.url(path));
            if let Some(value) = authorization {
                request = request.header(AUTHORIZATION, value);
            }
            TestApp::read(request.send().await.expect("send the request")).await
        }
    };

    // Docker healthchecks call this without, or with a stale, credential.
    for authorization in [None, Some("Bearer not-a-token"), Some("Basic x")] {
        let live = get_public("/api/health/live", authorization)
            .await
            .expect_status(StatusCode::OK);
        let body = live.body.as_object().expect("liveness body");
        assert_eq!(body.len(), 2, "{}", live.text);
        assert_eq!(body["status"], "alive");
        assert!(body["uptime_secs"].is_u64());

        let idle = get_public("/api/health/idle", authorization)
            .await
            .expect_status(StatusCode::OK);
        assert_eq!(
            idle.body,
            json!({
                "idle": true,
                "active_recordings": 0,
                "pending_recordings": 0,
                "processing_jobs": 0,
            })
        );
    }

    app.run_sql(
        "INSERT INTO job(id, job_type, status, config, state, created_at, updated_at) \
         VALUES ('e2e-busy', 'e2e_unclaimed', 'PROCESSING', '{}', '{}', 0, 0)",
    )
    .await;
    for status in ["PROCESSING", "PENDING", "COMPLETED", "FAILED", "CANCELLED"] {
        app.run_sql(&format!(
            "UPDATE job SET status = '{status}' WHERE id = 'e2e-busy'"
        ))
        .await;
        let busy = status == "PROCESSING";
        let response = get_public("/api/health/idle", None)
            .await
            .expect_status(if busy {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::OK
            });
        assert_eq!(
            response.body,
            json!({
                "idle": !busy,
                "active_recordings": 0,
                "pending_recordings": 0,
                "processing_jobs": u8::from(busy),
            }),
            "{status}"
        );
    }

    app.shutdown().await;
}
