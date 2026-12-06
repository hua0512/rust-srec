//! The MCP endpoint: access-filtered tool listing, annotations, group scoping,
//! and optional lazy tool loading (`?mode=lazy`).
//!
//! The endpoint is stateless: every JSON-RPC request is a POST on its own,
//! authenticated by its bearer API key.

use std::collections::HashSet;

use reqwest::header;
use serde_json::{Value, json};

use crate::support::TestApp;

/// Send one JSON-RPC request to `path` (e.g. `/api/mcp` or `/api/mcp?mode=lazy`)
/// with `key` and return the reply.
async fn mcp_at_with_version(
    app: &TestApp,
    path: &str,
    key: &str,
    protocol_version: Option<&str>,
    method: &str,
    params: Value,
) -> Value {
    let mut request = app
        .client()
        .post(app.url(path))
        .bearer_auth(key)
        .header(header::ACCEPT, "application/json, text/event-stream");
    if let Some(version) = protocol_version {
        request = request
            .header("MCP-Protocol-Version", version)
            .header("Mcp-Method", method);
    }
    let response = request
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .send()
        .await
        .expect("send the MCP request");
    TestApp::read(response).await.ok()
}

async fn mcp_at(app: &TestApp, path: &str, key: &str, method: &str, params: Value) -> Value {
    mcp_at_with_version(app, path, key, None, method, params).await
}

async fn mcp(app: &TestApp, key: &str, method: &str, params: Value) -> Value {
    mcp_at(app, "/api/mcp", key, method, params).await
}

fn tool_json_payload(reply: &Value) -> Value {
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("expected JSON text block: {reply}"));
    serde_json::from_str(text)
        .unwrap_or_else(|error| panic!("invalid JSON tool text: {error}: {text}"))
}

/// Resolve a local `#/$defs/...` reference against the schema `root`.
fn resolve<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    match schema["$ref"].as_str() {
        Some(reference) => {
            let pointer = reference
                .strip_prefix('#')
                .unwrap_or_else(|| panic!("non-local $ref {reference}"));
            let target = root
                .pointer(pointer)
                .unwrap_or_else(|| panic!("dangling $ref {reference}: {root}"));
            resolve(root, target)
        }
        None => schema,
    }
}

/// Every string `enum` value reachable from `schema` through `$ref`,
/// `anyOf` and `oneOf`.
fn enum_values(root: &Value, schema: &Value) -> Vec<String> {
    let schema = resolve(root, schema);
    let mut values: Vec<String> = schema["enum"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect();
    for key in ["anyOf", "oneOf"] {
        for branch in schema[key].as_array().into_iter().flatten() {
            values.extend(enum_values(root, branch));
        }
    }
    values
}

/// Also pins that `engine_update` accepts every engine type its generated
/// schema advertises.
#[tokio::test]
async fn tools_list_filters_by_key_access_and_write_tools_need_a_full_key() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let reader = app.create_api_key(&token, "mcp reader", "read_only").await;
    let writer = app.create_api_key(&token, "mcp writer", "full").await;

    // A read-only key only sees the non-sensitive query tools, all annotated read-only.
    let reader_listed = mcp(&app, &reader.raw, "tools/list", json!({})).await;
    let reader_tools = reader_listed["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tools: {reader_listed}"));
    let reader_names: HashSet<&str> = reader_tools
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    let expected_read_only: HashSet<&str> = [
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
    ]
    .into_iter()
    .collect();
    assert_eq!(reader_names, expected_read_only, "{reader_listed}");
    for tool in reader_tools {
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
        assert_eq!(tool["annotations"]["openWorldHint"], false, "{tool}");
    }

    // A full-access key sees every group with unique names, object schemas, and annotations.
    let listed = mcp(&app, &writer.raw, "tools/list", json!({})).await;
    let tools = listed["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tools: {listed}"));
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    for expected in [
        "config_get_global",
        "config_update_global",
        "config_list_platforms",
        "template_list",
        "engine_list",
        "streamer_list",
        "streamer_create",
        "filter_list",
        "session_list",
        "session_danmu_statistics",
        "session_list_danmu_files",
        "session_read_danmu",
        "pipeline_stats",
        "pipeline_list_jobs",
        "pipeline_list_dags",
        "notification_list_channels",
        "system_health",
        "parse_url",
    ] {
        assert!(
            names.contains(&expected),
            "missing tool {expected}: {names:?}"
        );
    }
    assert!(
        !names.contains(&"tool_search"),
        "lazy meta-tool leaked in full mode"
    );
    assert!(
        !names.contains(&"tool_call"),
        "lazy meta-tool leaked in full mode"
    );
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert!(
            tool["annotations"]["readOnlyHint"].is_boolean(),
            "missing readOnlyHint annotation: {tool}"
        );
        assert!(
            tool["annotations"]["openWorldHint"].is_boolean(),
            "missing openWorldHint annotation: {tool}"
        );
    }
    let session_delete = tools
        .iter()
        .find(|tool| tool["name"] == "session_delete")
        .expect("session_delete tool");
    assert_eq!(session_delete["annotations"]["readOnlyHint"], false);
    assert_eq!(session_delete["annotations"]["destructiveHint"], true);
    let parse_url = tools
        .iter()
        .find(|tool| tool["name"] == "parse_url")
        .expect("parse_url tool");
    assert_eq!(parse_url["annotations"]["readOnlyHint"], true);
    assert_eq!(parse_url["annotations"]["openWorldHint"], true);

    // Lazy meta-tools cannot be called in default full mode.
    let meta_in_full = mcp(
        &app,
        &writer.raw,
        "tools/call",
        json!({ "name": "tool_search", "arguments": {} }),
    )
    .await;
    assert_eq!(meta_in_full["error"]["code"], -32602, "{meta_in_full}");

    let update = json!({
        "name": "config_update_global",
        "arguments": { "updates": { "max_concurrent_downloads": 4 } },
    });
    let downloads = || async {
        app.get("/api/config/global", &token).await.ok()["max_concurrent_downloads"].clone()
    };
    let before = downloads().await;
    assert_ne!(before, 4);

    let refused = mcp(&app, &reader.raw, "tools/call", update.clone()).await;
    assert!(refused["result"].is_null(), "{refused}");
    // A JSON-RPC "invalid request" error.
    assert_eq!(refused["error"]["code"], -32600, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("full-access")),
        "{refused}"
    );
    assert_eq!(downloads().await, before);

    // A read-only key still runs query tools; system_health never exposes license metadata.
    let sessions = mcp(
        &app,
        &reader.raw,
        "tools/call",
        json!({ "name": "session_list", "arguments": {} }),
    )
    .await;
    assert_eq!(sessions["result"]["isError"], false, "{sessions}");

    let health = mcp(
        &app,
        &reader.raw,
        "tools/call",
        json!({ "name": "system_health", "arguments": {} }),
    )
    .await;
    let health_payload = tool_json_payload(&health);
    assert!(health_payload.get("license").is_none(), "{health_payload}");

    let updated = mcp(&app, &writer.raw, "tools/call", update).await;
    assert_eq!(updated["result"]["isError"], false, "{updated}");
    assert_eq!(downloads().await, 4);

    // `engine_update` accepts every engine type its schema advertises.
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "engine_update")
        .unwrap_or_else(|| panic!("no engine_update tool: {listed}"));
    let root = &tool["inputSchema"];
    let updates = resolve(root, &root["properties"]["updates"]);
    let advertised = enum_values(root, &updates["properties"]["engine_type"]);
    assert!(
        !advertised.is_empty(),
        "engine_update advertises no engine types: {tool}"
    );
    let engine = app
        .post(
            "/api/engines",
            &token,
            &json!({"name": "Switched", "engine_type": "FFMPEG", "config": {}}),
        )
        .await
        .created();
    let id = engine["id"].as_str().expect("engine id");
    for engine_type in &advertised {
        let updated = mcp(
            &app,
            &writer.raw,
            "tools/call",
            json!({
                "name": "engine_update",
                "arguments": {
                    "id": id,
                    "updates": { "engine_type": engine_type, "config": {} },
                },
            }),
        )
        .await;
        assert_eq!(
            updated["result"]["isError"], false,
            "{engine_type}: {updated}"
        );
        let stored = app.get(&format!("/api/engines/{id}"), &token).await.ok();
        assert_eq!(stored["engine_type"], *engine_type, "{stored}");
    }

    app.shutdown().await;
}

#[tokio::test]
async fn group_filtering_and_lazy_mode_scope_discovery_and_execution() {
    let app = TestApp::start().await;
    let token = app.admin_token().await;
    let reader = app.create_api_key(&token, "mcp reader", "read_only").await;
    let writer = app.create_api_key(&token, "mcp writer", "full").await;

    // 1. Group filtering in full mode intersects with API key access level.
    let scoped_full = mcp_at(
        &app,
        "/api/mcp?groups=sessions,system",
        &writer.raw,
        "tools/list",
        json!({}),
    )
    .await;
    let scoped_full_names: HashSet<&str> = scoped_full["result"]["tools"]
        .as_array()
        .expect("scoped tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    assert_eq!(scoped_full_names.len(), 9, "{scoped_full_names:?}");
    assert!(scoped_full_names.contains("session_delete"));
    assert!(scoped_full_names.contains("parse_url"));
    assert!(!scoped_full_names.contains("config_get_global"));

    let scoped_ro = mcp_at(
        &app,
        "/api/mcp?groups=sessions,system",
        &reader.raw,
        "tools/list",
        json!({}),
    )
    .await;
    let scoped_ro_names: HashSet<&str> = scoped_ro["result"]["tools"]
        .as_array()
        .expect("scoped ro tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    assert_eq!(scoped_ro_names.len(), 7, "{scoped_ro_names:?}");
    assert!(!scoped_ro_names.contains("session_delete"));
    assert!(!scoped_ro_names.contains("parse_url"));

    let empty_for_ro = mcp_at(
        &app,
        "/api/mcp?groups=config",
        &reader.raw,
        "tools/list",
        json!({}),
    )
    .await;
    assert_eq!(
        empty_for_ro["result"]["tools"]
            .as_array()
            .expect("empty tools")
            .len(),
        0
    );

    // Calling a tool outside the requested groups is rejected even with a full key.
    let out_of_group = mcp_at(
        &app,
        "/api/mcp?groups=sessions",
        &writer.raw,
        "tools/call",
        json!({ "name": "config_get_global", "arguments": {} }),
    )
    .await;
    assert_eq!(out_of_group["error"]["code"], -32602, "{out_of_group}");

    // Percent-encoded commas, plural aliases, and unrelated query parameters work over HTTP.
    let encoded_groups = mcp_at(
        &app,
        "/api/mcp?groups=config%2Cpipelines&foo=bar",
        &writer.raw,
        "tools/list",
        json!({}),
    )
    .await;
    let encoded_names: HashSet<&str> = encoded_groups["result"]["tools"]
        .as_array()
        .expect("encoded group tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    assert!(
        encoded_names.contains("config_get_global"),
        "{encoded_names:?}"
    );
    assert!(
        encoded_names.contains("pipeline_stats"),
        "{encoded_names:?}"
    );
    assert!(!encoded_names.contains("session_list"), "{encoded_names:?}");

    // Case-insensitive mode, singular/mixed-case group aliases, and repeated groups= union cleanly.
    let unioned_lazy = tool_json_payload(
        &mcp_at(
            &app,
            "/api/mcp?mode=LAZY&groups=session,Streamers&groups=SYSTEM",
            &writer.raw,
            "tools/call",
            json!({ "name": "tool_search", "arguments": {} }),
        )
        .await,
    );
    let unioned_groups: HashSet<&str> = unioned_lazy["available_groups"]
        .as_array()
        .expect("unioned available_groups")
        .iter()
        .map(|g| g["name"].as_str().expect("group name"))
        .collect();
    let expected_unioned: HashSet<&str> = ["sessions", "streamers", "system"].into_iter().collect();
    assert_eq!(unioned_groups, expected_unioned, "{unioned_lazy}");

    // Invalid query parameters fail fast with JSON-RPC invalid_params (-32602).
    for bad_path in [
        "/api/mcp?mode=compact",
        "/api/mcp?mode=",
        "/api/mcp?groups=",
        "/api/mcp?groups=,",
        "/api/mcp?groups=sessions,unknown",
    ] {
        let err = mcp_at(&app, bad_path, &writer.raw, "tools/list", json!({})).await;
        assert_eq!(err["error"]["code"], -32602, "{bad_path}: {err}");
    }

    // 2. Lazy mode exposes only tool_search + tool_call and tailors initialize/discover instructions.
    let init = mcp_at(
        &app,
        "/api/mcp?mode=lazy",
        &writer.raw,
        "initialize",
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "e2e", "version": "1.0" },
        }),
    )
    .await;
    let instructions = init["result"]["instructions"]
        .as_str()
        .unwrap_or_else(|| panic!("missing instructions: {init}"));
    assert!(instructions.contains("tool_search"), "{instructions}");
    assert!(instructions.contains("tool_call"), "{instructions}");

    let v2026_meta = json!({
        "_meta": {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
        }
    });
    let discovered = mcp_at_with_version(
        &app,
        "/api/mcp?mode=lazy",
        &reader.raw,
        Some("2026-07-28"),
        "server/discover",
        v2026_meta.clone(),
    )
    .await;
    let discover_instructions = discovered["result"]["instructions"]
        .as_str()
        .unwrap_or_else(|| panic!("missing discover instructions: {discovered}"));
    assert!(
        discover_instructions.contains("tool_search")
            && discover_instructions.contains("read-only"),
        "{discover_instructions}"
    );

    // Protocol 2026-07-28 advertises private cache scope + zero TTL because tool
    // visibility depends on the caller's API key and query options.
    let v2026_list = mcp_at_with_version(
        &app,
        "/api/mcp",
        &reader.raw,
        Some("2026-07-28"),
        "tools/list",
        v2026_meta,
    )
    .await;
    assert_eq!(
        v2026_list["result"]["cacheScope"], "private",
        "{v2026_list}"
    );
    assert_eq!(v2026_list["result"]["ttlMs"], 0, "{v2026_list}");

    let lazy_full_list = mcp_at(
        &app,
        "/api/mcp?mode=lazy",
        &writer.raw,
        "tools/list",
        json!({}),
    )
    .await;
    let lazy_full_tools = lazy_full_list["result"]["tools"]
        .as_array()
        .expect("lazy full tools");
    let lazy_names: Vec<&str> = lazy_full_tools
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    assert_eq!(lazy_names, vec!["tool_call", "tool_search"]);
    for tool in lazy_full_tools {
        assert!(
            tool["annotations"]["readOnlyHint"].is_boolean(),
            "missing readOnlyHint annotation: {tool}"
        );
        assert!(
            tool["annotations"]["openWorldHint"].is_boolean(),
            "missing openWorldHint annotation: {tool}"
        );
    }
    assert_eq!(
        lazy_full_tools[0]["annotations"]["readOnlyHint"], false,
        "{lazy_full_list}"
    );
    assert_eq!(
        lazy_full_tools[1]["annotations"]["readOnlyHint"], true,
        "{lazy_full_list}"
    );

    // For a read-only key in lazy mode, tool_call advertises readOnlyHint = true.
    let lazy_ro_list = mcp_at(
        &app,
        "/api/mcp?mode=lazy",
        &reader.raw,
        "tools/list",
        json!({}),
    )
    .await;
    let lazy_ro_tools = lazy_ro_list["result"]["tools"]
        .as_array()
        .expect("lazy ro tools");
    assert_eq!(lazy_ro_tools[0]["name"], "tool_call");
    assert_eq!(
        lazy_ro_tools[0]["annotations"]["readOnlyHint"], true,
        "{lazy_ro_list}"
    );

    // 3. tool_search respects access level, returns compact catalog without filters,
    //    and includes input_schema when narrowed by query or names.
    let ro_catalog = tool_json_payload(
        &mcp_at(
            &app,
            "/api/mcp?mode=lazy",
            &reader.raw,
            "tools/call",
            json!({ "name": "tool_search", "arguments": {} }),
        )
        .await,
    );
    assert_eq!(ro_catalog["total_matches"], 10, "{ro_catalog}");
    assert_eq!(ro_catalog["returned"], 10, "{ro_catalog}");
    assert!(
        ro_catalog["tools"][0].get("input_schema").is_none(),
        "compact browse should omit input_schema: {ro_catalog}"
    );
    let ro_group_names: HashSet<&str> = ro_catalog["available_groups"]
        .as_array()
        .expect("available_groups")
        .iter()
        .map(|g| g["name"].as_str().expect("group name"))
        .collect();
    assert!(!ro_group_names.contains("config"), "{ro_catalog}");
    assert!(!ro_group_names.contains("streamers"), "{ro_catalog}");

    let danmu_search = tool_json_payload(
        &mcp_at(
            &app,
            "/api/mcp?mode=lazy",
            &reader.raw,
            "tools/call",
            json!({ "name": "tool_search", "arguments": { "query": "danmu statistics" } }),
        )
        .await,
    );
    assert_eq!(
        danmu_search["tools"][0]["name"], "session_danmu_statistics",
        "{danmu_search}"
    );
    assert_eq!(
        danmu_search["tools"][0]["input_schema"]["type"], "object",
        "{danmu_search}"
    );

    // Snake_case and hyphenated shorthand queries tokenize cleanly as well.
    let shorthand_search = tool_json_payload(
        &mcp_at(
            &app,
            "/api/mcp?mode=lazy",
            &reader.raw,
            "tools/call",
            json!({ "name": "tool_search", "arguments": { "query": "session-segments" } }),
        )
        .await,
    );
    assert_eq!(
        shorthand_search["tools"][0]["name"], "session_segments",
        "{shorthand_search}"
    );

    // Exact name lookup reports unauthorized/missing tools in `not_found`.
    let ro_names_lookup = tool_json_payload(
        &mcp_at(
            &app,
            "/api/mcp?mode=lazy",
            &reader.raw,
            "tools/call",
            json!({
                "name": "tool_search",
                "arguments": { "names": ["system_health", "config_update_global", "nonexistent"] },
            }),
        )
        .await,
    );
    assert_eq!(ro_names_lookup["returned"], 1, "{ro_names_lookup}");
    assert_eq!(ro_names_lookup["tools"][0]["name"], "system_health");
    assert_eq!(
        ro_names_lookup["not_found"],
        json!(["config_update_global", "nonexistent"]),
        "{ro_names_lookup}"
    );

    // 4. tool_call dispatches allowed tools and enforces both access level and groups.
    let ro_session_call = mcp_at(
        &app,
        "/api/mcp?mode=lazy",
        &reader.raw,
        "tools/call",
        json!({
            "name": "tool_call",
            "arguments": { "name": "session_list", "arguments": {} },
        }),
    )
    .await;
    assert_eq!(
        ro_session_call["result"]["isError"], false,
        "{ro_session_call}"
    );

    let ro_denied_call = mcp_at(
        &app,
        "/api/mcp?mode=lazy",
        &reader.raw,
        "tools/call",
        json!({
            "name": "tool_call",
            "arguments": {
                "name": "config_update_global",
                "arguments": { "updates": { "max_concurrent_downloads": 6 } },
            },
        }),
    )
    .await;
    assert_eq!(ro_denied_call["error"]["code"], -32600, "{ro_denied_call}");

    let writer_lazy_update = mcp_at(
        &app,
        "/api/mcp?mode=lazy",
        &writer.raw,
        "tools/call",
        json!({
            "name": "tool_call",
            "arguments": {
                "name": "config_update_global",
                "arguments": { "updates": { "max_concurrent_downloads": 6 } },
            },
        }),
    )
    .await;
    assert_eq!(
        writer_lazy_update["result"]["isError"], false,
        "{writer_lazy_update}"
    );
    assert_eq!(
        app.get("/api/config/global", &token).await.ok()["max_concurrent_downloads"],
        6
    );

    // Lazy mode combined with ?groups=sessions restricts both tool_search and tool_call.
    let lazy_scoped_catalog = tool_json_payload(
        &mcp_at(
            &app,
            "/api/mcp?mode=lazy&groups=sessions",
            &writer.raw,
            "tools/call",
            json!({ "name": "tool_search", "arguments": {} }),
        )
        .await,
    );
    assert_eq!(
        lazy_scoped_catalog["total_matches"], 7,
        "{lazy_scoped_catalog}"
    );

    let lazy_out_of_group = mcp_at(
        &app,
        "/api/mcp?mode=lazy&groups=sessions",
        &writer.raw,
        "tools/call",
        json!({
            "name": "tool_call",
            "arguments": { "name": "config_get_global", "arguments": {} },
        }),
    )
    .await;
    assert_eq!(
        lazy_out_of_group["result"]["isError"], true,
        "{lazy_out_of_group}"
    );

    // Recursive tool_call returns a readable tool error rather than looping.
    let recursive = mcp_at(
        &app,
        "/api/mcp?mode=lazy",
        &writer.raw,
        "tools/call",
        json!({
            "name": "tool_call",
            "arguments": { "name": "tool_call", "arguments": {} },
        }),
    )
    .await;
    assert_eq!(recursive["result"]["isError"], true, "{recursive}");

    app.shutdown().await;
}
