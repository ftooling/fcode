// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Native MCP presets over the in-process DuplexStream transport.

use fcode_mcp::tools::{
    DIAGNOSTICS_TOOL, GIT_STATUS_TOOL, MEMORY_PUT_TOOL, MEMORY_SEARCH_TOOL, WEB_FETCH_TOOL,
};
use fcode_mcp::{FcodeMcpServer, Preset, connect_in_process};
use rmcp::model::CallToolRequestParams;
use serde_json::{Map, Value, json};

fn arguments(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("object arguments")
}

async fn connect(
    preset: Preset,
    root: &std::path::Path,
) -> (
    rmcp::service::RunningService<rmcp::RoleClient, ()>,
    tokio::task::JoinHandle<()>,
) {
    connect_in_process(
        FcodeMcpServer::preset(root, preset).expect("preset"),
        64 * 1024,
    )
    .await
    .expect("handshake")
}

#[tokio::test]
async fn filesystem_preset_exposes_only_workspace_file_tools() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("a.txt"), "alpha\n").expect("write");
    let (client, server) = connect(Preset::Filesystem, dir.path()).await;
    let tools = client.list_tools(None).await.expect("list");
    let names: Vec<&str> = tools.tools.iter().map(|tool| tool.name.as_ref()).collect();
    assert_eq!(
        names,
        vec![
            "fcode_read",
            "fcode_edit",
            "fcode_search",
            "fcode_policy_check",
            "fcode_tool_search"
        ]
    );
    let read = client
        .call_tool(
            CallToolRequestParams::new("fcode_read")
                .with_arguments(arguments(json!({"path": "a.txt"}))),
        )
        .await
        .expect("read");
    assert_ne!(read.is_error, Some(true));
    client.cancel().await.expect("cancel");
    let _ = server.await;
}

#[tokio::test]
async fn git_preset_reads_status_and_never_advertises_other_tools() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("a.txt"), "alpha\n").expect("write");
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(dir.path())
        .args(["init", "--quiet"])
        .status()
        .expect("git init");
    assert!(status.success());
    let (client, server) = connect(Preset::Git, dir.path()).await;
    let tools = client.list_tools(None).await.expect("list");
    let names: Vec<&str> = tools.tools.iter().map(|tool| tool.name.as_ref()).collect();
    assert!(names.contains(&GIT_STATUS_TOOL));
    assert!(!names.contains(&"fcode_read"));
    assert!(!names.contains(&"fcode_web_fetch"));
    let result = client
        .call_tool(CallToolRequestParams::new(GIT_STATUS_TOOL).with_arguments(arguments(json!({}))))
        .await
        .expect("status");
    assert_ne!(result.is_error, Some(true));
    let value = result.structured_content.expect("structured");
    assert_eq!(value["ok"], true);
    assert!(value["output"].as_str().expect("output").contains("a.txt"));
    client.cancel().await.expect("cancel");
    let _ = server.await;
}

#[tokio::test]
async fn memory_preset_round_trips_a_workspace_local_item() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (client, server) = connect(Preset::Memory, dir.path()).await;
    let put = client
        .call_tool(
            CallToolRequestParams::new(MEMORY_PUT_TOOL).with_arguments(arguments(json!({
                "layer": "semantic",
                "content": "the journal is the source of truth"
            }))),
        )
        .await
        .expect("put");
    assert_ne!(put.is_error, Some(true));
    let search = client
        .call_tool(
            CallToolRequestParams::new(MEMORY_SEARCH_TOOL).with_arguments(arguments(json!({
                "query": "journal",
                "limit": 5
            }))),
        )
        .await
        .expect("search");
    let value = search.structured_content.expect("structured");
    assert_eq!(value["count"], 1);
    assert!(
        value["hits"][0]["content"]
            .as_str()
            .expect("content")
            .contains("source of truth")
    );
    assert!(dir.path().join(".fcode/memory.jsonl").is_file());
    client.cancel().await.expect("cancel");
    let _ = server.await;
}

#[tokio::test]
async fn web_preset_blocks_loopback_before_any_connection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (client, server) = connect(Preset::Web, dir.path()).await;
    for url in [
        "https://127.0.0.1/",
        "https://localhost/",
        "https://metadata.google.internal/",
        "http://example.com/",
        "https://user:pass@example.com/",
    ] {
        let result = client
            .call_tool(
                CallToolRequestParams::new(WEB_FETCH_TOOL)
                    .with_arguments(arguments(json!({"url": url}))),
            )
            .await;
        if let Ok(response) = result {
            assert_eq!(response.is_error, Some(true), "{url}");
        }
    }
    client.cancel().await.expect("cancel");
    let _ = server.await;
}

#[tokio::test]
async fn diagnostics_preset_reports_toolchain_without_running_a_build() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (client, server) = connect(Preset::Diagnostics, dir.path()).await;
    let result = client
        .call_tool(
            CallToolRequestParams::new(DIAGNOSTICS_TOOL).with_arguments(arguments(json!({}))),
        )
        .await
        .expect("diagnostics");
    let value = result.structured_content.expect("structured");
    let expected_root = fcode_tools::Policy::new(dir.path())
        .expect("policy")
        .root()
        .display()
        .to_string();
    assert_eq!(value["root"], expected_root);
    assert!(value["cargo"].as_str().is_some());
    client.cancel().await.expect("cancel");
    let _ = server.await;
}

#[test]
fn every_preset_filters_to_a_non_empty_documented_surface() {
    for preset in Preset::all() {
        let specs = fcode_mcp::tool_specs()
            .into_iter()
            .filter(|spec| fcode_mcp::tools::preset_allows(preset, spec.name))
            .collect::<Vec<_>>();
        assert!(specs.len() >= 3, "{preset}");
    }
}
