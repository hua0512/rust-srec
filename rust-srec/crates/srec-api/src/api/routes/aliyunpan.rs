//! `tickstep/aliyunpan` (Aliyun Drive) tool routes.
//!
//! Wrappers around the `aliyunpan` CLI so the web UI can probe status and
//! quota, drive the two-phase OAuth browser authorization flow, switch the
//! active drive space (backup vs resource library), and sign out.
//!
//! Because `aliyunpan` refreshes tokens and rewrites `aliyunpan_config.json`
//! on startup, mutating operations serialize behind [`aliyunpan::cli_lock`]
//! with `try_lock` (returning HTTP 409 when busy), while `/status` keeps
//! version probing lock-free and degrades cleanly to a direct config snapshot
//! when an upload is in flight.

use std::sync::Arc;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use tokio::sync::OwnedMutexGuard;

use super::{
    first_non_empty_line, non_empty_trimmed, private_response_headers, tool_account_proxy,
    tool_output_tail,
};
use crate::aliyunpan;
use crate::api::error::{ApiError, ApiResult};
use crate::api::extract::ApiJson;
use crate::api::server::AppState;

/// Per-probe timeout for `-v` / `who` / `quota`.
const STATUS_PROBE_TIMEOUT: Duration = Duration::from_secs(15);
/// Timeout for `drive <id>` and `logout -y`.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

/// Create the Aliyunpan tools router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/status", post(aliyunpan_status))
        .route("/login/start", post(aliyunpan_login_start))
        .route("/login/complete", post(aliyunpan_login_complete))
        .route("/login/cancel", post(aliyunpan_login_cancel))
        .route("/drive", post(aliyunpan_switch_drive))
        .route("/logout", post(aliyunpan_logout))
}

/// Binary/config-dir overrides shared by Aliyunpan tool endpoints. Both are
/// optional; resolution falls back to `ALIYUNPAN_PATH` and the CLI's default
/// config location.
#[derive(Debug, Default, serde::Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct AliyunPanToolRequest {
    pub binary_path: Option<String>,
    pub config_dir: Option<String>,
}

/// One Aliyun Drive space available to the signed-in account.
#[derive(Debug, Clone, serde::Serialize, utoipa::ToSchema)]
pub struct AliyunPanDriveInfo {
    pub drive_id: String,
    pub drive_name: String,
    /// Upstream drive tag (`"File"` for backup drive, `"Resource"` for resource library).
    pub drive_tag: String,
}

impl From<aliyunpan::AliyunDriveInfo> for AliyunPanDriveInfo {
    fn from(drive: aliyunpan::AliyunDriveInfo) -> Self {
        Self {
            drive_id: drive.drive_id,
            drive_name: drive.drive_name,
            drive_tag: drive.drive_tag,
        }
    }
}

/// Result of probing the `aliyunpan` binary, login session, drives, and quota.
#[derive(Debug, Default, serde::Serialize, utoipa::ToSchema)]
pub struct AliyunPanStatusResponse {
    /// Binary path after `ALIYUNPAN_PATH`/default resolution.
    pub resolved_binary_path: String,
    /// The binary spawned and reported a version.
    pub binary_ok: bool,
    pub version: Option<String>,
    /// True when an upload or login currently holds the CLI lock, so status
    /// was read from `aliyunpan_config.json` without querying live quota.
    pub busy: bool,
    pub logged_in: bool,
    pub user_id: Option<String>,
    pub nickname: Option<String>,
    pub active_drive_id: Option<String>,
    pub active_drive_name: Option<String>,
    pub drives: Vec<AliyunPanDriveInfo>,
    pub quota_used_bytes: Option<u64>,
    pub quota_total_bytes: Option<u64>,
    /// Why live account/quota queries failed (e.g. conflicting proxy setting).
    pub quota_error: Option<String>,
    /// Trimmed CLI output when a probe could not be parsed.
    pub detail: Option<String>,
}

impl AliyunPanStatusResponse {
    fn apply_snapshot(&mut self, snapshot: aliyunpan::AliyunConfigSnapshot) {
        if self.active_drive_name.is_none() {
            self.active_drive_name = snapshot.active_drive().map(|d| d.drive_name.clone());
        }
        if self.user_id.is_none() {
            self.user_id = snapshot.user_id;
        }
        if self.nickname.is_none() {
            self.nickname = snapshot.nickname;
        }
        if self.active_drive_id.is_none() {
            self.active_drive_id = snapshot.active_drive_id;
        }
        self.drives = snapshot
            .drives
            .into_iter()
            .map(AliyunPanDriveInfo::from)
            .collect();
    }

    async fn populate_offline_snapshot(&mut self, binary_path: &str, config_dir: Option<&str>) {
        let snapshot = aliyunpan::read_config_snapshot_async(binary_path, config_dir).await;
        self.logged_in = snapshot.is_logged_in();
        self.apply_snapshot(snapshot);
    }
}

/// Response from starting an interactive OAuth login session.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct AliyunPanLoginStartResponse {
    pub session_id: String,
    pub auth_url: String,
    pub expires_at_ms: i64,
}

/// Request naming a pending interactive OAuth login session.
#[derive(Debug, serde::Deserialize, utoipa::ToSchema)]
pub struct AliyunPanLoginSessionRequest {
    pub session_id: String,
}

/// Result of completing an interactive OAuth login session.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct AliyunPanLoginCompleteResponse {
    pub success: bool,
    pub user_id: Option<String>,
    pub nickname: Option<String>,
    pub active_drive_id: Option<String>,
    pub drives: Vec<AliyunPanDriveInfo>,
    pub message: String,
}

/// Result of cancelling a pending OAuth login session.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct AliyunPanLoginCancelResponse {
    pub cancelled: bool,
}

/// Request to switch the active default Aliyun Drive space.
#[derive(Debug, Default, serde::Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct AliyunPanSwitchDriveRequest {
    pub binary_path: Option<String>,
    pub config_dir: Option<String>,
    pub drive_id: String,
}

/// Result of switching the active default Aliyun Drive space.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct AliyunPanSwitchDriveResponse {
    pub success: bool,
    pub active_drive_id: Option<String>,
    pub active_drive_name: Option<String>,
    pub message: String,
}

/// Result of signing out of Aliyun Drive.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct AliyunPanLogoutResponse {
    pub success: bool,
    pub message: String,
}

fn map_tool_error(
    error: srec_core::CoreError,
    scrubber: &crate::proxies::OutputScrubber,
) -> ApiError {
    match error {
        srec_core::CoreError::Other(msg) => ApiError::new(
            StatusCode::BAD_GATEWAY,
            "TOOL_EXECUTION_FAILED",
            tool_output_tail(&scrubber.scrub(&msg)),
        ),
        other => ApiError::from(other),
    }
}

async fn run_connected_probe(
    binary_path: &str,
    config_dir: Option<&str>,
    proxy: &crate::proxies::ProxyTarget,
    subcommand: &str,
    lease: Arc<OwnedMutexGuard<()>>,
) -> crate::Result<aliyunpan::CliOutput> {
    let mut cmd = aliyunpan::connected_command(binary_path, config_dir, proxy).await?;
    cmd.arg(subcommand);
    aliyunpan::run_capture_guarded(cmd, None, STATUS_PROBE_TIMEOUT, lease)
        .await
        .map_err(crate::Error::from)
}

#[utoipa::path(
    post,
    path = "/api/tools/aliyunpan/status",
    tag = "tools",
    request_body = AliyunPanToolRequest,
    responses(
        (status = 200, description = "Binary, account, drive, and quota status", body = AliyunPanStatusResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn aliyunpan_status(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<AliyunPanToolRequest>,
) -> ApiResult<Json<AliyunPanStatusResponse>> {
    let binary_path = aliyunpan::resolve_binary_path(request.binary_path.as_deref());
    let config_dir = non_empty_trimmed(request.config_dir.as_deref());

    let mut response = AliyunPanStatusResponse {
        resolved_binary_path: binary_path.clone(),
        ..Default::default()
    };

    // Version check runs in an isolated ephemeral config dir: lock-free and offline.
    match aliyunpan::probe_version(&binary_path, STATUS_PROBE_TIMEOUT).await {
        Ok(output) if output.status.success() => {
            response.binary_ok = true;
            response.version = first_non_empty_line(&output.stdout);
        }
        Ok(output) => {
            response.detail = Some(tool_output_tail(&output.combined()));
            return Ok(Json(response));
        }
        Err(e) => {
            response.detail = Some(tool_output_tail(&e.to_string()));
            return Ok(Json(response));
        }
    }

    let Ok(guard) = aliyunpan::cli_lock().clone().try_lock_owned() else {
        response.busy = true;
        response
            .populate_offline_snapshot(&binary_path, config_dir)
            .await;
        return Ok(Json(response));
    };
    let lease = Arc::new(guard);

    // Inspect local `aliyunpan_config.json` before spawning `aliyunpan who`:
    // upstream `init()` unconditionally `MkdirAll`s `ALIYUNPAN_CONFIG_DIR` and
    // creates a `0755` config file, so skipping the live probe when no signed-in
    // account exists on disk keeps status reads side-effect-free.
    let disk_snapshot = aliyunpan::read_config_snapshot_async(&binary_path, config_dir).await;
    if !disk_snapshot.is_logged_in() {
        return Ok(Json(response));
    }

    let proxy = match tool_account_proxy(&state).await {
        Ok(proxy) => proxy,
        Err(error) => {
            response.logged_in = true;
            response.apply_snapshot(disk_snapshot);
            response.quota_error = Some(error.to_string());
            return Ok(Json(response));
        }
    };
    let scrubber = crate::proxies::OutputScrubber::for_target(&proxy);

    match run_connected_probe(&binary_path, config_dir, &proxy, "who", Arc::clone(&lease)).await {
        Ok(output) => {
            let combined = output.combined();
            if output.status.success()
                && let Some(account) = aliyunpan::parse_who(&output.stdout)
            {
                response.logged_in = true;
                if !account.user_id.is_empty() {
                    response.user_id = Some(account.user_id);
                }
                if !account.nickname.is_empty() {
                    response.nickname = Some(account.nickname);
                }
                response.active_drive_name = account.drive_name;
            } else if aliyunpan::is_hard_relogin_line(&combined) {
                response.logged_in = false;
                response.detail = Some(tool_output_tail(&scrubber.scrub(&combined)));
                return Ok(Json(response));
            } else {
                // Account exists on disk and no hard refresh-token revocation
                // was reported; surface disk metadata alongside the transient
                // probe error so network blips do not masquerade as logged out.
                response.logged_in = true;
                response.apply_snapshot(disk_snapshot);
                let detail = tool_output_tail(&scrubber.scrub(&combined));
                response.quota_error = Some(if detail.is_empty() {
                    format!(
                        "aliyunpan who exited with status {}",
                        output.status.code().unwrap_or(-1)
                    )
                } else {
                    detail
                });
                return Ok(Json(response));
            }
        }
        Err(error) => {
            response.logged_in = true;
            response.apply_snapshot(disk_snapshot);
            response.quota_error = Some(tool_output_tail(&scrubber.scrub(&error.to_string())));
            return Ok(Json(response));
        }
    }

    if response.logged_in {
        let snapshot = aliyunpan::read_config_snapshot_async(&binary_path, config_dir).await;
        response.apply_snapshot(if snapshot.is_logged_in() {
            snapshot
        } else {
            disk_snapshot
        });

        match run_connected_probe(
            &binary_path,
            config_dir,
            &proxy,
            "quota",
            Arc::clone(&lease),
        )
        .await
        {
            Ok(output) => match aliyunpan::parse_quota(&output.stdout) {
                Some(quota) => {
                    response.quota_used_bytes = Some(quota.used_bytes);
                    response.quota_total_bytes = Some(quota.total_bytes);
                }
                None => {
                    response.quota_error =
                        Some(tool_output_tail(&scrubber.scrub(&output.combined())));
                }
            },
            Err(error) => {
                response.quota_error = Some(tool_output_tail(&scrubber.scrub(&error.to_string())));
            }
        }
    }

    Ok(Json(response))
}

#[utoipa::path(
    post,
    path = "/api/tools/aliyunpan/login/start",
    tag = "tools",
    request_body = AliyunPanToolRequest,
    responses(
        (status = 200, description = "Interactive OAuth login session started", body = AliyunPanLoginStartResponse),
        (status = 409, description = "Another Aliyunpan upload or login is already in progress", body = crate::api::error::ApiErrorResponse),
        (status = 502, description = "aliyunpan failed to start or timed out", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
#[tracing::instrument(skip_all)]
pub async fn aliyunpan_login_start(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<AliyunPanToolRequest>,
) -> ApiResult<(HeaderMap, Json<AliyunPanLoginStartResponse>)> {
    let binary_path = aliyunpan::resolve_binary_path(request.binary_path.as_deref());
    let config_dir = non_empty_trimmed(request.config_dir.as_deref());
    let proxy = tool_account_proxy(&state).await?;
    let scrubber = crate::proxies::OutputScrubber::for_target(&proxy);

    let session = aliyunpan::start_login(&binary_path, config_dir, &proxy)
        .await
        .map_err(|error| map_tool_error(error, &scrubber))?;
    Ok((
        private_response_headers(),
        Json(AliyunPanLoginStartResponse {
            session_id: session.session_id,
            auth_url: session.auth_url,
            expires_at_ms: session.expires_at_ms,
        }),
    ))
}

#[utoipa::path(
    post,
    path = "/api/tools/aliyunpan/login/complete",
    tag = "tools",
    request_body = AliyunPanLoginSessionRequest,
    responses(
        (status = 200, description = "Login completion result (success flag inside)", body = AliyunPanLoginCompleteResponse),
        (status = 400, description = "Empty session_id", body = crate::api::error::ApiErrorResponse),
        (status = 404, description = "Login session not found or expired", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
#[tracing::instrument(skip_all)]
pub async fn aliyunpan_login_complete(
    ApiJson(request): ApiJson<AliyunPanLoginSessionRequest>,
) -> ApiResult<(HeaderMap, Json<AliyunPanLoginCompleteResponse>)> {
    let session_id = request.session_id.trim();
    if session_id.is_empty() {
        return Err(ApiError::validation("session_id is required"));
    }
    let outcome = match aliyunpan::complete_login(session_id).await {
        Ok(outcome) => outcome,
        Err(srec_core::CoreError::Other(msg)) => {
            return Ok((
                private_response_headers(),
                Json(AliyunPanLoginCompleteResponse {
                    success: false,
                    user_id: None,
                    nickname: None,
                    active_drive_id: None,
                    drives: Vec::new(),
                    message: tool_output_tail(&msg),
                }),
            ));
        }
        Err(other) => return Err(ApiError::from(other)),
    };
    Ok((
        private_response_headers(),
        Json(AliyunPanLoginCompleteResponse {
            success: outcome.success,
            user_id: outcome.user_id,
            nickname: outcome.nickname,
            active_drive_id: outcome.active_drive_id,
            drives: outcome
                .drives
                .into_iter()
                .map(AliyunPanDriveInfo::from)
                .collect(),
            message: tool_output_tail(&outcome.message),
        }),
    ))
}

#[utoipa::path(
    post,
    path = "/api/tools/aliyunpan/login/cancel",
    tag = "tools",
    request_body = AliyunPanLoginSessionRequest,
    responses(
        (status = 200, description = "Pending login session cancellation result", body = AliyunPanLoginCancelResponse),
        (status = 400, description = "Empty session_id", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn aliyunpan_login_cancel(
    ApiJson(request): ApiJson<AliyunPanLoginSessionRequest>,
) -> ApiResult<Json<AliyunPanLoginCancelResponse>> {
    let session_id = request.session_id.trim();
    if session_id.is_empty() {
        return Err(ApiError::validation("session_id is required"));
    }
    let cancelled = aliyunpan::cancel_login(session_id).await;
    Ok(Json(AliyunPanLoginCancelResponse { cancelled }))
}

#[utoipa::path(
    post,
    path = "/api/tools/aliyunpan/drive",
    tag = "tools",
    request_body = AliyunPanSwitchDriveRequest,
    responses(
        (status = 200, description = "Drive switch result (success flag inside)", body = AliyunPanSwitchDriveResponse),
        (status = 400, description = "Empty drive_id", body = crate::api::error::ApiErrorResponse),
        (status = 409, description = "An upload or login is using Aliyunpan", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn aliyunpan_switch_drive(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<AliyunPanSwitchDriveRequest>,
) -> ApiResult<Json<AliyunPanSwitchDriveResponse>> {
    let drive_id = request.drive_id.trim();
    if drive_id.is_empty() {
        return Err(ApiError::validation("drive_id is required"));
    }
    let binary_path = aliyunpan::resolve_binary_path(request.binary_path.as_deref());
    let config_dir = non_empty_trimmed(request.config_dir.as_deref());
    let proxy = tool_account_proxy(&state).await?;
    let scrubber = crate::proxies::OutputScrubber::for_target(&proxy);

    let Ok(guard) = aliyunpan::cli_lock().clone().try_lock_owned() else {
        return Err(ApiError::conflict(
            "Aliyunpan is busy (an upload or login is in progress); try again later",
        ));
    };
    let lease = Arc::new(guard);

    let mut cmd = match aliyunpan::connected_command(&binary_path, config_dir, &proxy).await {
        Ok(cmd) => cmd,
        Err(srec_core::CoreError::Other(msg)) => {
            return Ok(Json(AliyunPanSwitchDriveResponse {
                success: false,
                active_drive_id: None,
                active_drive_name: None,
                message: tool_output_tail(&scrubber.scrub(&msg)),
            }));
        }
        Err(other) => return Err(ApiError::from(other)),
    };
    cmd.args(["drive", drive_id]);
    let output = match aliyunpan::run_capture_guarded(
        cmd,
        None,
        COMMAND_TIMEOUT,
        Arc::clone(&lease),
    )
    .await
    {
        Ok(output) => output,
        Err(srec_core::CoreError::Other(msg)) => {
            return Ok(Json(AliyunPanSwitchDriveResponse {
                success: false,
                active_drive_id: None,
                active_drive_name: None,
                message: tool_output_tail(&scrubber.scrub(&msg)),
            }));
        }
        Err(other) => return Err(ApiError::from(other)),
    };
    let combined = scrubber.scrub(&output.combined());
    let success = output.status.success() && combined.contains(aliyunpan::DRIVE_SWITCH_MARKER);

    let (active_drive_id, active_drive_name) = if success {
        let snapshot = aliyunpan::read_config_snapshot_async(&binary_path, config_dir).await;
        let name = snapshot
            .active_drive()
            .map(|d| d.drive_name.clone())
            .or_else(|| {
                snapshot
                    .drives
                    .iter()
                    .find(|d| d.drive_id == drive_id)
                    .map(|d| d.drive_name.clone())
            });
        let id = snapshot
            .active_drive_id
            .unwrap_or_else(|| drive_id.to_owned());
        (Some(id), name)
    } else {
        (None, None)
    };

    Ok(Json(AliyunPanSwitchDriveResponse {
        success,
        active_drive_id,
        active_drive_name,
        message: tool_output_tail(&combined),
    }))
}

#[utoipa::path(
    post,
    path = "/api/tools/aliyunpan/logout",
    tag = "tools",
    request_body = AliyunPanToolRequest,
    responses(
        (status = 200, description = "Logout attempt result (success flag inside)", body = AliyunPanLogoutResponse),
        (status = 409, description = "An upload or login is using Aliyunpan", body = crate::api::error::ApiErrorResponse)
    ),
    security(("bearer_auth" = []))
)]
pub async fn aliyunpan_logout(
    ApiJson(request): ApiJson<AliyunPanToolRequest>,
) -> ApiResult<Json<AliyunPanLogoutResponse>> {
    let binary_path = aliyunpan::resolve_binary_path(request.binary_path.as_deref());
    let config_dir = non_empty_trimmed(request.config_dir.as_deref());

    let Ok(guard) = aliyunpan::cli_lock().clone().try_lock_owned() else {
        return Err(ApiError::conflict(
            "Aliyunpan is busy (an upload or login is in progress); try again later",
        ));
    };
    let lease = Arc::new(guard);

    match aliyunpan::clear_local_session(&binary_path, config_dir, &lease).await {
        Ok(true) => Ok(Json(AliyunPanLogoutResponse {
            success: true,
            message: "Signed out of Aliyun Drive".to_owned(),
        })),
        Ok(false) => Ok(Json(AliyunPanLogoutResponse {
            success: true,
            message: "No Aliyun Drive account was signed in".to_owned(),
        })),
        Err(srec_core::CoreError::Other(msg)) => Ok(Json(AliyunPanLogoutResponse {
            success: false,
            message: tool_output_tail(&msg),
        })),
        Err(other) => Err(ApiError::from(other)),
    }
}
