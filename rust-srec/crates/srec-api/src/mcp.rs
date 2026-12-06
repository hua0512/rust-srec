//! Built-in MCP (Model Context Protocol) server.
//!
//! Exposes the application's REST capabilities as MCP tools over the
//! Streamable HTTP transport, mounted at `/api/mcp` by
//! `api::routes::create_router`. Authentication is handled in front of the
//! transport by `api::middleware::auth::AuthLayer::mcp` (JWT or API key);
//! per-tool access is enforced here via [`SrecMcpServer::resolve_access`] and
//! [`SrecMcpServer::require_full_access`] because every MCP request is a POST
//! and the middleware's REST allowlist cannot apply.
//!
//! Query parameters on `/api/mcp` let clients tailor what tools are exposed:
//! - `groups=<csv>` restricts the connection to specific tool groups
//!   (`config`, `streamers`, `sessions`, `pipeline`, `notifications`, `system`).
//! - `mode=lazy` exposes only `tool_search` and `tool_call` in `tools/list`
//!   so clients without built-in tool deferral can load schemas on demand.
//!
//! `tools/list` always filters to tools permitted for the authenticated key's
//! access level (`read_only` keys only see non-sensitive query tools).
//!
//! Tools do not duplicate business logic: each one builds the corresponding
//! route state via `FromRef<AppState>` and calls the same `api::routes`
//! handler the REST endpoint uses, so validation, cache invalidation, and
//! `ConfigUpdateEvent` broadcasting behave identically for both surfaces.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    handler::server::{router::tool::ToolRouter, tool::ToolCallContext},
    model::{
        CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock,
        DiscoverResult, Implementation, InitializeRequestParams, InitializeResult, ListToolsResult,
        PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig, Tool,
        ToolAnnotations,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};

use crate::api::auth_service::AuthPrincipal;
use crate::api::auth_store::ApiKeyAccessLevel;
use crate::api::error::{ApiError, ApiResult};
use crate::api::server::AppState;

mod config_tools;
mod lazy_tools;
mod notification_tools;
mod pipeline_tools;
mod session_tools;
mod streamer_tools;
mod system_tools;

/// Logical tool groups exposed by the built-in MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum McpToolGroup {
    Config,
    Streamers,
    Sessions,
    Pipeline,
    Notifications,
    System,
}

impl McpToolGroup {
    pub(crate) const ALL: [Self; 6] = [
        Self::Config,
        Self::Streamers,
        Self::Sessions,
        Self::Pipeline,
        Self::Notifications,
        Self::System,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Streamers => "streamers",
            Self::Sessions => "sessions",
            Self::Pipeline => "pipeline",
            Self::Notifications => "notifications",
            Self::System => "system",
        }
    }

    pub(crate) const fn bit(self) -> u8 {
        match self {
            Self::Config => 1 << 0,
            Self::Streamers => 1 << 1,
            Self::Sessions => 1 << 2,
            Self::Pipeline => 1 << 3,
            Self::Notifications => 1 << 4,
            Self::System => 1 << 5,
        }
    }

    pub(crate) const fn summary(self) -> &'static str {
        match self {
            Self::Config => {
                "recording configuration (global -> platform -> template -> streamer), templates, download engines, and saved proxies"
            }
            Self::Streamers => "monitored streamers and recording filters",
            Self::Sessions => "recording sessions, segments, and danmu/chat statistics or XML",
            Self::Pipeline => "post-processing jobs, DAGs, pipeline presets, and job presets",
            Self::Notifications => "notification channels, subscriptions, and delivery events",
            Self::System => "server health diagnostics and live URL extraction",
        }
    }

    pub(crate) const fn valid_names_list() -> &'static str {
        "config, streamers, sessions, pipeline, notifications, system"
    }

    /// Parse a group name from a URL query parameter or `tool_search` filter.
    ///
    /// Accepts the canonical group names as well as obvious singular/plural
    /// spellings (`streamer`, `session`, `pipelines`, `notification`).
    pub(crate) fn from_query_token(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "config" => Some(Self::Config),
            "streamers" | "streamer" => Some(Self::Streamers),
            "sessions" | "session" => Some(Self::Sessions),
            "pipeline" | "pipelines" => Some(Self::Pipeline),
            "notifications" | "notification" => Some(Self::Notifications),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

/// Bitset of enabled [`McpToolGroup`] values for a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GroupSet(u8);

impl GroupSet {
    pub(crate) const EMPTY: Self = Self(0);
    pub(crate) const ALL: Self = Self((1 << 6) - 1);

    pub(crate) fn insert(&mut self, group: McpToolGroup) {
        self.0 |= group.bit();
    }

    pub(crate) const fn contains(self, group: McpToolGroup) -> bool {
        (self.0 & group.bit()) != 0
    }

    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Tool exposure mode selected via the `/api/mcp?mode=...` query parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum McpMode {
    #[default]
    Full,
    Lazy,
}

/// Per-request MCP options parsed from the HTTP request query string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct McpRequestOptions {
    pub(crate) mode: McpMode,
    pub(crate) groups: GroupSet,
}

impl Default for McpRequestOptions {
    fn default() -> Self {
        Self {
            mode: McpMode::Full,
            groups: GroupSet::ALL,
        }
    }
}

impl McpRequestOptions {
    pub(crate) fn from_context(context: &RequestContext<RoleServer>) -> Result<Self, ErrorData> {
        let query = context
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| parts.uri.query());
        Self::from_query(query)
    }

    fn from_query(query: Option<&str>) -> Result<Self, ErrorData> {
        let Some(query) = query.filter(|q| !q.is_empty()) else {
            return Ok(Self::default());
        };

        let mut mode = McpMode::Full;
        let mut saw_groups = false;
        let mut groups = GroupSet::EMPTY;

        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            match key.as_ref() {
                "mode" => match value.trim().to_ascii_lowercase().as_str() {
                    "full" => mode = McpMode::Full,
                    "lazy" => mode = McpMode::Lazy,
                    _ => {
                        return Err(ErrorData::invalid_params(
                            format!(
                                "Invalid MCP 'mode' query parameter '{}'; expected 'full' or 'lazy'",
                                value.trim()
                            ),
                            None,
                        ));
                    }
                },
                "groups" => {
                    saw_groups = true;
                    for raw_token in value.split(',') {
                        let token = raw_token.trim();
                        if token.is_empty() {
                            continue;
                        }
                        let group = McpToolGroup::from_query_token(token).ok_or_else(|| {
                            ErrorData::invalid_params(
                                format!(
                                    "Unknown MCP tool group '{token}'; valid groups are: {}",
                                    McpToolGroup::valid_names_list()
                                ),
                                None,
                            )
                        })?;
                        groups.insert(group);
                    }
                }
                _ => {}
            }
        }

        if saw_groups && groups.is_empty() {
            return Err(ErrorData::invalid_params(
                format!(
                    "MCP 'groups' query parameter must name at least one group: {}",
                    McpToolGroup::valid_names_list()
                ),
                None,
            ));
        }

        Ok(Self {
            mode,
            groups: if saw_groups { groups } else { GroupSet::ALL },
        })
    }
}

/// Minimum API key access level required to discover or invoke a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolAccess {
    ReadOnly,
    Full,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ToolMeta {
    pub(crate) group: McpToolGroup,
    pub(crate) access: ToolAccess,
}

/// Explicit allowlist of tools callable with a `read_only` API key.
///
/// Every other concrete tool defaults to [`ToolAccess::Full`] (fail-closed)
/// so newly added tools never leak to read-only keys by accident.
const READ_ONLY_TOOLS: &[&str] = &[
    "session_list",
    "session_get",
    "session_segments",
    "session_danmu_statistics",
    "session_list_danmu_files",
    "session_read_danmu",
    "pipeline_stats",
    "notification_list_event_types",
    "notification_event_log",
    "system_health",
];

fn tool_access_for_name(name: &str) -> ToolAccess {
    if READ_ONLY_TOOLS.contains(&name) {
        ToolAccess::ReadOnly
    } else {
        ToolAccess::Full
    }
}

/// MCP server handler backed by the shared [`AppState`].
#[derive(Clone)]
pub struct SrecMcpServer {
    app_state: AppState,
    /// Mirrors `AppState.auth_service.is_some()`. When authentication is
    /// disabled (`AUTH_DISABLED`, loopback only) no `AuthPrincipal` exists
    /// and full-access checks allow everything, matching the unauthenticated
    /// REST surface in that mode.
    auth_enabled: bool,
    tool_router: ToolRouter<Self>,
    lazy_router: ToolRouter<Self>,
    tool_meta: Arc<HashMap<Cow<'static, str>, ToolMeta>>,
}

impl SrecMcpServer {
    pub fn new(app_state: AppState) -> Self {
        let auth_enabled = app_state.auth_service.is_some();
        let (tool_router, tool_meta) = Self::build_concrete_router();
        Self {
            app_state,
            auth_enabled,
            tool_router,
            lazy_router: Self::lazy_tools(),
            tool_meta: Arc::new(tool_meta),
        }
    }

    fn build_concrete_router() -> (ToolRouter<Self>, HashMap<Cow<'static, str>, ToolMeta>) {
        let grouped = [
            (McpToolGroup::Config, Self::config_tools()),
            (McpToolGroup::Streamers, Self::streamer_tools()),
            (McpToolGroup::Sessions, Self::session_tools()),
            (McpToolGroup::Pipeline, Self::pipeline_tools()),
            (McpToolGroup::Notifications, Self::notification_tools()),
            (McpToolGroup::System, Self::system_tools()),
        ];

        let mut router = ToolRouter::new();
        let mut meta = HashMap::new();
        for (group, group_router) in grouped {
            for name in group_router.map.keys() {
                meta.insert(
                    name.clone(),
                    ToolMeta {
                        group,
                        access: tool_access_for_name(name),
                    },
                );
            }
            router.merge(group_router);
        }
        debug_assert!(
            READ_ONLY_TOOLS.iter().all(|name| router.has_route(name)),
            "READ_ONLY_TOOLS contains an unregistered tool name"
        );
        (router, meta)
    }

    fn extract_principal(context: &RequestContext<RoleServer>) -> Option<&AuthPrincipal> {
        context
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| parts.extensions.get::<AuthPrincipal>())
    }

    /// Resolve the caller's effective access level from the authenticated
    /// `AuthPrincipal` inserted by `AuthLayer::mcp`.
    ///
    /// Fails closed when authentication is enabled and no principal is present.
    pub(crate) fn resolve_access(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> Result<ToolAccess, ErrorData> {
        if !self.auth_enabled {
            return Ok(ToolAccess::Full);
        }
        match Self::extract_principal(context) {
            Some(principal) if principal.access == ApiKeyAccessLevel::Full => Ok(ToolAccess::Full),
            Some(_) => Ok(ToolAccess::ReadOnly),
            None => Err(ErrorData::invalid_request(
                "Missing authenticated principal",
                None,
            )),
        }
    }

    /// Require a full-access principal for tools that mutate state or expose
    /// configuration that can contain credentials.
    ///
    /// Fails closed when authentication is enabled and no principal is present.
    pub(crate) fn require_full_access(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        match self.resolve_access(context)? {
            ToolAccess::Full => Ok(()),
            ToolAccess::ReadOnly => Err(full_access_required_error()),
        }
    }

    fn require_write(&self, context: &RequestContext<RoleServer>) -> Result<(), ErrorData> {
        self.require_full_access(context)
    }

    /// Validate that `name` exists, belongs to an enabled group for `options`,
    /// and is permitted for `caller_access`.
    pub(crate) fn authorize_concrete_tool(
        &self,
        name: &str,
        options: McpRequestOptions,
        caller_access: ToolAccess,
    ) -> Result<(), ToolRejection> {
        let Some(meta) = self.tool_meta.get(name) else {
            return Err(ToolRejection::NotFound);
        };
        if !options.groups.contains(meta.group) {
            return Err(ToolRejection::GroupDisabled);
        }
        if meta.access == ToolAccess::Full && caller_access != ToolAccess::Full {
            return Err(ToolRejection::RequiresFullAccess);
        }
        Ok(())
    }

    pub(crate) fn permitted_concrete_tools(
        &self,
        options: McpRequestOptions,
        caller_access: ToolAccess,
    ) -> Vec<(McpToolGroup, Tool)> {
        let mut tools: Vec<(McpToolGroup, Tool)> = self
            .tool_router
            .map
            .values()
            .filter_map(|route| {
                let meta = self.tool_meta.get(route.attr.name.as_ref())?;
                if !options.groups.contains(meta.group) {
                    return None;
                }
                if meta.access == ToolAccess::Full && caller_access != ToolAccess::Full {
                    return None;
                }
                Some((meta.group, route.attr.clone()))
            })
            .collect();
        tools.sort_by(|(_, a), (_, b)| a.name.cmp(&b.name));
        tools
    }

    pub(crate) fn enabled_group_counts(
        &self,
        options: McpRequestOptions,
        caller_access: ToolAccess,
    ) -> Vec<(McpToolGroup, usize)> {
        McpToolGroup::ALL
            .into_iter()
            .filter(|group| options.groups.contains(*group))
            .filter_map(|group| {
                let count = self
                    .tool_meta
                    .values()
                    .filter(|meta| {
                        meta.group == group
                            && (meta.access == ToolAccess::ReadOnly
                                || caller_access == ToolAccess::Full)
                    })
                    .count();
                (count > 0).then_some((group, count))
            })
            .collect()
    }

    fn build_instructions(&self, options: McpRequestOptions, caller_access: ToolAccess) -> String {
        let group_parts: Vec<String> = self
            .enabled_group_counts(options, caller_access)
            .into_iter()
            .map(|(group, count)| {
                format!("{} ({count} tools: {})", group.as_str(), group.summary())
            })
            .collect();

        let groups_summary = if group_parts.is_empty() {
            "No tools are enabled for this combination of API key access level and requested groups."
                .to_owned()
        } else {
            format!("Available tool groups: {}.", group_parts.join("; "))
        };

        let access_note = match caller_access {
            ToolAccess::ReadOnly => {
                "This connection uses a read-only API key and is restricted to non-sensitive query tools."
            }
            ToolAccess::Full => {
                "JSON-object arguments follow the same schemas as the REST API documented at /api/docs."
            }
        };

        match options.mode {
            McpMode::Full => {
                format!(
                    "rust-srec live stream recorder control server. {groups_summary} {access_note}"
                )
            }
            McpMode::Lazy => format!(
                "rust-srec live stream recorder control server (lazy tool-loading mode). \
                 Tools are loaded on demand: call `tool_search` first to find matching tool names \
                 and JSON input schemas, then invoke them with `tool_call`. {groups_summary} {access_note}"
            ),
        }
    }

    async fn dispatch_concrete_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
        options: McpRequestOptions,
        caller_access: ToolAccess,
    ) -> Result<CallToolResponse, ErrorData> {
        if let Err(rejection) =
            self.authorize_concrete_tool(request.name.as_ref(), options, caller_access)
        {
            return Err(match rejection {
                ToolRejection::NotFound => ErrorData::invalid_params("tool not found", None),
                ToolRejection::GroupDisabled => ErrorData::invalid_params(
                    format!(
                        "Tool '{}' is not enabled for the requested MCP groups",
                        request.name
                    ),
                    None,
                ),
                ToolRejection::RequiresFullAccess => full_access_required_error(),
            });
        }
        self.tool_router
            .call(ToolCallContext::new(self, request, context))
            .await
    }
}

/// Reason a concrete tool invocation was rejected before hitting its handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolRejection {
    NotFound,
    GroupDisabled,
    RequiresFullAccess,
}

pub(crate) fn full_access_required_error() -> ErrorData {
    ErrorData::invalid_request("This tool requires a full-access API key", None)
}

/// Convert a REST handler result into an MCP tool result.
///
/// Success bodies are serialized to a JSON text block. `ApiError`s become
/// tool execution errors (`is_error: true`) rather than protocol errors so
/// the model can read the failure and adjust its next call.
pub(crate) fn tool_json<T: serde::Serialize>(
    result: ApiResult<axum::Json<T>>,
) -> Result<CallToolResult, ErrorData> {
    match result {
        Ok(axum::Json(value)) => Ok(CallToolResult::success(vec![ContentBlock::json(&value)?])),
        Err(error) => Ok(api_error_result(error)),
    }
}

/// Convert a status-only REST handler result (e.g. 204 handlers) into an MCP
/// tool result.
pub(crate) fn tool_status(
    result: Result<axum::http::StatusCode, ApiError>,
    success_message: &str,
) -> Result<CallToolResult, ErrorData> {
    match result {
        Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
            success_message,
        )])),
        Err(error) => Ok(api_error_result(error)),
    }
}

/// Convert a body-less REST handler result (`ApiResult<()>`) into an MCP
/// tool result.
pub(crate) fn tool_unit(
    result: ApiResult<()>,
    success_message: &str,
) -> Result<CallToolResult, ErrorData> {
    match result {
        Ok(()) => Ok(CallToolResult::success(vec![ContentBlock::text(
            success_message,
        )])),
        Err(error) => Ok(api_error_result(error)),
    }
}

pub(crate) fn api_error_result(error: ApiError) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(format!(
        "{}: {}",
        error.code, error.message
    ))])
}

/// Map a serde deserialization failure of a JSON tool argument into a
/// protocol-level invalid-params error naming the offending parameter.
pub(crate) fn invalid_json_param(param: &str, error: serde_json::Error) -> ErrorData {
    ErrorData::invalid_params(format!("Invalid '{param}' payload: {error}"), None)
}

impl ServerHandler for SrecMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("rust-srec", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                self.build_instructions(McpRequestOptions::default(), ToolAccess::Full),
            )
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        let options = McpRequestOptions::from_context(&context)?;
        let caller_access = self.resolve_access(&context)?;
        context.peer.set_peer_info(request.clone());
        let mut result = self.negotiate_initialize(&request)?;
        result.instructions = Some(self.build_instructions(options, caller_access));
        Ok(result)
    }

    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        let options = McpRequestOptions::from_context(&context)?;
        let caller_access = self.resolve_access(&context)?;
        let mut info = self.get_info();
        info.instructions = Some(self.build_instructions(options, caller_access));
        Ok(DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            info,
        ))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let options = McpRequestOptions::from_context(&context)?;
        let caller_access = self.resolve_access(&context)?;

        let tools: Vec<Tool> = match options.mode {
            McpMode::Full => self
                .permitted_concrete_tools(options, caller_access)
                .into_iter()
                .map(|(_, tool)| tool)
                .collect(),
            McpMode::Lazy => self
                .lazy_router
                .list_all()
                .into_iter()
                .map(|mut tool| {
                    if tool.name == "tool_call" && caller_access == ToolAccess::ReadOnly {
                        tool.annotations =
                            Some(ToolAnnotations::new().read_only(true).open_world(false));
                    }
                    tool
                })
                .collect(),
        };

        let supports_cache_hints = context
            .protocol_version()
            .is_some_and(|version| version >= ProtocolVersion::V_2026_07_28);
        let mut result = ListToolsResult::with_all_items(tools);
        if supports_cache_hints {
            // Tool visibility varies by API key access level and endpoint query options.
            result = result.with_ttl_ms(0).with_cache_scope(CacheScope::Private);
        }
        Ok(result)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let options = McpRequestOptions::from_context(&context)?;
        let caller_access = self.resolve_access(&context)?;

        if options.mode == McpMode::Lazy && self.lazy_router.has_route(request.name.as_ref()) {
            return self
                .lazy_router
                .call(ToolCallContext::new(self, request, context))
                .await;
        }

        self.dispatch_concrete_tool(request, context, options, caller_access)
            .await
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tool_router
            .get(name)
            .or_else(|| self.lazy_router.get(name))
            .cloned()
    }
}

/// Build the Streamable HTTP service that `routes::create_router` mounts at
/// `/api/mcp`.
///
/// Stateless (`legacy_session_mode: false`): every tool call is served on its
/// own POST, which keeps per-request authentication meaningful and avoids
/// server-side session state. Host validation is disabled to match the rest
/// of the API surface (rust-srec commonly runs behind reverse proxies or on
/// non-localhost binds; `/api/mcp` is protected by `AuthLayer::mcp` instead).
pub fn streamable_http_service(
    state: AppState,
) -> StreamableHttpService<SrecMcpServer, LocalSessionManager> {
    let server = SrecMcpServer::new(state);
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .disable_allowed_hosts();
    StreamableHttpService::new(
        move || Ok(server.clone()),
        LocalSessionManager::default().into(),
        config,
    )
}
