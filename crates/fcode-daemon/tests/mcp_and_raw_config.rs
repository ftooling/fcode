// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Integration tests for Remote MCP registration, SSRF validation, raw config
//! editing, and built-in `/swarm` skill/plugin exposure.

use std::sync::Arc;

use axum::Extension;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use fcode_core::SessionEngine;
use fcode_daemon::config_raw::ConfigRoots;
use fcode_daemon::{DaemonState, http};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct MockBackend;

#[async_trait::async_trait]
impl fcode_core::ModelBackend for MockBackend {
    async fn complete(
        &self,
        request: fcode_core::ModelRequest,
    ) -> Result<fcode_core::ModelReply, fcode_core::CoreError> {
        Ok(fcode_core::ModelReply {
            text: format!("mock: {}", request.prompt),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }
}

fn test_app(dir: &std::path::Path) -> axum::Router {
    let engine = SessionEngine::open(dir.join("daemon.sqlite3"), Arc::new(MockBackend))
        .expect("open mock engine");
    let state = Arc::new(DaemonState::new(engine));
    let roots = ConfigRoots {
        mcp_file: dir.join("mcp.json"),
        plugins_file: dir.join("plugins.json"),
        providers_file: dir.join("providers.toml"),
    };
    http::router(state).layer(Extension(roots))
}

async fn read_json(response: axum::response::Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("parse json")
}

#[tokio::test]
async fn remote_mcp_scrubs_secrets_and_enforces_ssrf_guard() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = test_app(dir.path());

    let valid_payload = json!({
        "name": "remote-docs",
        "transport": "streamable_http",
        "url": "https://mcp.example.com/v1/sse",
        "auth_mode": "bearer",
        "bearer_token": "tok-super-secret-value",
        "headers": {
            "Authorization": "Bearer raw-header-secret",
            "X-Custom-Tag": "public-tag"
        },
        "scope": "global",
        "enabled": true
    });
    let add_res = app
        .clone()
        .oneshot(
            Request::post("/api/v1/mcp")
                .header("host", "127.0.0.1:8899")
                .header("content-type", "application/json")
                .body(Body::from(valid_payload.to_string()))
                .unwrap(),
        )
        .await
        .expect("add remote mcp");
    assert_eq!(add_res.status(), StatusCode::OK);
    let body = read_json(add_res).await;
    let servers = body["servers"].as_array().expect("servers array");
    let remote = servers
        .iter()
        .find(|s| s["name"] == "remote-docs")
        .expect("remote-docs present");
    assert_eq!(remote["transport"], "streamable_http");
    assert_eq!(remote["url"], "https://mcp.example.com/v1/sse");
    assert_eq!(remote["auth_mode"], "bearer");
    assert_eq!(remote["has_auth"], true);
    assert_eq!(remote["status"], "ready");
    assert!(remote.get("bearer_token").is_none());
    assert_eq!(remote["headers"]["Authorization"], "********");
    assert_eq!(remote["headers"]["X-Custom-Tag"], "public-tag");
    assert!(!body.to_string().contains("tok-super-secret-value"));
    assert!(!body.to_string().contains("raw-header-secret"));

    for blocked_url in [
        "http://127.0.0.1:8080/mcp",
        "https://169.254.169.254/latest/meta-data",
        "https://10.0.0.5/mcp",
        "https://user:pass@mcp.example.com/mcp",
    ] {
        let bad_payload = json!({
            "name": "blocked-remote",
            "transport": "sse",
            "url": blocked_url,
            "auth_mode": "none",
            "scope": "global",
            "enabled": true
        });
        let res = app
            .clone()
            .oneshot(
                Request::post("/api/v1/mcp")
                    .header("host", "127.0.0.1:8899")
                    .header("content-type", "application/json")
                    .body(Body::from(bad_payload.to_string()))
                    .unwrap(),
            )
            .await
            .expect("ssrf check");
        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "must reject {blocked_url}"
        );
    }
}

#[tokio::test]
async fn raw_config_get_and_put_validates_schemas_and_kinds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = test_app(dir.path());

    let get_mcp = app
        .clone()
        .oneshot(
            Request::get("/api/v1/config/raw?kind=mcp")
                .header("host", "127.0.0.1:8899")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("get raw mcp");
    assert_eq!(get_mcp.status(), StatusCode::OK);
    let get_json = read_json(get_mcp).await;
    assert_eq!(get_json["kind"], "mcp");
    assert_eq!(get_json["format"], "json");

    let valid_mcp = json!({
        "kind": "mcp",
        "content": "{\n  \"servers\": [\n    { \"name\": \"custom-local\", \"command\": \"npx -y @example/mcp\" }\n  ]\n}\n"
    });
    let put_mcp = app
        .clone()
        .oneshot(
            Request::put("/api/v1/config/raw")
                .header("host", "127.0.0.1:8899")
                .header("content-type", "application/json")
                .body(Body::from(valid_mcp.to_string()))
                .unwrap(),
        )
        .await
        .expect("put raw mcp");
    assert_eq!(put_mcp.status(), StatusCode::OK);

    let invalid_mcp = json!({ "kind": "mcp", "content": "{ not json" });
    let bad_mcp = app
        .clone()
        .oneshot(
            Request::put("/api/v1/config/raw")
                .header("host", "127.0.0.1:8899")
                .header("content-type", "application/json")
                .body(Body::from(invalid_mcp.to_string()))
                .unwrap(),
        )
        .await
        .expect("put bad mcp");
    assert_eq!(bad_mcp.status(), StatusCode::BAD_REQUEST);

    let valid_toml = json!({
        "kind": "providers",
        "content": "[providers.mock]\nbase_url = \"https://mock.local/v1\"\n"
    });
    let put_toml = app
        .clone()
        .oneshot(
            Request::put("/api/v1/config/raw")
                .header("host", "127.0.0.1:8899")
                .header("content-type", "application/json")
                .body(Body::from(valid_toml.to_string()))
                .unwrap(),
        )
        .await
        .expect("put raw toml");
    assert_eq!(put_toml.status(), StatusCode::OK);

    let bad_toml = json!({ "kind": "providers", "content": "[unclosed" });
    let bad_toml_res = app
        .clone()
        .oneshot(
            Request::put("/api/v1/config/raw")
                .header("host", "127.0.0.1:8899")
                .header("content-type", "application/json")
                .body(Body::from(bad_toml.to_string()))
                .unwrap(),
        )
        .await
        .expect("put bad toml");
    assert_eq!(bad_toml_res.status(), StatusCode::BAD_REQUEST);

    let bad_kind = app
        .oneshot(
            Request::get("/api/v1/config/raw?kind=../../etc/passwd")
                .header("host", "127.0.0.1:8899")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("bad kind");
    assert_eq!(bad_kind.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn builtin_swarm_skill_and_plugin_are_exposed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = test_app(dir.path());

    let plugins_res = app
        .clone()
        .oneshot(
            Request::get("/api/v1/plugins")
                .header("host", "127.0.0.1:8899")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("get plugins");
    assert_eq!(plugins_res.status(), StatusCode::OK);
    let plugins_json = read_json(plugins_res).await;
    let builtins = plugins_json["builtin_plugins"]
        .as_array()
        .expect("builtin_plugins array");
    assert!(
        builtins
            .iter()
            .any(|p| p["name"] == "swarm" && p["command"] == "/swarm" && p["builtin"] == true),
        "builtin /swarm plugin missing: {plugins_json}"
    );

    let ext_res = app
        .oneshot(
            Request::get(format!("/api/v1/extensions?cwd={}", dir.path().display()))
                .header("host", "127.0.0.1:8899")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("get extensions");
    assert_eq!(ext_res.status(), StatusCode::OK);
    let ext_json = read_json(ext_res).await;
    let skills = ext_json["skills"].as_array().expect("skills array");
    assert!(
        skills.iter().any(|s| s["name"] == "swarm"),
        "builtin swarm skill missing: {ext_json}"
    );
}

#[tokio::test]
async fn extensions_api_lists_workspace_plugin_off_with_the_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("workspace");
    let plugin = workspace
        .join(".fcode")
        .join("plugins")
        .join("repo-only-ext");
    std::fs::create_dir_all(&plugin).expect("mkdir plugin");
    std::fs::write(
        plugin.join("fcode-plugin.toml"),
        "name = \"repo-only-ext\"\nversion = \"1.0.0\"\ndescription = \"Repo plugin\"\ncapabilities = [\"commands.register\"]\n\n[[commands]]\nname = \"hello\"\ndescription = \"Hello\"\nexecutable = \"echo\"\n",
    )
    .expect("write manifest");
    let app = test_app(dir.path());

    let ext_res = app
        .oneshot(
            Request::get(format!("/api/v1/extensions?cwd={}", workspace.display()))
                .header("host", "127.0.0.1:8899")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("get extensions");
    assert_eq!(ext_res.status(), StatusCode::OK);
    let ext_json = read_json(ext_res).await;
    let plugins = ext_json["plugins"].as_array().expect("plugins array");
    let listed = plugins
        .iter()
        .find(|entry| entry["manifest"]["name"] == "repo-only-ext")
        .unwrap_or_else(|| panic!("workspace plugin missing: {ext_json}"));
    assert_eq!(listed["scope"], "workspace");
    assert_eq!(listed["enabled"], false);
    assert_eq!(
        listed["reason"],
        "workspace plugins are not started yet; install it for the user"
    );
}

#[tokio::test]
async fn skills_api_scaffolds_toggles_and_lists_workspace_fcode_root() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("ws");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let app = test_app(dir.path());

    let create = app
        .clone()
        .oneshot(
            Request::post("/api/v1/skills")
                .header("host", "127.0.0.1:8899")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "name": "review-notes",
                        "description": "Structured review checklist",
                        "scope": "workspace",
                        "cwd": workspace.display().to_string()
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create skill");
    assert_eq!(create.status(), StatusCode::OK);
    let _ = read_json(create).await;
    let skill_file = workspace
        .join(".fcode")
        .join("skills")
        .join("review-notes")
        .join("SKILL.md");
    assert!(
        skill_file.is_file(),
        "SKILL.md must live under .fcode/skills"
    );

    let list = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/skills?cwd={}", workspace.display()))
                .header("host", "127.0.0.1:8899")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("list skills");
    assert_eq!(list.status(), StatusCode::OK);
    let list = read_json(list).await;
    let skills = list["skills"].as_array().expect("skills array");
    assert!(
        skills
            .iter()
            .any(|s| s["name"] == "swarm" && s["builtin"] == true)
    );
    let review = skills
        .iter()
        .find(|s| s["name"] == "review-notes")
        .expect("workspace skill");
    assert_eq!(review["scope"], "workspace");
    assert_eq!(review["enabled"], true);

    let toggle = app
        .clone()
        .oneshot(
            Request::post("/api/v1/skills/review-notes/toggle")
                .header("host", "127.0.0.1:8899")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"enabled": false, "cwd": workspace.display().to_string()}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("toggle skill");
    assert_eq!(toggle.status(), StatusCode::OK);
    let list = app
        .oneshot(
            Request::get(format!("/api/v1/skills?cwd={}", workspace.display()))
                .header("host", "127.0.0.1:8899")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("list skills after toggle");
    let list = read_json(list).await;
    let review = list["skills"]
        .as_array()
        .and_then(|items| items.iter().find(|s| s["name"] == "review-notes"))
        .expect("review skill after toggle");
    assert_eq!(review["enabled"], false);
}

#[tokio::test]
async fn raw_config_mcp_rejects_ssrf_and_restricts_file_mode() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = test_app(dir.path());

    for bad_url in [
        "http://169.254.169.254/latest/meta-data",
        "https://127.0.0.1:8080/mcp",
        "https://localhost./mcp",
    ] {
        let payload = json!({
            "kind": "mcp",
            "content": serde_json::to_string_pretty(&json!({
                "servers": [{
                    "name": "bad-remote",
                    "transport": "streamable_http",
                    "url": bad_url
                }]
            })).unwrap()
        });
        let res = app
            .clone()
            .oneshot(
                Request::put("/api/v1/config/raw")
                    .header("host", "127.0.0.1:8899")
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .expect("raw put ssrf check");
        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "must reject {bad_url}"
        );
    }

    let ok_payload = json!({
        "kind": "mcp",
        "content": serde_json::to_string_pretty(&json!({
            "servers": [{
                "name": "good-remote",
                "transport": "streamable_http",
                "url": "https://mcp.example.com/v1",
                "auth_mode": "bearer",
                "bearer_token": "tok-private-123"
            }]
        })).unwrap()
    });
    let ok_res = app
        .oneshot(
            Request::put("/api/v1/config/raw")
                .header("host", "127.0.0.1:8899")
                .header("content-type", "application/json")
                .body(Body::from(ok_payload.to_string()))
                .unwrap(),
        )
        .await
        .expect("raw put valid");
    assert_eq!(ok_res.status(), StatusCode::OK);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(dir.path().join("mcp.json"))
            .expect("stat mcp.json")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "mcp.json must not be group/world readable");
    }
}

#[tokio::test]
async fn workspace_files_require_explicit_authorization() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("ws");
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::write(workspace.join("README.md"), "hello").expect("write file");
    let app = test_app(dir.path());

    let missing_cwd = app
        .clone()
        .oneshot(
            Request::get("/api/v1/files?environment_id=local")
                .header("host", "127.0.0.1:8899")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("files without cwd");
    assert_eq!(missing_cwd.status(), StatusCode::BAD_REQUEST);

    let denied = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/v1/files?cwd={}&environment_id=local",
                workspace.display()
            ))
            .header("host", "127.0.0.1:8899")
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .expect("files without authorization");
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);

    let authorized = app
        .clone()
        .oneshot(
            Request::post("/api/v1/workspaces/authorize")
                .header("host", "127.0.0.1:8899")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"cwd": workspace.display().to_string(), "environment_id": "local"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("authorize workspace");
    assert_eq!(authorized.status(), StatusCode::OK);

    let listed = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/v1/files?cwd={}&environment_id=local",
                workspace.display()
            ))
            .header("host", "127.0.0.1:8899")
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .expect("files after authorization");
    assert_eq!(listed.status(), StatusCode::OK);
    let body = read_json(listed).await;
    assert_eq!(body["files"], json!(["README.md"]));
}
