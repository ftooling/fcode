// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! End-to-end MCP tests over an in-process duplex pair.

use fcode_mcp::tools::{EditOutput, PolicyOutput, ReadOutput};
use fcode_mcp::{
    EDIT_TOOL, FcodeMcpServer, POLICY_TOOL, READ_TOOL, SEARCH_TOOL, TOOL_SEARCH,
    WORKTREE_CREATE_TOOL, WORKTREE_LIST_TOOL, WORKTREE_REMOVE_TOOL, connect_in_process,
};
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, Implementation, ProtocolVersion, RequestMetaObject,
};
use serde_json::{Map, Value, json};

fn arguments(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("object arguments")
}

#[tokio::test]
async fn client_lists_schemas_and_calls_every_core_tool() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("lib.rs");
    std::fs::write(&path, "fn one() {}\nfn two() {}\n").expect("write");

    let server = FcodeMcpServer::new(dir.path()).expect("server");
    let (client, server_task) = connect_in_process(server, 64 * 1024)
        .await
        .expect("in-process handshake");

    let info = client
        .peer()
        .peer_info()
        .expect("server peer info after initialize");
    assert_eq!(
        info.protocol_version,
        ProtocolVersion::LATEST_WITH_INITIALIZE,
        "initialize cannot negotiate the no-initialize revision"
    );
    assert_eq!(
        info.server_info.as_ref().expect("server info").name,
        "fcode-mcp"
    );
    let discover = client
        .discover(RequestMetaObject::with_client_context(
            ProtocolVersion::V_2026_07_28,
            Implementation::new("fcode-test", "1"),
            ClientCapabilities::default(),
        ))
        .await
        .expect("discover");
    assert!(
        discover
            .supported_versions
            .contains(&ProtocolVersion::V_2026_07_28),
        "server must advertise MCP 2026-07-28 through discover"
    );

    let tools = client.list_tools(None).await.expect("list tools");
    let names: Vec<&str> = tools.tools.iter().map(|tool| tool.name.as_ref()).collect();
    assert_eq!(
        names,
        vec![
            READ_TOOL,
            EDIT_TOOL,
            SEARCH_TOOL,
            POLICY_TOOL,
            TOOL_SEARCH,
            "fcode_git_status",
            "fcode_git_diff",
            "fcode_memory_put",
            "fcode_memory_search",
            "fcode_web_fetch",
            "fcode_diagnostics",
            "fcode_docs",
        ]
    );
    assert!(
        !names.contains(&WORKTREE_CREATE_TOOL),
        "deferred tools must start hidden"
    );
    for tool in &tools.tools {
        assert_eq!(
            tool.input_schema.get("type").and_then(Value::as_str),
            Some("object"),
            "{} needs an object schema",
            tool.name
        );
        assert!(tool.description.is_some());
    }

    let read = client
        .call_tool(
            CallToolRequestParams::new(READ_TOOL)
                .with_arguments(arguments(json!({"path": "lib.rs"}))),
        )
        .await
        .expect("read call");
    assert_ne!(read.is_error, Some(true));
    let read: ReadOutput =
        serde_json::from_value(read.structured_content.expect("structured")).expect("decode");
    assert_eq!(read.total_lines, 2);
    assert_eq!(read.lines[0].text, "fn one() {}");

    let second = &read.lines[1];
    let edit = client
        .call_tool(CallToolRequestParams::new(EDIT_TOOL).with_arguments(arguments(json!({
            "path": "lib.rs",
            "edits": [
                {"line": second.line, "hash": second.hash, "text": "fn two() { work(); }"},
                {"line": read.lines[0].line, "hash": read.lines[0].hash, "mode": "insert_after", "text": "// inserted"}
            ]
        }))))
        .await
        .expect("edit call");
    assert_ne!(edit.is_error, Some(true));
    let edit: EditOutput =
        serde_json::from_value(edit.structured_content.expect("structured")).expect("decode");
    assert_eq!(edit.applied, 2);
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "fn one() {}\n// inserted\nfn two() { work(); }\n"
    );

    let search = client
        .call_tool(
            CallToolRequestParams::new(SEARCH_TOOL)
                .with_arguments(arguments(json!({"query": "work", "limit": 10}))),
        )
        .await
        .expect("search call");
    let hits: fcode_mcp::tools::SearchOutput =
        serde_json::from_value(search.structured_content.expect("structured")).expect("decode");
    assert_eq!(hits.count, 1);
    assert_eq!(hits.hits[0].line, Some(3));

    let policy = client
        .call_tool(
            CallToolRequestParams::new(POLICY_TOOL)
                .with_arguments(arguments(json!({"path": "../escape", "access": "write"}))),
        )
        .await
        .expect("policy call");
    let policy: PolicyOutput =
        serde_json::from_value(policy.structured_content.expect("structured")).expect("decode");
    assert!(!policy.allowed);

    let unknown = client
        .call_tool(CallToolRequestParams::new("fcode_missing"))
        .await;
    assert!(unknown.is_err(), "unknown tool must be a protocol error");

    client.cancel().await.expect("cancel client");
    tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
        .await
        .expect("server task should finish")
        .expect("server task should not panic");
}

#[tokio::test]
async fn read_only_server_rejects_mutation_with_a_visible_tool_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("file.txt");
    std::fs::write(&path, "content\n").expect("write");
    let server = FcodeMcpServer::new(dir.path()).expect("server").read_only();
    let (client, server_task) = connect_in_process(server, 4096).await.expect("handshake");

    let read = client
        .call_tool(
            CallToolRequestParams::new(READ_TOOL)
                .with_arguments(arguments(json!({"path": "file.txt"}))),
        )
        .await
        .expect("read");
    let read: ReadOutput =
        serde_json::from_value(read.structured_content.expect("structured")).expect("decode");
    let edit = client
        .call_tool(
            CallToolRequestParams::new(EDIT_TOOL).with_arguments(arguments(json!({
                "path": "file.txt",
                "edits": [{"line": 1, "hash": read.lines[0].hash, "text": "changed"}]
            }))),
        )
        .await
        .expect("edit returns a tool error, not a protocol error");
    assert_eq!(edit.is_error, Some(true));
    let error = edit.structured_content.expect("structured error");
    assert!(
        error["error"]
            .as_str()
            .expect("error")
            .contains("writes are disabled")
    );
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "content\n");

    client.cancel().await.expect("cancel");
    let joined = tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
        .await
        .expect("server task should finish before the timeout");
    joined.expect("server task should not panic");
}

#[tokio::test]
async fn deferred_worktree_tools_unlock_after_search_and_work_end_to_end() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).expect("repo");
    let run = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_AUTHOR_NAME", "fcode")
            .env("GIT_AUTHOR_EMAIL", "fcode@example.invalid")
            .env("GIT_COMMITTER_NAME", "fcode")
            .env("GIT_COMMITTER_EMAIL", "fcode@example.invalid")
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    run(&["init", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "worktree fixture\n").expect("write");
    run(&["add", "README.md"]);
    run(&["commit", "-m", "fixture"]);

    let server = FcodeMcpServer::new(&repo).expect("server");
    let (client, server_task) = connect_in_process(server, 64 * 1024)
        .await
        .expect("handshake");

    let before = client.list_tools(None).await.expect("tools").tools;
    assert!(
        before
            .iter()
            .all(|tool| tool.name.as_ref() != WORKTREE_CREATE_TOOL)
    );
    let denied = client
        .call_tool(
            CallToolRequestParams::new(WORKTREE_LIST_TOOL).with_arguments(arguments(json!({}))),
        )
        .await
        .expect("deferred call returns a visible tool error");
    assert_eq!(denied.is_error, Some(true));
    assert!(
        denied.structured_content.expect("error")["error"]
            .as_str()
            .expect("message")
            .contains("deferred")
    );

    let search = client
        .call_tool(
            CallToolRequestParams::new(TOOL_SEARCH)
                .with_arguments(arguments(json!({"query": "worktree"}))),
        )
        .await
        .expect("tool search");
    let search: fcode_mcp::tools::ToolSearchOutput =
        serde_json::from_value(search.structured_content.expect("structured")).expect("decode");
    assert_eq!(search.tools.len(), 3);
    assert_eq!(search.unlocked, 3);
    assert_eq!(
        search.tools[0].schema_sha256.len(),
        64,
        "search returns the locked hash"
    );

    let after = client.list_tools(None).await.expect("tools").tools;
    for name in [
        WORKTREE_CREATE_TOOL,
        WORKTREE_LIST_TOOL,
        WORKTREE_REMOVE_TOOL,
    ] {
        assert!(after.iter().any(|tool| tool.name.as_ref() == name));
    }

    let created = client
        .call_tool(
            CallToolRequestParams::new(WORKTREE_CREATE_TOOL)
                .with_arguments(arguments(json!({"name": "task-015", "base": "HEAD"}))),
        )
        .await
        .expect("create");
    assert_ne!(created.is_error, Some(true));
    let created: fcode_mcp::tools::WorktreeOutput =
        serde_json::from_value(created.structured_content.expect("structured")).expect("decode");
    assert_eq!(created.branch, "fcode/task-015");
    assert!(created.path.exists());

    let listed = client
        .call_tool(
            CallToolRequestParams::new(WORKTREE_LIST_TOOL).with_arguments(arguments(json!({}))),
        )
        .await
        .expect("list");
    let listed: fcode_mcp::tools::WorktreeListOutput =
        serde_json::from_value(listed.structured_content.expect("structured")).expect("decode");
    assert_eq!(listed.count, 2, "main worktree plus task-015");
    assert!(listed.worktrees.iter().any(|item| item.name == "task-015"));

    let removed = client
        .call_tool(
            CallToolRequestParams::new(WORKTREE_REMOVE_TOOL)
                .with_arguments(arguments(json!({"name": "task-015", "force": true}))),
        )
        .await
        .expect("remove");
    assert_ne!(removed.is_error, Some(true));
    let listed = client
        .call_tool(
            CallToolRequestParams::new(WORKTREE_LIST_TOOL).with_arguments(arguments(json!({}))),
        )
        .await
        .expect("list");
    let listed: fcode_mcp::tools::WorktreeListOutput =
        serde_json::from_value(listed.structured_content.expect("structured")).expect("decode");
    assert_eq!(listed.count, 1);

    client.cancel().await.expect("cancel");
    tokio::time::timeout(std::time::Duration::from_secs(5), server_task)
        .await
        .expect("server exits")
        .expect("server task");
}

#[tokio::test]
async fn deferred_unlocks_are_isolated_between_cloned_sessions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = FcodeMcpServer::new(dir.path()).expect("server");
    let other = server.clone();
    let (client_a, task_a) = connect_in_process(server, 4096).await.expect("client a");
    let (client_b, task_b) = connect_in_process(other, 4096).await.expect("client b");

    client_a
        .call_tool(
            CallToolRequestParams::new(TOOL_SEARCH)
                .with_arguments(arguments(json!({"query": "worktree"}))),
        )
        .await
        .expect("search A");
    let tools_a = client_a.list_tools(None).await.expect("list A").tools;
    let tools_b = client_b.list_tools(None).await.expect("list B").tools;
    assert!(
        tools_a
            .iter()
            .any(|tool| tool.name.as_ref() == WORKTREE_CREATE_TOOL)
    );
    assert!(
        tools_b
            .iter()
            .all(|tool| tool.name.as_ref() != WORKTREE_CREATE_TOOL),
        "client B must start core-only even when A unlocked tools"
    );
    let denied = client_b
        .call_tool(
            CallToolRequestParams::new(WORKTREE_LIST_TOOL).with_arguments(arguments(json!({}))),
        )
        .await
        .expect("tool error");
    assert_eq!(denied.is_error, Some(true));

    client_a.cancel().await.expect("cancel A");
    client_b.cancel().await.expect("cancel B");
    for task in [task_a, task_b] {
        tokio::time::timeout(std::time::Duration::from_secs(5), task)
            .await
            .expect("server exits")
            .expect("server task");
    }
}
