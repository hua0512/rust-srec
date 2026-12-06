//! On-demand discovery and invocation meta-tools for `/api/mcp?mode=lazy`.
//!
//! Exposed only when a client requests `mode=lazy`. Both meta-tools enforce
//! the same `AuthPrincipal` access level and `groups` query filter as direct
//! MCP calls so lazy mode never widens a caller's capabilities.

use std::borrow::Cow;
use std::sync::Arc;

use rmcp::{
    ErrorData, RoleServer,
    handler::server::{tool::ToolCallContext, wrapper::Parameters},
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, JsonObject, Tool,
    },
    schemars,
    service::RequestContext,
    tool, tool_router,
};
use serde::Serialize;

use super::{
    McpRequestOptions, McpToolGroup, SrecMcpServer, ToolRejection, full_access_required_error,
};

/// Hard ceiling on the number of full tool schemas returned by one
/// `tool_search` response.
const MAX_SCHEMA_RESULTS: usize = 30;
const DEFAULT_QUERY_LIMIT: usize = 10;
const DEFAULT_GROUP_LIMIT: usize = 20;
const DEFAULT_BROWSE_SCHEMA_LIMIT: usize = 15;

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct ToolSearchParams {
    /// Space-separated keywords matched case-insensitively against tool names,
    /// groups, and descriptions (e.g. "danmu stats", "streamer").
    pub query: Option<String>,
    /// Restrict results to one tool group: config, streamers, sessions,
    /// pipeline, notifications, or system.
    pub group: Option<String>,
    /// Exact tool names to fetch full input schemas for directly.
    pub names: Option<Vec<String>>,
    /// Whether to include each tool's full JSON `input_schema`. Defaults to
    /// true when `query`, `group`, or `names` is supplied, and false when
    /// browsing the full catalog without filters.
    pub include_schema: Option<bool>,
    /// Maximum number of matching tools to return (must be at least 1; capped
    /// at 30 when schemas are included).
    pub limit: Option<usize>,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct ToolCallParams {
    /// Exact tool name returned by `tool_search` (e.g. "session_list").
    pub name: String,
    /// JSON object of arguments matching the target tool's `input_schema`.
    #[serde(default)]
    pub arguments: Option<JsonObject>,
}

#[derive(Serialize)]
struct GroupCatalogEntry {
    name: &'static str,
    tool_count: usize,
    description: &'static str,
}

#[derive(Serialize)]
struct ToolSearchEntry {
    name: Cow<'static, str>,
    group: &'static str,
    description: Cow<'static, str>,
    read_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    annotations: Option<rmcp::model::ToolAnnotations>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_schema: Option<Arc<JsonObject>>,
}

#[derive(Serialize)]
struct ToolSearchResponse {
    tools: Vec<ToolSearchEntry>,
    total_matches: usize,
    returned: usize,
    truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_found: Vec<String>,
    available_groups: Vec<GroupCatalogEntry>,
}

#[tool_router(router = lazy_tools, vis = "pub(crate)")]
impl SrecMcpServer {
    #[tool(
        name = "tool_search",
        description = "Discover available rust-srec MCP tools and their JSON input schemas. Call with no arguments for a compact group catalog, or filter by `query`, `group`, or exact `names` to fetch full schemas before calling `tool_call`.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    pub async fn tool_search(
        &self,
        Parameters(params): Parameters<ToolSearchParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let options = McpRequestOptions::from_context(&context)?;
        let caller_access = self.resolve_access(&context)?;

        if let Some(0) = params.limit {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "limit must be at least 1",
            )]));
        }

        let group_filter = match params.group.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(raw) => match McpToolGroup::from_query_token(raw) {
                Some(group) => Some(group),
                None => {
                    return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                        "Unknown tool group '{raw}'. Valid groups are: {}.",
                        McpToolGroup::valid_names_list()
                    ))]));
                }
            },
        };

        let permitted = self.permitted_concrete_tools(options, caller_access);
        let available_groups: Vec<GroupCatalogEntry> = self
            .enabled_group_counts(options, caller_access)
            .into_iter()
            .map(|(group, tool_count)| GroupCatalogEntry {
                name: group.as_str(),
                tool_count,
                description: group.summary(),
            })
            .collect();

        let requested_names: Vec<String> = params
            .names
            .unwrap_or_default()
            .into_iter()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .collect();
        let has_names = !requested_names.is_empty();

        let query_tokens: Vec<String> = params
            .query
            .as_deref()
            .map(|q| {
                q.split(|c: char| c.is_whitespace() || matches!(c, '_' | '-'))
                    .filter(|token| !token.is_empty())
                    .map(str::to_ascii_lowercase)
                    .collect()
            })
            .unwrap_or_default();
        let has_query = !query_tokens.is_empty();
        let has_filter = group_filter.is_some() || has_names || has_query;
        let include_schema = params.include_schema.unwrap_or(has_filter);

        let scoped: Vec<(McpToolGroup, Tool)> = permitted
            .into_iter()
            .filter(|(group, _)| group_filter.is_none_or(|wanted| *group == wanted))
            .collect();

        let (scoped, not_found) = if has_names {
            select_by_names(scoped, &requested_names)
        } else {
            (scoped, Vec::new())
        };

        let ranked = if has_query {
            let query_normalized = query_tokens.join(" ");
            rank_tools_by_query(scoped, &query_normalized, &query_tokens)
        } else {
            scoped
        };

        let total_matches = ranked.len();
        let limit = match params.limit {
            Some(explicit) if include_schema => explicit.min(MAX_SCHEMA_RESULTS),
            Some(explicit) => explicit,
            None if !include_schema => total_matches,
            None if has_names => requested_names.len().clamp(1, MAX_SCHEMA_RESULTS),
            None if group_filter.is_some() && !has_query => DEFAULT_GROUP_LIMIT,
            None if has_query => DEFAULT_QUERY_LIMIT,
            None => DEFAULT_BROWSE_SCHEMA_LIMIT,
        };

        let truncated = total_matches > limit;
        let tools: Vec<ToolSearchEntry> = ranked
            .into_iter()
            .take(limit)
            .map(|(group, tool)| build_search_entry(group, tool, include_schema))
            .collect();
        let returned = tools.len();

        let payload = ToolSearchResponse {
            tools,
            total_matches,
            returned,
            truncated,
            not_found,
            available_groups,
        };
        Ok(CallToolResult::success(vec![ContentBlock::json(&payload)?]))
    }

    #[tool(
        name = "tool_call",
        description = "Invoke a rust-srec MCP tool by exact `name` and JSON `arguments` object. Discover tool names and parameter schemas with `tool_search` first.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = true
        )
    )]
    pub async fn tool_call(
        &self,
        Parameters(params): Parameters<ToolCallParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let options = McpRequestOptions::from_context(&context)?;
        let caller_access = self.resolve_access(&context)?;
        let target_name = params.name.trim();

        if matches!(target_name, "tool_search" | "tool_call") {
            return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                "'{target_name}' cannot be invoked recursively through tool_call"
            ))]));
        }

        if let Err(rejection) = self.authorize_concrete_tool(target_name, options, caller_access) {
            return match rejection {
                ToolRejection::NotFound => {
                    Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                        "Unknown tool '{target_name}'. Call tool_search to discover available tools."
                    ))]))
                }
                ToolRejection::GroupDisabled => {
                    Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                        "Tool '{target_name}' is outside the enabled MCP groups for this endpoint. Call tool_search to see enabled tools."
                    ))]))
                }
                ToolRejection::RequiresFullAccess => Err(full_access_required_error()),
            };
        }

        let mut inner_request = CallToolRequestParams::new(target_name.to_owned());
        if let Some(arguments) = params.arguments {
            inner_request = inner_request.with_arguments(arguments);
        }

        match self
            .tool_router
            .call(ToolCallContext::new(self, inner_request, context))
            .await?
        {
            CallToolResponse::Complete(result) => Ok(result),
            CallToolResponse::Task(_) => Err(ErrorData::internal_error(
                "Unexpected task response from synchronous MCP tool",
                None,
            )),
            _ => Err(ErrorData::internal_error(
                "Unsupported MCP tool response variant",
                None,
            )),
        }
    }
}

fn select_by_names(
    scoped: Vec<(McpToolGroup, Tool)>,
    requested_names: &[String],
) -> (Vec<(McpToolGroup, Tool)>, Vec<String>) {
    let mut matched = Vec::with_capacity(requested_names.len());
    let mut not_found = Vec::new();
    let mut seen = std::collections::HashSet::with_capacity(requested_names.len());
    for requested in requested_names {
        if !seen.insert(requested.as_str()) {
            continue;
        }
        if let Some(entry) = scoped.iter().find(|(_, tool)| tool.name == *requested) {
            matched.push(entry.clone());
        } else {
            not_found.push(requested.clone());
        }
    }
    (matched, not_found)
}

fn build_search_entry(group: McpToolGroup, tool: Tool, include_schema: bool) -> ToolSearchEntry {
    let read_only = tool
        .annotations
        .as_ref()
        .and_then(|annotations| annotations.read_only_hint)
        .unwrap_or(false);
    ToolSearchEntry {
        name: tool.name,
        group: group.as_str(),
        description: tool.description.unwrap_or_default(),
        read_only,
        annotations: if include_schema {
            tool.annotations
        } else {
            None
        },
        input_schema: include_schema.then_some(tool.input_schema),
    }
}

/// Rank tools against a lowercased, space-normalized query and its tokens.
///
/// Prefers tools matching every token across name, group, and description; if
/// a multi-token query has zero full matches, falls back to partial matches
/// ordered by matched-token count and relevance score.
fn rank_tools_by_query(
    tools: Vec<(McpToolGroup, Tool)>,
    query_normalized: &str,
    tokens: &[String],
) -> Vec<(McpToolGroup, Tool)> {
    let mut full_matches: Vec<(u32, McpToolGroup, Tool)> = Vec::new();
    let mut partial_matches: Vec<(usize, u32, McpToolGroup, Tool)> = Vec::new();

    for (group, tool) in tools {
        let name_lower = tool.name.to_ascii_lowercase();
        let name_spaced = name_lower.replace('_', " ");
        let group_str = group.as_str();
        let desc_lower = tool
            .description
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();

        let mut score: u32 = 0;
        if name_spaced == query_normalized {
            score += 100;
        } else if name_spaced.contains(query_normalized) {
            score += 40;
        }

        let mut matched_tokens = 0usize;
        for token in tokens {
            let mut token_score: u32 = 0;
            if name_lower.starts_with(token) {
                token_score += 15;
            } else if name_lower.contains(token) {
                token_score += 10;
            }
            if group_str == token || group_str.starts_with(token) {
                token_score += 8;
            }
            if desc_lower.contains(token) {
                token_score += 3;
            }
            if token_score > 0 {
                matched_tokens += 1;
                score += token_score;
            }
        }

        if matched_tokens == tokens.len() {
            full_matches.push((score, group, tool));
        } else if matched_tokens > 0 && tokens.len() > 1 {
            partial_matches.push((matched_tokens, score, group, tool));
        }
    }

    if !full_matches.is_empty() {
        full_matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.name.cmp(&b.2.name)));
        full_matches
            .into_iter()
            .map(|(_, group, tool)| (group, tool))
            .collect()
    } else {
        partial_matches.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.3.name.cmp(&b.3.name))
        });
        partial_matches
            .into_iter()
            .map(|(_, _, group, tool)| (group, tool))
            .collect()
    }
}
