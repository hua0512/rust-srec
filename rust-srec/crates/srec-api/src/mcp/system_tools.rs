//! System diagnostics and URL parsing MCP tools.
//!
//! `system_health` reads `HealthChecker::current` directly instead of going
//! through `api::routes::health::health_check`, because that handler
//! re-validates a JWT bearer header (it lives on the public router) while
//! MCP requests were already authenticated by `AuthLayer::mcp`.

use axum::extract::{FromRef, State};
use rmcp::{
    ErrorData, RoleServer,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock},
    schemars,
    service::RequestContext,
    tool, tool_router,
};

use super::{SrecMcpServer, tool_json};
use crate::api::extract::ApiJson;
use crate::api::models::{ComponentHealth, HealthResponse, ParseUrlRequest};
use crate::api::routes::parse::{self, ParseRouteState};

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct ParseUrlParams {
    /// Live room or video page URL to extract stream info from
    pub url: String,
    /// Optional raw cookies for authenticated extraction; mutually exclusive
    /// with `credential_id`
    pub cookies: Option<String>,
    /// Optional ID of a saved account (credential profile) to extract with;
    /// mutually exclusive with `cookies`
    pub credential_id: Option<String>,
}

#[tool_router(router = system_tools, vis = "pub(crate)")]
impl SrecMcpServer {
    #[tool(
        name = "system_health",
        description = "Get server health: overall status, uptime, per-component health, CPU and memory usage.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    pub async fn system_health(&self) -> Result<CallToolResult, ErrorData> {
        let uptime = self.app_state.start_time.elapsed().as_secs();
        let system_health = self.app_state.health_checker.current();
        let components: Vec<ComponentHealth> = system_health
            .components
            .iter()
            .map(|(name, health)| ComponentHealth {
                name: name.clone(),
                status: health.status.to_string(),
                message: health.message.clone(),
                last_check: health.last_check.clone(),
                check_duration_ms: health.check_duration_ms,
                disk: health.disk.clone(),
            })
            .collect();
        let response = HealthResponse {
            status: system_health.status.to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            uptime_secs: uptime,
            components,
            cpu_usage: system_health.cpu_usage,
            memory_usage: system_health.memory_usage,
            capabilities: crate::api::routes::health::active_capabilities(),
            // MCP `system_health` is callable with read-only API keys and by
            // LLM clients, so license metadata (subscription/expiry details)
            // is never exposed here.
            license: None,
        };
        Ok(CallToolResult::success(vec![ContentBlock::json(
            &response,
        )?]))
    }

    #[tool(
        name = "parse_url",
        description = "Parse a live room URL and extract stream metadata (title, live status, available qualities/streams). Makes an outbound request to the platform and requires a full-access API key.",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    pub async fn parse_url_tool(
        &self,
        Parameters(params): Parameters<ParseUrlParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        self.require_full_access(&context)?;
        let state = ParseRouteState::from_ref(&self.app_state);
        let request = ParseUrlRequest {
            credential_id: params.credential_id,
            url: params.url,
            cookies: params.cookies,
            headers: None,
            format: None,
        };
        let identity = context
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| {
                parts
                    .extensions
                    .get::<crate::api::auth_service::AuthPrincipal>()
            })
            .cloned()
            .map(axum::Extension);
        tool_json(
            parse::parse_url(State(state), identity, ApiJson(request))
                .await
                .map(|(_, json)| json),
        )
    }
}
